use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::api::{context_window_for_with_overrides, EFFORTS, MAX_OUTPUT_TOKENS};
use crate::harness::types::{ModelOverride, PermissionPolicy};

static TMP_SEQ: AtomicU32 = AtomicU32::new(1);
static TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn generate_local_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    format!("tnd_{pid:08x}_{seq:08x}_{nanos:016x}")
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
        .unwrap_or_default()
}

#[derive(Clone, Debug, Default)]
pub struct OpenCodeConfigInput {
    pub proxy_base_url: String,
    pub local_token: String,
    pub policy: PermissionPolicy,
    pub default_model: String,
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

    let mut model_ids = BTreeSet::new();
    model_ids.insert("deepseek/deepseek-v4.1-flash-1017".to_string());
    model_ids.insert("qwen/qwen3.8-27b".to_string());
    model_ids.insert("nvidia/nemotron-3.5-super-vl".to_string());
    model_ids.insert(default_model.to_string());
    for key in input.model_overrides.keys() {
        if !key.trim().is_empty() {
            model_ids.insert(key.trim().to_string());
        }
    }

    let mut models = serde_json::Map::new();
    for id in model_ids {
        let context = context_window_for_with_overrides(&id, &input.model_overrides);
        models.insert(
            id.clone(),
            json!({
                "name": id,
                "reasoning": true,
                "tool_call": true,
                "interleaved": { "field": "reasoning_content" },
                "limit": {
                    "context": context,
                    "output": MAX_OUTPUT_TOKENS,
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
                "name": "FortyTwo (via Tender Proxy)",
                "options": {
                    "baseURL": input.proxy_base_url,
                    "apiKey": input.local_token,
                },
                "models": Value::Object(models),
            }
        }
    });

    if !input.mcp.is_empty() {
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
    let opencode_dir = xdg_config_dir(&root).join("opencode");
    let agents_dir = opencode_dir.join("agents");
    for dir in [
        &agents_dir,
        &xdg_data_dir(&root),
        &xdg_cache_dir(&root),
        &xdg_state_dir(&root),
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
    Ok(root)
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
            parsed["provider"]["fortytwo"]["models"]["deepseek/deepseek-v4.1-flash-1017"]["limit"]
                ["context"],
            1_048_576
        );
        assert_eq!(
            parsed["provider"]["fortytwo"]["models"]["qwen/qwen3.8-27b"]["limit"]["context"],
            262_144
        );
        assert_eq!(
            parsed["provider"]["fortytwo"]["models"]["qwen/qwen3.8-27b"]["limit"]["output"],
            235_929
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
            ..input
        });
        assert_eq!(auto["permission"], "allow");

        let _ = fs::remove_dir_all(&dir);
    }
}
