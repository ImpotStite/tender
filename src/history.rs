use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use time::macros::format_description;

use crate::api::SYSTEM;

pub const TITLE_LIMIT: usize = 48;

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
}

impl Entry {
    pub fn system(content: impl Into<String>) -> Entry {
        Entry {
            role: Role::System,
            content: content.into(),
            partial: false,
            reasoning: String::new(),
        }
    }

    pub fn user(content: impl Into<String>) -> Entry {
        Entry {
            role: Role::User,
            content: content.into(),
            partial: false,
            reasoning: String::new(),
        }
    }

    pub fn assistant(content: impl Into<String>, partial: bool) -> Entry {
        Entry {
            role: Role::Assistant,
            content: content.into(),
            partial,
            reasoning: String::new(),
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
}

#[derive(Clone, Debug)]
pub struct Listed {
    pub id: String,
    pub created: String,
    pub title: String,
    pub count: usize,
    pub path: PathBuf,
}

pub fn base_dir() -> PathBuf {
    for var in ["TENDER_DIR", "FORTYTWO_ENGINE_DIR", "FORTYTWO_DIR"] {
        if let Ok(root) = std::env::var(var) {
            if !root.trim().is_empty() {
                return PathBuf::from(root);
            }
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

fn resolve_app_dir(parent: &Path) -> PathBuf {
    let current = parent.join("tender");
    if current.exists() {
        return current;
    }
    for name in ["fortytwo-engine", "fortytwo"] {
        let legacy = parent.join(name);
        if legacy.exists() {
            if fs::rename(&legacy, &current).is_ok() {
                return current;
            }
            return legacy;
        }
    }
    current
}

fn user_config_dir() -> PathBuf {
    resolve_app_dir(&platform_config_parent())
}

fn resolve_history_dir(root: &Path) -> PathBuf {
    let current = root.join("history");
    let legacy = root.join("historique");
    if !current.exists() && legacy.exists() {
        if fs::rename(&legacy, &current).is_ok() {
            return current;
        }
        return legacy;
    }
    current
}

pub fn dir() -> PathBuf {
    resolve_history_dir(&base_dir())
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
    #[allow(dead_code)]
    pub fn new(model: &str) -> Conversation {
        Self::new_with_system_prompt(model, SYSTEM)
    }

    pub fn new_with_system_prompt(model: &str, system_prompt: &str) -> Conversation {
        let stamp = stamp();
        let id = free_id(stamp.clone());
        let created = stamp.replace('_', " ");
        Conversation {
            id,
            created,
            model: model.to_string(),
            title: "(untitled)".to_string(),
            title_custom: false,
            messages: vec![Entry {
                role: Role::System,
                content: system_prompt.to_string(),
                partial: false,
                reasoning: String::new(),
            }],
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

fn write_conversation(conv: &mut Conversation, folder: &Path) -> Result<(), String> {
    fs::create_dir_all(folder)
        .map_err(|err| format!("Could not create {}: {err}", folder.display()))?;
    conv.id = file_component(&conv.id);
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
        items.push(item);
    }
    let data = json!({
        "id": conv.id,
        "created": conv.created,
        "model": conv.model,
        "title": conv.title,
        "title_custom": conv.title_custom,
        "messages": items,
    });
    let bytes = serde_json::to_vec_pretty(&data)
        .map_err(|err| format!("Could not prepare the save: {err}"))?;
    let path = folder.join(format!("{}.json", conv.id));
    fs::write(&path, bytes).map_err(|err| format!("Could not save {}: {err}", path.display()))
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
        let Ok(raw) = fs::read(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_slice::<Value>(&raw) else {
            continue;
        };
        if !value.is_object() {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("conv")
            .to_string();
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
            title,
            count,
            path,
        });
    }
    found.sort_by(|left, right| right.id.cmp(&left.id));
    found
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
            if content.is_empty() {
                continue;
            }
            let partial = item
                .get("partial")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let reasoning = item
                .get("reasoning")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            messages.push(Entry {
                role,
                content: content.to_string(),
                partial,
                reasoning,
            });
        }
    }
    if messages.is_empty() {
        return None;
    }
    if messages[0].role != Role::System {
        messages.insert(
            0,
            Entry {
                role: Role::System,
                content: SYSTEM.to_string(),
                partial: false,
                reasoning: String::new(),
            },
        );
    }
    let created = value
        .get("created")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(file_component)
        .unwrap_or_else(|| time_fallback_id());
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

fn time_fallback_id() -> String {
    stamp()
}

pub fn remove(path: &Path) -> bool {
    fs::remove_file(path).is_ok()
}

pub fn export(conv: &Conversation) -> Result<PathBuf, String> {
    if !conv.messages.iter().any(|entry| entry.role == Role::User) {
        return Err("Nothing to export.".to_string());
    }
    let paths = dir();
    fs::create_dir_all(&paths).map_err(|err| err.to_string())?;
    let raw: String = title_of(conv)
        .chars()
        .filter(|entry| entry.is_alphanumeric() || *entry == '-' || *entry == '_' || *entry == ' ')
        .collect();
    let safe: String = raw.trim().chars().take(32).collect();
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
    let path = paths.join(format!("export_{}_{}.md", file_component(&conv.id), safe));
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

pub fn save_settings(value: &Value) -> Result<(), String> {
    let Some(patch) = value.as_object() else {
        return Err("Settings must be a JSON object.".to_string());
    };
    let path = config_path();
    let mut current = match fs::read(&path) {
        Ok(raw) => serde_json::from_slice::<Value>(&raw)
            .map_err(|err| format!("Could not read {}: {err}", path.display()))?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(err) => return Err(format!("Could not read {}: {err}", path.display())),
    };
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
    fs::create_dir_all(base_dir())
        .map_err(|err| format!("Could not create {}: {err}", base_dir().display()))?;
    fs::write(&path, bytes).map_err(|err| format!("Could not save {}: {err}", path.display()))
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
        let folder =
            std::env::temp_dir().join(format!("tender-hist-{}-title", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let mut conv = Conversation::new("qwen/qwen3.8-27b");
        conv.messages.push(Entry::user("hello"));
        let mut assistant = Entry::assistant("salut", false);
        assistant.reasoning = "private reasoning".to_string();
        conv.messages.push(assistant);
        conv.title = "Chosen title".to_string();
        conv.title_custom = true;
        write_conversation(&mut conv, &folder).unwrap();
        assert_eq!(conv.title, "Chosen title");
        let loaded = load(&folder.join(format!("{}.json", conv.id))).unwrap();
        assert!(loaded.title_custom);
        assert_eq!(loaded.title, "Chosen title");
        assert_eq!(
            loaded.messages.last().unwrap().reasoning,
            "private reasoning"
        );
        conv.messages.push(Entry::user("suite"));
        write_conversation(&mut conv, &folder).unwrap();
        assert_eq!(conv.title, "Chosen title");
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
        let root = std::env::temp_dir().join(format!("tender-cfg-{}-name", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        assert_eq!(
            resolve_app_dir(&root)
                .file_name()
                .and_then(|name| name.to_str()),
            Some("tender")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn migrates_legacy_app_config_folder() {
        let root =
            std::env::temp_dir().join(format!("tender-cfg-{}-migrate", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let legacy = root.join("fortytwo-engine");
        fs::create_dir_all(&legacy).unwrap();
        fs::write(legacy.join("config.json"), "{}").unwrap();
        let resolved = resolve_app_dir(&root);
        assert_eq!(resolved, root.join("tender"));
        assert!(resolved.join("config.json").exists());
        assert!(!legacy.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn migrates_legacy_history_folder() {
        let root = std::env::temp_dir().join(format!(
            "tender-hist-{}-migrate",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let legacy = root.join("historique");
        fs::create_dir_all(&legacy).unwrap();
        fs::write(legacy.join("note.txt"), "kept").unwrap();
        let resolved = resolve_history_dir(&root);
        assert_eq!(resolved, root.join("history"));
        assert!(resolved.join("note.txt").exists());
        assert!(!legacy.exists());
        assert_eq!(resolve_history_dir(&root), root.join("history"));
        let _ = fs::remove_dir_all(&root);
    }
}
