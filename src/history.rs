use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;
use time::macros::format_description;

use crate::api::{self, EFFORTS, SYSTEM};
use crate::theme::ThemeId;

static ID_SEQ: AtomicU32 = AtomicU32::new(1);

pub const TITLE_LIMIT: usize = 48;
/// Default output token cap, leaving room for reasoning + final answer.
pub const DEFAULT_MAX_TOKENS: u32 = 16_384;

pub struct Prefs {
    pub model: Option<String>,
    pub effort: String,
    pub max_tokens: u32,
    pub show_reasoning: bool,
    pub theme: ThemeId,
    pub system_prompt: String,
}

impl Prefs {
    pub fn from_settings(settings: &Value) -> Prefs {
        let text = |key: &str| settings.get(key).and_then(Value::as_str);
        Prefs {
            model: text("model")
                .filter(|model| !model.is_empty())
                .map(str::to_string),
            effort: text("effort")
                .filter(|effort| EFFORTS.contains(effort))
                .unwrap_or("medium")
                .to_string(),
            max_tokens: settings
                .get("max_tokens")
                .and_then(Value::as_u64)
                .filter(|value| (1..=u64::from(api::MAX_OUTPUT_TOKENS)).contains(value))
                .map_or(DEFAULT_MAX_TOKENS, |value| value as u32),
            show_reasoning: settings
                .get("show_reasoning")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            theme: text("theme")
                .and_then(ThemeId::parse)
                .unwrap_or(ThemeId::DEFAULT),
            system_prompt: text("system_prompt")
                .filter(|prompt| !prompt.trim().is_empty())
                .unwrap_or(SYSTEM)
                .to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    System,
    User,
    Assistant,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }

    fn parse(raw: &str) -> Option<Role> {
        match raw {
            "system" => Some(Role::System),
            "user" => Some(Role::User),
            "assistant" => Some(Role::Assistant),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub role: Role,
    pub content: String,
    pub partial: bool,
    pub reasoning: String,
    pub tokens_in: Option<u32>,
    pub tokens_out: Option<u32>,
    pub tokens_cached: Option<u32>,
}

impl Entry {
    pub fn system(content: impl Into<String>) -> Entry {
        Entry {
            role: Role::System,
            content: content.into(),
            partial: false,
            reasoning: String::new(),
            tokens_in: None,
            tokens_out: None,
            tokens_cached: None,
        }
    }

    pub fn user(content: impl Into<String>) -> Entry {
        Entry {
            role: Role::User,
            content: content.into(),
            partial: false,
            reasoning: String::new(),
            tokens_in: None,
            tokens_out: None,
            tokens_cached: None,
        }
    }

    pub fn assistant(content: impl Into<String>, partial: bool) -> Entry {
        Entry {
            role: Role::Assistant,
            content: content.into(),
            partial,
            reasoning: String::new(),
            tokens_in: None,
            tokens_out: None,
            tokens_cached: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Conversation {
    pub id: String,
    pub created: String,
    pub model: String,
    pub title: String,
    pub title_custom: bool,
    pub messages: Vec<Entry>,
    pub scroll: usize,
    pub stick: bool,
    pub effort: String,
    pub workspace: String,
    pub updated: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Listed {
    pub id: String,
    pub created: String,
    pub updated: String,
    pub title: String,
    pub count: usize,
    pub path: PathBuf,
}

pub fn base_dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("tender-test-{}", std::process::id()));
    }
    if let Ok(root) = std::env::var("TENDER_DIR") {
        if !root.trim().is_empty() {
            return PathBuf::from(root);
        }
    }
    cargo_project_dir().unwrap_or_else(user_config_dir)
}

fn cargo_project_dir() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let executable_dir = executable.parent()?;
    let profile_dir = if executable_dir
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("deps"))
    {
        executable_dir.parent()?
    } else {
        executable_dir
    };
    let is_cargo_profile = profile_dir
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("debug") || name.eq_ignore_ascii_case("release")
        });
    if !is_cargo_profile {
        return None;
    }
    let mut ancestor = profile_dir;
    while let Some(parent) = ancestor.parent() {
        if ancestor
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("target"))
        {
            return Some(parent.to_path_buf());
        }
        ancestor = parent;
    }
    None
}

fn platform_config_parent() -> PathBuf {
    if cfg!(windows) {
        if let Ok(appdata) = std::env::var("APPDATA") {
            if !appdata.trim().is_empty() {
                return PathBuf::from(appdata);
            }
        }
    } else {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.trim().is_empty() {
                return PathBuf::from(xdg);
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home).join(".config");
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn user_config_dir() -> PathBuf {
    platform_config_parent().join("tender")
}

pub fn dir() -> PathBuf {
    base_dir().join("history")
}

pub fn config_path() -> PathBuf {
    base_dir().join("config.json")
}

pub fn sanitize(text: &str, limit: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<&str>>().join(" ");
    if collapsed.is_empty() {
        return "(untitled)".to_string();
    }
    let mut chars = collapsed.chars();
    let mut title: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        title.push('\u{2026}');
    }
    title
}

pub fn title_of(conv: &Conversation) -> String {
    conv.messages
        .iter()
        .find(|entry| entry.role == Role::User && !entry.content.trim().is_empty())
        .map(|entry| sanitize(&entry.content, TITLE_LIMIT))
        .unwrap_or_else(|| "(untitled)".to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recency {
    Today,
    Yesterday,
    Older,
}

impl Recency {
    pub fn label(self) -> &'static str {
        match self {
            Recency::Today => "Today",
            Recency::Yesterday => "Yesterday",
            Recency::Older => "Older",
        }
    }
}

pub fn recency(stamp: &str) -> Recency {
    let date = stamp.get(..10).unwrap_or("");
    if date == today_ymd() {
        Recency::Today
    } else if date == yesterday_ymd() {
        Recency::Yesterday
    } else {
        Recency::Older
    }
}

fn today_ymd() -> String {
    ymd_of(time::OffsetDateTime::now_local().ok())
}

fn yesterday_ymd() -> String {
    let Some(now) = time::OffsetDateTime::now_local().ok() else {
        return String::new();
    };
    ymd_of(Some(now.saturating_sub(time::Duration::DAY)))
}

fn ymd_of(when: Option<time::OffsetDateTime>) -> String {
    let desc = format_description!("[year]-[month]-[day]");
    when.and_then(|now| now.format(&desc).ok())
        .unwrap_or_default()
}

pub fn stamp() -> String {
    let desc = format_description!("[year]-[month]-[day]_[hour]-[minute]-[second]");
    let text = match time::OffsetDateTime::now_local() {
        Ok(now) => now.format(&desc).unwrap_or_default(),
        Err(_) => String::new(),
    };
    if !text.is_empty() {
        return text;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| format!("conv-{}", duration.as_secs()))
        .unwrap_or_else(|_| "conv".to_string())
}

fn free_id(base: String) -> String {
    let path = dir().join(format!("{base}.json"));
    if !path.exists() {
        return base;
    }
    for index in 2..100 {
        let candidate = format!("{base}-{index}");
        if !dir().join(format!("{candidate}.json")).exists() {
            return candidate;
        }
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| format!("{base}-{}", duration.as_millis()))
        .unwrap_or_else(|_| format!("{base}-end"))
}

fn file_component(raw: &str) -> String {
    let component: String = raw
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        .collect();
    if component.is_empty() {
        "conversation".to_string()
    } else {
        component
    }
}

impl Conversation {
    #[cfg(test)]
    pub fn new(model: &str) -> Conversation {
        Self::new_with_system_prompt(model, SYSTEM)
    }

    pub fn new_with_system_prompt(model: &str, system_prompt: &str) -> Conversation {
        let stamp = stamp();
        let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
        let id = free_id(format!("{stamp}-{seq:02}"));
        let created = stamp.replace('_', " ");
        Conversation {
            id,
            created: created.clone(),
            model: model.to_string(),
            title: "(untitled)".to_string(),
            title_custom: false,
            messages: vec![Entry::system(system_prompt)],
            scroll: 0,
            stick: true,
            effort: String::new(),
            workspace: String::new(),
            updated: created,
            path: PathBuf::new(),
        }
    }

    pub fn system_prompt(&self) -> &str {
        self.messages
            .iter()
            .find(|entry| entry.role == Role::System)
            .map(|entry| entry.content.as_str())
            .unwrap_or(SYSTEM)
    }

    pub fn set_system_prompt(&mut self, prompt: impl Into<String>) {
        let prompt = prompt.into();
        if let Some(entry) = self.messages.iter_mut().find(|e| e.role == Role::System) {
            entry.content = prompt;
        } else {
            self.messages.insert(0, Entry::system(prompt));
        }
    }
}

pub fn save(conv: &mut Conversation) -> Result<(), String> {
    write_conversation(conv, &dir())
}

fn other_conversation_has_id(folder: &Path, id: &str, own: &Path) -> bool {
    let Ok(entries) = fs::read_dir(folder) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        if path == own {
            continue;
        }
        let Ok(raw) = fs::read(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_slice::<Value>(&raw) else {
            continue;
        };
        let Some(found) = value.get("id").and_then(Value::as_str) else {
            continue;
        };
        if file_component(found) == id {
            return true;
        }
    }
    false
}

fn conversation_save_path(folder: &Path, conv: &Conversation) -> PathBuf {
    let expected = format!("{}.json", conv.id);
    let name_matches =
        conv.path.file_name().and_then(|name| name.to_str()) == Some(expected.as_str());
    if conv.path.parent() == Some(folder) && name_matches {
        conv.path.clone()
    } else {
        folder.join(expected)
    }
}

fn write_conversation(conv: &mut Conversation, folder: &Path) -> Result<(), String> {
    fs::create_dir_all(folder)
        .map_err(|err| format!("Could not create {}: {err}", folder.display()))?;
    conv.id = file_component(&conv.id);
    if other_conversation_has_id(folder, &conv.id, &conv.path) {
        conv.id = free_id(conv.id.clone());
    }
    conv.updated = now_display();
    if conv.updated.is_empty() {
        conv.updated = conv.created.clone();
    }
    if !conv.title_custom || conv.title.trim().is_empty() {
        conv.title = title_of(conv);
        conv.title_custom = false;
    }
    let mut items = Vec::new();
    for entry in &conv.messages {
        let mut item = json!({ "role": entry.role.as_str(), "content": entry.content });
        if entry.partial {
            item["partial"] = json!(true);
        }
        if !entry.reasoning.is_empty() {
            item["reasoning"] = json!(entry.reasoning);
        }
        if let Some(tokens_in) = entry.tokens_in {
            item["tokens_in"] = json!(tokens_in);
        }
        if let Some(tokens_out) = entry.tokens_out {
            item["tokens_out"] = json!(tokens_out);
        }
        if let Some(tokens_cached) = entry.tokens_cached {
            item["tokens_cached"] = json!(tokens_cached);
        }
        items.push(item);
    }
    let data = json!({
        "id": conv.id,
        "created": conv.created,
        "model": conv.model,
        "title": conv.title,
        "title_custom": conv.title_custom,
        "scroll": conv.scroll,
        "stick": conv.stick,
        "effort": conv.effort,
        "workspace": conv.workspace,
        "updated": conv.updated,
        "messages": items,
    });
    let bytes = serde_json::to_vec_pretty(&data)
        .map_err(|err| format!("Could not prepare the save: {err}"))?;
    let path = conversation_save_path(folder, conv);
    write_atomic(&path, &bytes)?;
    conv.path = path;
    Ok(())
}

/// Writes through a temporary file with owner-only permissions on Unix so a crash mid-write
/// never leaves a truncated file behind or exposes credentials.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    let stem = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("tender");
    let tmp = path.with_file_name(format!(".{stem}.{}.{}.tmp", std::process::id(), seq));

    let write_res = (|| -> std::io::Result<()> {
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
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&tmp, path)
    })();

    write_res.map_err(|err| {
        let _ = fs::remove_file(&tmp);
        format!("Could not save {}: {err}", path.display())
    })
}

pub fn list() -> Vec<Listed> {
    let paths = dir();
    let Ok(entries) = fs::read_dir(&paths) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|value| value.to_str()) != Some("json") {
            continue;
        }
        if path.file_name().and_then(|value| value.to_str()) == Some("config.json") {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("conv")
            .to_string();
        let Ok(raw) = fs::read(&path) else {
            found.push(unreadable_entry(&path, &stem));
            continue;
        };
        let Ok(value) = serde_json::from_slice::<Value>(&raw) else {
            found.push(unreadable_entry(&path, &stem));
            continue;
        };
        if !value.is_object() {
            found.push(unreadable_entry(&path, &stem));
            continue;
        }
        let id = value
            .get("id")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .unwrap_or(&stem)
            .to_string();
        let created = value
            .get("created")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .unwrap_or(&stem.replace('_', " "))
            .to_string();
        let updated = value
            .get("updated")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
            .or_else(|| file_activity(&path))
            .unwrap_or_else(|| created.clone());
        let title = value
            .get("title")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| "(untitled)".to_string());
        let count = value
            .get("messages")
            .and_then(Value::as_array)
            .map(|items| items.len().saturating_sub(1))
            .unwrap_or(0);
        found.push(Listed {
            id,
            created,
            updated,
            title,
            count,
            path,
        });
    }
    found.sort_by(cmp_activity);
    found
}

fn unreadable_entry(path: &Path, stem: &str) -> Listed {
    let created = stem.replace('_', " ");
    let updated = file_activity(path).unwrap_or_else(|| created.clone());
    Listed {
        id: stem.to_string(),
        created,
        updated,
        title: "(unreadable)".to_string(),
        count: 0,
        path: path.to_path_buf(),
    }
}

fn cmp_activity(left: &Listed, right: &Listed) -> std::cmp::Ordering {
    right
        .updated
        .cmp(&left.updated)
        .then_with(|| right.id.cmp(&left.id))
}

pub fn load(path: &Path) -> Option<Conversation> {
    let raw = fs::read(path).ok()?;
    let value = serde_json::from_slice::<Value>(&raw).ok()?;
    if !value.is_object() {
        return None;
    }
    let mut messages = Vec::new();
    if let Some(items) = value.get("messages").and_then(Value::as_array) {
        for item in items {
            let role = item.get("role").and_then(Value::as_str);
            let Some(role) = role.and_then(Role::parse) else {
                continue;
            };
            let content = item.get("content").and_then(Value::as_str).unwrap_or("");
            let partial = item
                .get("partial")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let reasoning = item
                .get("reasoning")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if content.is_empty() && reasoning.is_empty() && !partial {
                continue;
            }
            let opt_u32 = |key: &str| {
                item.get(key)
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
            };
            messages.push(Entry {
                role,
                content: content.to_string(),
                partial,
                reasoning,
                tokens_in: opt_u32("tokens_in"),
                tokens_out: opt_u32("tokens_out"),
                tokens_cached: opt_u32("tokens_cached"),
            });
        }
    }
    if messages.is_empty() {
        return None;
    }
    if messages[0].role != Role::System {
        messages.insert(0, Entry::system(SYSTEM));
    }
    let created = value
        .get("created")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let updated = value
        .get("updated")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| created.clone());
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(file_component)
        .unwrap_or_else(stamp);
    let model = value
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut conv = Conversation {
        id,
        created,
        model,
        title,
        title_custom: value
            .get("title_custom")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        messages,
        scroll: value.get("scroll").and_then(Value::as_u64).unwrap_or(0) as usize,
        stick: value.get("stick").and_then(Value::as_bool).unwrap_or(true),
        effort: value
            .get("effort")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        workspace: value
            .get("workspace")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        updated,
        path: path.to_path_buf(),
    };
    let auto = title_of(&conv);
    if !conv.title_custom
        && !conv.title.is_empty()
        && conv.title != "(untitled)"
        && conv.title != auto
    {
        conv.title_custom = true;
    }
    Some(conv)
}

fn now_display() -> String {
    stamp().replace('_', " ")
}

fn file_activity(path: &Path) -> Option<String> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    let unix = modified
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    let utc = time::OffsetDateTime::from_unix_timestamp(unix).ok()?;
    let offset = time::UtcOffset::current_local_offset().unwrap_or(time::UtcOffset::UTC);
    let local = utc.to_offset(offset);
    let desc = format_description!("[year]-[month]-[day] [hour]-[minute]-[second]");
    local.format(&desc).ok()
}

pub fn remove(path: &Path) -> bool {
    fs::remove_file(path).is_ok()
}

fn markdown_fence(content: &str) -> String {
    let mut max_run = 0usize;
    let mut cur = 0usize;
    for ch in content.chars() {
        if ch == '`' {
            cur += 1;
            max_run = max_run.max(cur);
        } else {
            cur = 0;
        }
    }
    "`".repeat((max_run + 1).max(3))
}

pub fn export(conv: &Conversation) -> Result<PathBuf, String> {
    export_to_dir(&dir(), conv)
}

pub fn export_to_dir(target_dir: &Path, conv: &Conversation) -> Result<PathBuf, String> {
    if !conv.messages.iter().any(|entry| entry.role == Role::User) {
        return Err("Nothing to export.".to_string());
    }
    fs::create_dir_all(target_dir).map_err(|err| err.to_string())?;
    let source_title = if conv.title_custom && !conv.title.trim().is_empty() {
        conv.title.clone()
    } else {
        title_of(conv)
    };
    let raw: String = source_title
        .chars()
        .filter(|entry| entry.is_alphanumeric() || *entry == '-' || *entry == '_' || *entry == ' ')
        .collect();
    let safe = raw.trim().chars().take(32).collect::<String>();
    let safe = safe.trim().to_string();
    let safe = if safe.is_empty() {
        "conversation".to_string()
    } else {
        safe
    };
    let mut body = format!(
        "# Tender: {}\n\n- **ID** : `{}`\n- **Date** : {}\n- **Model** : `{}`\n\n---\n\n",
        conv.title, conv.id, conv.created, conv.model
    );
    for entry in &conv.messages {
        match entry.role {
            Role::System => continue,
            Role::User => {
                body.push_str("### You\n\n");
                body.push_str(&entry.content);
                body.push_str("\n\n---\n\n");
            }
            Role::Assistant => {
                body.push_str("### Tender\n\n");
                if !entry.reasoning.trim().is_empty() {
                    body.push_str("<details>\n<summary>Reasoning</summary>\n\n");
                    body.push_str(entry.reasoning.trim());
                    body.push_str("\n\n</details>\n\n");
                }
                body.push_str(&entry.content);
                if entry.partial {
                    body.push_str("\n\n*(response interrupted)*");
                }
                body.push_str("\n\n---\n\n");
            }
        }
    }
    let path = target_dir.join(format!("export_{}_{}.md", file_component(&conv.id), safe));
    fs::write(&path, body).map_err(|err| err.to_string())?;
    Ok(path)
}

pub fn export_agent_session(
    title: &str,
    session_id: &str,
    model: &str,
    messages: &[crate::app::Message],
    tools: &[crate::harness::types::ToolCallItem],
    diffs: &[crate::harness::types::FileDiff],
) -> Result<PathBuf, String> {
    export_agent_session_to_dir(&dir(), title, session_id, model, messages, tools, diffs)
}

pub fn export_agent_session_to_dir(
    target_dir: &std::path::Path,
    title: &str,
    session_id: &str,
    model: &str,
    messages: &[crate::app::Message],
    tools: &[crate::harness::types::ToolCallItem],
    diffs: &[crate::harness::types::FileDiff],
) -> Result<PathBuf, String> {
    if messages.is_empty() && tools.is_empty() && diffs.is_empty() {
        return Err("There are no Agent messages, tools, or diffs to export.".to_string());
    }
    fs::create_dir_all(target_dir).map_err(|err| err.to_string())?;
    let raw: String = title
        .chars()
        .filter(|entry| entry.is_alphanumeric() || *entry == '-' || *entry == '_' || *entry == ' ')
        .collect();
    let safe_title = raw.trim().chars().take(32).collect::<String>();
    let safe_title = safe_title.trim().to_string();
    let safe_title = if safe_title.is_empty() {
        "agent-session".to_string()
    } else {
        safe_title
    };
    let mut body = format!(
        "# Tender (Agent): {title}\n\n- **Session ID** : `{session_id}`\n- **Model** : `{model}`\n\n---\n\n"
    );
    for msg in messages {
        match msg.kind {
            crate::app::Kind::User => {
                body.push_str("### You\n\n");
                body.push_str(&msg.body);
                body.push_str("\n\n---\n\n");
            }
            crate::app::Kind::Assistant => {
                body.push_str("### Tender\n\n");
                if !msg.reasoning.trim().is_empty() {
                    body.push_str("<details>\n<summary>Reasoning</summary>\n\n");
                    body.push_str(msg.reasoning.trim());
                    body.push_str("\n\n</details>\n\n");
                }
                body.push_str(&msg.body);
                if msg.partial {
                    body.push_str("\n\n*(response interrupted)*");
                }
                body.push_str("\n\n---\n\n");
            }
            _ => {}
        }
    }
    if !tools.is_empty() {
        body.push_str("## Tool Calls\n\n");
        for tool in tools {
            let summary = tool
                .title
                .as_deref()
                .filter(|t| !t.trim().is_empty())
                .unwrap_or(&tool.input_summary);
            let status = format!("{:?}", tool.status).to_lowercase();
            body.push_str(&format!(
                "<details>\n<summary>{} ({status}) — {summary}</summary>\n\n",
                tool.tool
            ));
            if !tool.input_detail.trim().is_empty() {
                let text = tool.input_detail.trim();
                let fence = markdown_fence(text);
                body.push_str("**Input:**\n");
                body.push_str(&fence);
                body.push_str("json\n");
                body.push_str(text);
                body.push('\n');
                body.push_str(&fence);
                body.push_str("\n\n");
            }
            if let Some(output) = tool.output.as_deref().filter(|s| !s.trim().is_empty()) {
                let text = output.trim();
                let fence = markdown_fence(text);
                body.push_str("**Output:**\n");
                body.push_str(&fence);
                body.push_str("text\n");
                body.push_str(text);
                body.push('\n');
                body.push_str(&fence);
                body.push_str("\n\n");
            }
            if let Some(err) = tool.error.as_deref().filter(|s| !s.trim().is_empty()) {
                let text = err.trim();
                let fence = markdown_fence(text);
                body.push_str("**Error:**\n");
                body.push_str(&fence);
                body.push_str("text\n");
                body.push_str(text);
                body.push('\n');
                body.push_str(&fence);
                body.push_str("\n\n");
            }
            body.push_str("</details>\n\n");
        }
    }
    if !diffs.is_empty() {
        body.push_str("## File Diffs\n\n");
        for diff in diffs {
            let patch = diff.patch.trim();
            let fence = markdown_fence(patch);
            body.push_str(&format!(
                "<details>\n<summary>{} (+{}/-{})</summary>\n\n{fence}diff\n{patch}\n{fence}\n\n</details>\n\n",
                diff.file, diff.additions, diff.deletions
            ));
        }
    }
    let path = target_dir.join(format!(
        "export_agent_{}_{}.md",
        file_component(session_id),
        safe_title
    ));
    fs::write(&path, body).map_err(|err| err.to_string())?;
    Ok(path)
}

pub fn load_settings() -> Value {
    let value = fs::read(config_path())
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .unwrap_or_else(|| json!({}));
    if value.is_object() {
        value
    } else {
        json!({})
    }
}

pub fn settings_load_error() -> Option<String> {
    let path = config_path();
    match fs::read(&path) {
        Err(err) if err.kind() == ErrorKind::NotFound => None,
        Err(err) => Some(format!("Could not read {}: {err}", path.display())),
        Ok(raw) => match serde_json::from_slice::<Value>(&raw) {
            Ok(value) if value.is_object() => None,
            Ok(_) => Some(format!(
                "Settings in {} are not a JSON object.",
                path.display()
            )),
            Err(err) => Some(format!("Could not read {}: {err}", path.display())),
        },
    }
}

pub fn config_is_corrupt() -> bool {
    settings_load_error().is_some()
}

pub fn save_settings(value: &Value) -> Result<(), String> {
    let Some(patch) = value.as_object() else {
        return Err("Settings must be a JSON object.".to_string());
    };
    let path = config_path();
    let lock_path = path.with_file_name("config.json.lock");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Could not create {}: {err}", parent.display()))?;
    }
    let mut locked = false;
    let result = (|| -> Result<(), String> {
        acquire_settings_lock(&lock_path)?;
        locked = true;
        let mut current = read_settings_for_merge(&path)?;
        let Some(base) = current.as_object_mut() else {
            return Err(format!(
                "Settings in {} must be a JSON object.",
                path.display()
            ));
        };
        for (key, item) in patch {
            base.insert(key.clone(), item.clone());
        }
        let bytes = serde_json::to_vec_pretty(&current)
            .map_err(|err| format!("Could not encode settings: {err}"))?;
        write_atomic(&path, &bytes)
    })();
    if locked {
        let _ = fs::remove_file(&lock_path);
    }
    result
}

fn acquire_settings_lock(lock_path: &Path) -> Result<(), String> {
    for _ in 0..20 {
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(lock_path)
        {
            Ok(_) => return Ok(()),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(err) => return Err(format!("Could not lock settings: {err}")),
        }
    }
    Err("Could not lock settings.".to_string())
}

fn read_settings_for_merge(path: &Path) -> Result<Value, String> {
    match fs::read(path) {
        Ok(raw) => match serde_json::from_slice::<Value>(&raw) {
            Ok(value) if value.is_object() => Ok(value),
            _ => Ok(json!({})),
        },
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(json!({})),
        Err(err) => Err(format!("Could not read {}: {err}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_and_truncates_text() {
        assert_eq!(sanitize("  hello   world  ", 20), "hello world");
        assert_eq!(sanitize("abcdefghij", 5), "abcde…");
        assert_eq!(sanitize("   ", 10), "(untitled)");
    }

    #[test]
    fn cleans_file_component() {
        assert_eq!(file_component("conv 2026-11-04!"), "conv2026-11-04");
        assert_eq!(file_component("@#$%^"), "conversation");
    }

    #[test]
    fn recency_groups_today_and_older() {
        let today = today_ymd();
        assert_eq!(recency(&format!("{today} 12:00:00")), Recency::Today);
        assert_eq!(recency("1999-01-01 00:00:00"), Recency::Older);
    }

    #[test]
    fn unique_ids_even_in_the_same_second() {
        let a = Conversation::new("model-x");
        let b = Conversation::new("model-x");
        assert_ne!(a.id, b.id);
        assert!(a.id.contains('-'));
        assert!(b.id.contains('-'));
    }

    #[test]
    fn auto_title_from_first_user_message_and_keeps_scroll() {
        let folder =
            std::env::temp_dir().join(format!("tender-hist-{}-scroll", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let mut conv = Conversation::new("model-x");
        conv.messages.push(Entry::user("Explain iterators in rust"));
        conv.scroll = 9;
        conv.stick = false;
        conv.effort = "high".to_string();
        write_conversation(&mut conv, &folder).unwrap();
        assert_eq!(conv.title, "Explain iterators in rust");
        let loaded = load(&folder.join(format!("{}.json", conv.id))).unwrap();
        assert_eq!(loaded.title, "Explain iterators in rust");
        assert_eq!(loaded.scroll, 9);
        assert!(!loaded.stick);
        assert_eq!(loaded.effort, "high");
        assert!(!loaded.updated.is_empty());
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn activity_sorts_newest_conversations_first() {
        let today = today_ymd();
        let newer = Listed {
            id: "a".into(),
            created: "2020-01-01 00:00:00".into(),
            updated: format!("{today} 18:00:00"),
            title: "new".into(),
            count: 1,
            path: PathBuf::from("a.json"),
        };
        let older = Listed {
            id: "b".into(),
            created: "2024-01-01 00:00:00".into(),
            updated: "2024-01-01 09:00:00".into(),
            title: "old".into(),
            count: 1,
            path: PathBuf::from("b.json"),
        };
        let mut items = [older, newer];
        items.sort_by(cmp_activity);
        assert_eq!(items[0].id, "a");
        assert_eq!(recency(&items[0].updated), Recency::Today);
        assert_eq!(recency(&items[1].updated), Recency::Older);
    }

    #[test]
    fn computes_title_of_conversation() {
        let mut conv = Conversation::new("model-x");
        assert_eq!(title_of(&conv), "(untitled)");
        conv.messages.push(Entry::user("  Hello world !  "));
        assert_eq!(title_of(&conv), "Hello world !");
    }

    #[test]
    fn rejects_export_without_user_messages() {
        let conv = Conversation::new("model-x");
        assert!(export(&conv).is_err());
    }

    #[test]
    fn keeps_a_custom_title_and_the_reasoning() {
        let folder = std::env::temp_dir().join(format!("tender-hist-{}-title", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let mut conv = Conversation::new("qwen/qwen3.8-27b");
        conv.messages.push(Entry::user("hello"));
        let mut assistant = Entry::assistant("salut", false);
        assistant.reasoning = "private reasoning".to_string();
        assistant.tokens_in = Some(1_200);
        assistant.tokens_out = Some(340);
        assistant.tokens_cached = Some(800);
        conv.messages.push(assistant);
        conv.title = "Chosen title".to_string();
        conv.title_custom = true;
        write_conversation(&mut conv, &folder).unwrap();
        assert_eq!(conv.title, "Chosen title");
        let loaded = load(&folder.join(format!("{}.json", conv.id))).unwrap();
        assert!(loaded.title_custom);
        assert_eq!(loaded.title, "Chosen title");
        let last = loaded.messages.last().unwrap();
        assert_eq!(last.reasoning, "private reasoning");
        assert_eq!(last.tokens_in, Some(1_200));
        assert_eq!(last.tokens_out, Some(340));
        assert_eq!(last.tokens_cached, Some(800));
        conv.messages.push(Entry::user("suite"));
        write_conversation(&mut conv, &folder).unwrap();
        assert_eq!(conv.title, "Chosen title");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn load_keeps_reasoning_only_and_partial_entries() {
        let folder =
            std::env::temp_dir().join(format!("tender-hist-{}-partial", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let mut conv = Conversation::new("model-x");
        conv.messages.push(Entry::user("hello"));
        let mut assistant = Entry::assistant("", true);
        assistant.reasoning = "thinking".to_string();
        conv.messages.push(assistant);
        write_conversation(&mut conv, &folder).unwrap();
        let loaded = load(&folder.join(format!("{}.json", conv.id))).unwrap();
        let last = loaded.messages.last().unwrap();
        assert!(last.partial);
        assert_eq!(last.reasoning, "thinking");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn manages_custom_system_prompt() {
        let mut conv = Conversation::new("model-x");
        assert_eq!(conv.system_prompt(), SYSTEM);
        conv.set_system_prompt("You are a security expert.");
        assert_eq!(conv.system_prompt(), "You are a security expert.");
        assert_eq!(conv.messages[0].role, Role::System);
        assert_eq!(conv.messages[0].content, "You are a security expert.");
    }

    #[test]
    fn app_config_dir_is_named_tender() {
        assert_eq!(
            user_config_dir().file_name().and_then(|name| name.to_str()),
            Some("tender")
        );
    }

    #[test]
    fn prefs_default_max_tokens_leaves_room_for_reasoning() {
        let default_prefs = Prefs::from_settings(&json!({}));
        assert_eq!(default_prefs.max_tokens, DEFAULT_MAX_TOKENS);
        assert!(default_prefs.max_tokens >= 16_384);

        let custom = Prefs::from_settings(&json!({ "max_tokens": 4096 }));
        assert_eq!(custom.max_tokens, 4096);
    }

    #[test]
    fn exports_agent_session_with_details_blocks_for_tools_and_diffs() {
        use crate::app::{Kind, Message};
        use crate::harness::types::{FileDiff, ToolCallItem, ToolCallStatus};

        let folder =
            std::env::temp_dir().join(format!("tender-hist-{}-agent-export", std::process::id()));
        let _ = fs::remove_dir_all(&folder);

        let user = Message {
            kind: Kind::User,
            body: "Add unit test".into(),
            ..Message::new(Kind::User, "")
        };
        let assistant = Message {
            kind: Kind::Assistant,
            body: "Added the test.".into(),
            reasoning: "Inspect test helper first.".into(),
            tokens_in: Some(100),
            tokens_out: Some(20),
            ..Message::new(Kind::Assistant, "")
        };
        let tool = ToolCallItem {
            id: "call_1".into(),
            message_id: "msg_1".into(),
            tool: "bash".into(),
            title: Some("cargo test".into()),
            status: ToolCallStatus::Completed,
            input_summary: "cargo test".into(),
            input_detail: "{\"cmd\":\"cargo test\"}".into(),
            output: Some("181 passed".into()),
            diff: None,
            error: None,
            started_ms: Some(1),
            ended_ms: Some(2),
        };
        let diff = FileDiff {
            file: "src/lib.rs".into(),
            patch: "@@ -1 +1 @@\n-old\n+new".into(),
            additions: 1,
            deletions: 1,
            status: Some("modified".into()),
        };

        let path = export_agent_session_to_dir(
            &folder,
            "Agent Test",
            "ses_42",
            "qwen/qwen3.8-27b",
            &[user, assistant],
            &[tool],
            &[diff],
        )
        .expect("export agent markdown");
        let content = fs::read_to_string(&path).expect("read exported markdown");
        assert!(content.contains("<details>\n<summary>Reasoning</summary>"));
        assert!(content.contains("<summary>bash (completed) — cargo test</summary>"));
        assert!(content.contains("<summary>src/lib.rs (+1/-1)</summary>"));
        assert!(content.contains("```diff"));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn regression_export_uses_custom_title_and_escapes_inner_backticks() {
        use crate::app::{Kind, Message};
        use crate::harness::types::{ToolCallItem, ToolCallStatus};

        let folder =
            std::env::temp_dir().join(format!("tender-hist-{}-fence-export", std::process::id()));
        let _ = fs::remove_dir_all(&folder);

        let mut conv = Conversation::new("qwen/qwen3.8-27b");
        conv.title = "Custom Heading Title".to_string();
        conv.title_custom = true;
        conv.messages.push(Entry::user("Hello"));
        let md_path = export_to_dir(&folder, &conv).expect("export chat");
        let md = fs::read_to_string(&md_path).unwrap();
        assert!(md.starts_with("# Tender: Custom Heading Title\n"));
        assert!(md_path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.contains("Custom Heading Title")));

        let tool = ToolCallItem {
            id: "call_fence".into(),
            message_id: "msg_fence".into(),
            tool: "bash".into(),
            title: Some("fence test".into()),
            status: ToolCallStatus::Completed,
            input_summary: "cat file.md".into(),
            input_detail: "```rs\nfn a() {}\n```".into(),
            output: Some("```text\nhi\n```".into()),
            diff: None,
            error: None,
            started_ms: Some(1),
            ended_ms: Some(2),
        };
        let agent_path = export_agent_session_to_dir(
            &folder,
            "Fence Check",
            "ses_fence",
            "qwen/qwen3.8-27b",
            &[Message::new(Kind::User, "check")],
            &[tool],
            &[],
        )
        .expect("export agent fence");
        let agent_md = fs::read_to_string(&agent_path).unwrap();
        assert!(agent_md.contains("````json\n```rs\nfn a() {}\n```\n````"));
        assert!(agent_md.contains("````text\n```text\nhi\n```\n````"));
        let _ = fs::remove_dir_all(&folder);
    }

    fn conversation_fixture(id: &str, title: &str) -> String {
        format!(
            r#"{{"id":"{id}","created":"2020-01-01 00:00:00","model":"m","title":"{title}","title_custom":true,"messages":[{{"role":"system","content":"sys"}},{{"role":"user","content":"hi"}}]}}"#
        )
    }

    #[test]
    fn save_does_not_replace_a_different_file_with_the_same_id() {
        let folder = dir();
        fs::create_dir_all(&folder).unwrap();
        let id = format!("auditdup{}", std::process::id());
        let first_path = folder.join(format!("{id}.json"));
        let second_path = folder.join(format!("{id}-copy.json"));
        let first = conversation_fixture(&id, "first-title");
        fs::write(&first_path, &first).unwrap();
        fs::write(&second_path, conversation_fixture(&id, "second-title")).unwrap();
        let before = fs::read(&first_path).unwrap();
        let mut conv = load(&second_path).expect("second conversation");
        assert_eq!(conv.path, second_path);
        save(&mut conv).unwrap();
        assert_eq!(fs::read(&first_path).unwrap(), before);
        assert_ne!(conv.id, id);
        let written = fs::read_to_string(folder.join(format!("{}.json", conv.id))).unwrap();
        assert!(written.contains("second-title"));
        let _ = fs::remove_file(&first_path);
        let _ = fs::remove_file(&second_path);
        let _ = fs::remove_file(folder.join(format!("{}.json", conv.id)));
    }

    #[test]
    fn list_shows_unreadable_json() {
        let folder = dir();
        fs::create_dir_all(&folder).unwrap();
        let stem = format!("unreadable-{}", std::process::id());
        let path = folder.join(format!("{stem}.json"));
        fs::write(&path, b"{not json").unwrap();
        let item = list().into_iter().find(|item| item.id == stem).unwrap();
        assert_eq!(item.title, "(unreadable)");
        assert!(load(&path).is_none());
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn save_settings_merges_a_key_and_replaces_corrupt_json() {
        let path = config_path();
        let lock_path = path.with_file_name("config.json.lock");
        let _ = fs::create_dir_all(path.parent().unwrap());
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(&lock_path);
        assert!(!config_is_corrupt());
        assert!(settings_load_error().is_none());

        fs::write(&path, r#"{"keep":1}"#).unwrap();
        save_settings(&json!({"extra": true})).unwrap();
        assert!(!lock_path.exists());
        let merged = load_settings();
        assert_eq!(merged["keep"], 1);
        assert_eq!(merged["extra"], true);

        fs::write(&path, b"not-json").unwrap();
        assert!(config_is_corrupt());
        let err = settings_load_error().unwrap();
        assert!(err.contains("Could not read"));
        assert!(load_settings().as_object().unwrap().is_empty());
        save_settings(&json!({"theme": "ink"})).unwrap();
        assert!(!config_is_corrupt());
        assert_eq!(load_settings()["theme"], "ink");
        assert!(load_settings().get("keep").is_none());
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(&lock_path);
    }
}
