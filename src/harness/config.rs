use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::api::{context_window_for_with_overrides, rates_for_with_overrides, EFFORTS};
use crate::harness::types::{ModelOverride, PermissionPolicy};

static TMP_SEQ: AtomicU32 = AtomicU32::new(1);
static TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn generate_local_token() -> String {
    let mut bytes = [0u8; 24];
    if fill_os_random(&mut bytes) {
        let mut hex = String::with_capacity(4 + bytes.len() * 2);
        hex.push_str("tnd_");
        for b in bytes {
            use std::fmt::Write;
            let _ = write!(&mut hex, "{b:02x}");
        }
        return hex;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    format!("tnd_{pid:08x}_{seq:08x}_{nanos:016x}")
}

fn fill_os_random(buf: &mut [u8]) -> bool {
    #[cfg(windows)]
    {
        const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
        #[link(name = "bcrypt")]
        extern "system" {
            fn BCryptGenRandom(
                h_algorithm: *mut std::ffi::c_void,
                pb_buffer: *mut u8,
                cb_buffer: u32,
                dw_flags: u32,
            ) -> i32;
        }
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        status == 0
    }
    #[cfg(unix)]
    {
        use std::io::Read;
        fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(buf))
            .is_ok()
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = buf;
        false
    }
}

pub fn parse_mcp_servers(settings: &Value) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    let Some(map) = settings.get("mcp").and_then(Value::as_object) else {
        return out;
    };
    for (name, val) in map {
        if val.is_object() {
            out.insert(name.clone(), val.clone());
        }
    }
    out
}

pub fn parse_opencode_path(settings: &Value) -> Option<PathBuf> {
    settings
        .get("opencode_path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

pub fn parse_permission_policy(settings: &Value) -> PermissionPolicy {
    settings
        .get("permission_policy")
        .and_then(Value::as_str)
        .and_then(PermissionPolicy::parse)
        .unwrap_or(PermissionPolicy::Ask)
}

#[derive(Clone, Debug, Default)]
pub struct OpenCodeConfigInput {
    pub proxy_base_url: String,
    pub local_token: String,
    pub policy: PermissionPolicy,
    pub default_model: String,
    pub extra_models: Vec<String>,
    pub model_overrides: BTreeMap<String, ModelOverride>,
    pub mcp: BTreeMap<String, Value>,
}

pub fn harness_root(base_dir: &Path) -> PathBuf {
    base_dir.join("harness").join("opencode")
}

pub fn xdg_config_dir(harness_root: &Path) -> PathBuf {
    harness_root.join("xdg_config")
}

pub fn xdg_data_dir(harness_root: &Path) -> PathBuf {
    harness_root.join("xdg_data")
}

pub fn xdg_cache_dir(harness_root: &Path) -> PathBuf {
    harness_root.join("xdg_cache")
}

pub fn xdg_state_dir(harness_root: &Path) -> PathBuf {
    harness_root.join("xdg_state")
}

pub fn config_file_path(harness_root: &Path) -> PathBuf {
    xdg_config_dir(harness_root)
        .join("opencode")
        .join("opencode.json")
}

fn permission_value(policy: PermissionPolicy) -> Value {
    match policy {
        PermissionPolicy::Strict => json!({
            "*": "deny",
            "read": "allow",
            "list": "allow",
            "glob": "allow",
            "grep": "allow",
            "question": "allow",
            "edit": "deny",
            "bash": "deny",
            "webfetch": "deny",
            "websearch": "deny",
            "external_directory": "deny",
        }),
        PermissionPolicy::Ask => json!({
            "*": "ask",
            "read": "allow",
            "list": "allow",
            "glob": "allow",
            "grep": "allow",
            "question": "allow",
            "edit": "ask",
            "bash": "ask",
            "webfetch": "ask",
            "websearch": "ask",
            "external_directory": "ask",
        }),
        PermissionPolicy::Auto => json!("allow"),
    }
}

pub fn configured_model_ids(input: &OpenCodeConfigInput) -> BTreeSet<String> {
    let default_model = if input.default_model.trim().is_empty() {
        crate::api::DEFAULT_MODEL
    } else {
        input.default_model.trim()
    };
    let mut model_ids = BTreeSet::new();
    for known in [
        crate::api::LASER_BLUE_MODEL,
        crate::api::DEEPSEEK_MODEL,
        crate::api::QWEN_MODEL,
    ] {
        model_ids.insert(known.to_string());
        model_ids.insert(format!("{known}:free"));
    }
    model_ids.insert(default_model.to_string());
    for id in &input.extra_models {
        if !id.trim().is_empty() {
            model_ids.insert(id.trim().to_string());
        }
    }
    for key in input.model_overrides.keys() {
        if !key.trim().is_empty() {
            model_ids.insert(key.trim().to_string());
        }
    }
    model_ids
}

pub fn build_opencode_config(input: &OpenCodeConfigInput) -> Value {
    let default_model = if input.default_model.trim().is_empty() {
        crate::api::DEFAULT_MODEL
    } else {
        input.default_model.trim()
    };

    let mut variants = serde_json::Map::new();
    for effort in EFFORTS {
        variants.insert(effort.to_string(), json!({ "reasoningEffort": effort }));
    }

    let model_ids = configured_model_ids(input);

    let mut models = serde_json::Map::new();
    for id in model_ids {
        let context = context_window_for_with_overrides(&id, &input.model_overrides);
        let cap = crate::api::max_output_for(&id);
        let output_limit = if context <= cap {
            context.saturating_sub(4_096).max(1)
        } else {
            cap
        };
        let rates = rates_for_with_overrides(&id, &input.model_overrides);
        models.insert(
            id.clone(),
            json!({
                "name": id,
                "reasoning": true,
                "tool_call": true,
                "interleaved": { "field": "reasoning_content" },
                "cost": {
                    "input": rates.input,
                    "output": rates.output,
                    "cache_read": rates.cached,
                    "cache_write": 0.0,
                },
                "limit": {
                    "context": context,
                    "output": output_limit,
                },
                "variants": variants.clone(),
            }),
        );
    }

    let mut root = json!({
        "$schema": "https://opencode.ai/config.json",
        "model": format!("fortytwo/{default_model}"),
        "permission": permission_value(input.policy),
        "compaction": {
            "auto": true,
            "prune": true,
            "preserve_recent_tokens": 16_384,
            "reserved": 8_192,
        },
        "provider": {
            "fortytwo": {
                "npm": "@ai-sdk/openai-compatible",
                "name": "Fortytwo (via Tender Proxy)",
                "options": {
                    "baseURL": input.proxy_base_url,
                    "apiKey": input.local_token,
                },
                "models": Value::Object(models),
            }
        }
    });

    if input.policy != PermissionPolicy::Strict && !input.mcp.is_empty() {
        let mcp_obj: serde_json::Map<String, Value> = input
            .mcp
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        root["mcp"] = Value::Object(mcp_obj);
    }

    root
}

const COMPACTION_AGENT_MD: &str = "\
---
description: Tender structured compaction agent
mode: primary
temperature: 0.1
---

Summarize the conversation concisely for continuation by another coding turn.
Always preserve:
1. Exact file paths read, created, or modified.
2. Architectural decisions and user constraints already agreed upon.
3. Unresolved errors, failing checks, and exact diagnostics.
4. Remaining plan steps in order.
";

pub fn write_isolated_config(
    base_dir: &Path,
    input: &OpenCodeConfigInput,
) -> Result<PathBuf, String> {
    let root = harness_root(base_dir);
    let xdg_cfg = xdg_config_dir(&root);
    write_config_into(&root, &xdg_cfg, input)?;
    Ok(root)
}

/// Writes `opencode.json` into a per-process `run/p<pid>-<seq>/xdg_config` directory so
/// concurrent Tender instances share session data without clobbering each other's proxy config.
pub fn write_process_config(
    base_dir: &Path,
    input: &OpenCodeConfigInput,
) -> Result<(PathBuf, PathBuf), String> {
    let root = harness_root(base_dir);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let run_dir = root
        .join("run")
        .join(format!("p{}-{seq}", std::process::id()));
    let xdg_cfg = run_dir.join("xdg_config");
    write_config_into(&root, &xdg_cfg, input)?;
    Ok((root, run_dir))
}

fn write_config_into(
    root: &Path,
    xdg_cfg: &Path,
    input: &OpenCodeConfigInput,
) -> Result<(), String> {
    let opencode_dir = xdg_cfg.join("opencode");
    let agents_dir = opencode_dir.join("agents");
    for dir in [
        &agents_dir,
        &xdg_data_dir(root),
        &xdg_cache_dir(root),
        &xdg_state_dir(root),
    ] {
        fs::create_dir_all(dir)
            .map_err(|err| format!("Could not create {}: {err}", dir.display()))?;
    }

    let cfg = build_opencode_config(input);
    let cfg_bytes = serde_json::to_vec_pretty(&cfg)
        .map_err(|err| format!("Could not encode opencode.json: {err}"))?;
    write_atomic(&opencode_dir.join("opencode.json"), &cfg_bytes)?;
    write_atomic(
        &agents_dir.join("compaction.md"),
        COMPACTION_AGENT_MD.as_bytes(),
    )?;
    Ok(())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let stem = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("tender");
    let tmp = path.with_file_name(format!(".{stem}.{}.{}.tmp", std::process::id(), seq));

    let res = (|| -> std::io::Result<()> {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();

    res.map_err(|err| {
        let _ = fs::remove_file(&tmp);
        format!("Could not write {}: {err}", path.display())
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    static TEST_SEQ: AtomicU32 = AtomicU32::new(1);

    fn temp_dir(prefix: &str) -> PathBuf {
        let n = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("{prefix}-{}-{n}", std::process::id()))
    }

    #[test]
    fn generates_isolated_config_without_leaking_real_key_and_with_exact_limits() {
        let dir = temp_dir("tender-cfg");
        let _ = fs::remove_dir_all(&dir);

        let mut overrides = BTreeMap::new();
        overrides.insert(
            "custom/model".to_string(),
            ModelOverride {
                context: Some(512_000),
                input: Some(0.2),
                cached: None,
                output: Some(0.8),
            },
        );
        let mut mcp = BTreeMap::new();
        mcp.insert(
            "filesystem".to_string(),
            json!({ "type": "local", "command": ["npx", "-y", "mcp-fs"] }),
        );

        let input = OpenCodeConfigInput {
            proxy_base_url: "http://127.0.0.1:43210/v1".to_string(),
            local_token: "local-ephemeral-token".to_string(),
            policy: PermissionPolicy::Ask,
            default_model: "qwen/qwen3.8-27b".to_string(),
            extra_models: vec!["dynamic/model:free".to_string()],
            model_overrides: overrides,
            mcp,
        };

        let root = write_isolated_config(&dir, &input).unwrap();
        let cfg_raw = fs::read_to_string(config_file_path(&root)).unwrap();
        assert!(!cfg_raw.contains("FORTYTWO_API_KEY"));
        assert!(cfg_raw.contains("local-ephemeral-token"));

        let parsed: Value = serde_json::from_str(&cfg_raw).unwrap();
        assert_eq!(parsed["model"], "fortytwo/qwen/qwen3.8-27b");
        assert_eq!(
            parsed["provider"]["fortytwo"]["options"]["baseURL"],
            "http://127.0.0.1:43210/v1"
        );
        assert_eq!(
            parsed["provider"]["fortytwo"]["models"]["deepseek/deepseek-v4.1-flash-1214"]["limit"]
                ["context"],
            1_048_576
        );
        assert_eq!(
            parsed["provider"]["fortytwo"]["models"]["deepseek/deepseek-v4.1-flash-1214"]["limit"]
                ["output"],
            262_144
        );
        assert_eq!(
            parsed["provider"]["fortytwo"]["models"]["fortytwo/laser-blue"]["limit"]["output"],
            262_144
        );
        assert_eq!(
            parsed["provider"]["fortytwo"]["models"]["fortytwo/laser-blue"]["cost"]["cache_write"],
            0.0
        );
        assert_eq!(
            parsed["provider"]["fortytwo"]["models"]["qwen/qwen3.8-27b"]["limit"]["context"],
            1_048_576
        );
        assert_eq!(
            parsed["provider"]["fortytwo"]["models"]["qwen/qwen3.8-27b"]["limit"]["output"],
            131_072
        );
        assert_eq!(
            parsed["provider"]["fortytwo"]["models"]["custom/model"]["limit"]["context"],
            512_000
        );
        for effort in EFFORTS {
            assert_eq!(
                parsed["provider"]["fortytwo"]["models"]["qwen/qwen3.8-27b"]["variants"][effort]
                    ["reasoningEffort"],
                effort
            );
        }
        assert_eq!(parsed["permission"]["edit"], "ask");
        assert_eq!(parsed["permission"]["read"], "allow");
        assert_eq!(
            parsed["mcp"]["filesystem"]["command"],
            json!(["npx", "-y", "mcp-fs"])
        );

        let compaction =
            fs::read_to_string(xdg_config_dir(&root).join("opencode/agents/compaction.md"))
                .unwrap();
        assert!(compaction.contains("temperature: 0.1"));

        let strict = build_opencode_config(&OpenCodeConfigInput {
            policy: PermissionPolicy::Strict,
            ..input.clone()
        });
        assert_eq!(strict["permission"]["edit"], "deny");
        assert_eq!(strict["permission"]["bash"], "deny");

        let auto = build_opencode_config(&OpenCodeConfigInput {
            policy: PermissionPolicy::Auto,
            ..input.clone()
        });
        assert_eq!(auto["permission"], "allow");

        let mut free_overrides = BTreeMap::new();
        free_overrides.insert(
            "deepseek/deepseek-v4.1-flash-1017:free".to_string(),
            ModelOverride {
                context: None,
                input: Some(1.0),
                cached: Some(0.5),
                output: Some(2.0),
            },
        );
        let free_cfg = build_opencode_config(&OpenCodeConfigInput {
            default_model: "deepseek/deepseek-v4.1-flash-1017:free".to_string(),
            model_overrides: free_overrides,
            ..input
        });
        let free_entry =
            &free_cfg["provider"]["fortytwo"]["models"]["deepseek/deepseek-v4.1-flash-1017:free"];
        assert_eq!(free_entry["limit"]["context"], 1_048_576);
        assert_eq!(free_entry["cost"]["input"], 0.0);
        assert_eq!(free_entry["cost"]["output"], 0.0);
        assert_eq!(free_entry["cost"]["cache_read"], 0.0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn regression_policies_extra_models_context_cap_tokens_and_run_dir() {
        let base_input = OpenCodeConfigInput {
            proxy_base_url: "http://127.0.0.1:4100/v1".to_string(),
            local_token: "tnd_test".to_string(),
            policy: PermissionPolicy::Strict,
            default_model: "qwen/qwen3.8-27b".to_string(),
            extra_models: vec![
                "qwen/qwen3.8-27b:free".to_string(),
                "custom/model-x".to_string(),
            ],
            model_overrides: BTreeMap::new(),
            mcp: BTreeMap::new(),
        };

        let strict = build_opencode_config(&base_input);
        assert_eq!(strict["permission"]["*"], "deny");
        let ask = build_opencode_config(&OpenCodeConfigInput {
            policy: PermissionPolicy::Ask,
            ..base_input.clone()
        });
        assert_eq!(ask["permission"]["*"], "ask");

        let models = &strict["provider"]["fortytwo"]["models"];
        assert!(models.get("custom/model-x").is_some());
        let free_qwen = &models["qwen/qwen3.8-27b:free"];
        assert_eq!(free_qwen["limit"]["context"], 1_048_576);
        assert_eq!(free_qwen["cost"]["input"], 0.0);
        assert_eq!(free_qwen["cost"]["output"], 0.0);

        let mut small_overrides = BTreeMap::new();
        small_overrides.insert(
            "custom/small-ctx".to_string(),
            ModelOverride {
                context: Some(32_768),
                input: None,
                cached: None,
                output: None,
            },
        );
        let small_cfg = build_opencode_config(&OpenCodeConfigInput {
            default_model: "custom/small-ctx".to_string(),
            model_overrides: small_overrides,
            ..base_input.clone()
        });
        let small_limit = &small_cfg["provider"]["fortytwo"]["models"]["custom/small-ctx"]["limit"];
        assert_eq!(small_limit["context"], 32_768);
        assert!(small_limit["output"].as_u64().unwrap() < 32_768);

        let tok_a = generate_local_token();
        let tok_b = generate_local_token();
        assert!(tok_a.starts_with("tnd_"));
        assert!(tok_a.len() >= 40);
        assert_ne!(tok_a, tok_b);

        let dir = std::env::temp_dir().join(format!("tender-cfg-run-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (root, run_dir) = write_process_config(&dir, &base_input).expect("process config");
        assert!(run_dir.starts_with(root.join("run")));
        assert!(run_dir.join("xdg_config/opencode/opencode.json").is_file());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn permission_policy_unknown_is_ask_and_strict_omits_mcp() {
        assert_eq!(parse_permission_policy(&json!({})), PermissionPolicy::Ask);
        assert_eq!(
            parse_permission_policy(&json!({ "permission_policy": "nope" })),
            PermissionPolicy::Ask
        );
        assert_eq!(
            parse_permission_policy(&json!({ "permission_policy": "auto" })),
            PermissionPolicy::Auto
        );
        assert_eq!(
            parse_permission_policy(&json!({ "permission_policy": "strict" })),
            PermissionPolicy::Strict
        );

        let mut mcp = BTreeMap::new();
        mcp.insert(
            "filesystem".to_string(),
            json!({ "type": "local", "command": ["npx", "-y", "mcp-fs"] }),
        );
        let input = OpenCodeConfigInput {
            policy: PermissionPolicy::Strict,
            mcp: mcp.clone(),
            ..OpenCodeConfigInput::default()
        };
        let strict = build_opencode_config(&input);
        assert!(strict.get("mcp").is_none());
        assert_eq!(strict["permission"]["edit"], "deny");

        let ask = build_opencode_config(&OpenCodeConfigInput {
            policy: PermissionPolicy::Ask,
            ..input.clone()
        });
        assert_eq!(
            ask["mcp"]["filesystem"]["command"],
            json!(["npx", "-y", "mcp-fs"])
        );

        let auto = build_opencode_config(&OpenCodeConfigInput {
            policy: PermissionPolicy::Auto,
            ..input
        });
        assert_eq!(
            auto["mcp"]["filesystem"]["command"],
            json!(["npx", "-y", "mcp-fs"])
        );
    }
}
