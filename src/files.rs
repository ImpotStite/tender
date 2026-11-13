use std::fs;
use std::path::{Path, PathBuf};

const MAX_FILES: usize = 500;
const MAX_BYTES: u64 = 256 * 1024;
const SKIP_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "dist",
    "build",
    ".cursor",
    ".idea",
    ".vscode",
];

pub fn workspace_root() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn suggestions(root: &Path, prefix: &str) -> Vec<(String, String)> {
    let needle = prefix.trim_start_matches('@').to_lowercase();
    let files = list_files(root);
    let mut counts = std::collections::HashMap::<String, usize>::new();
    for path in &files {
        if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
            *counts.entry(name.to_lowercase()).or_insert(0) += 1;
        }
    }
    let mut out = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(path.as_path())
            .to_string_lossy()
            .replace('\\', "/");
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(rel.as_str());
        let unique = counts.get(&name.to_lowercase()).copied().unwrap_or(0) == 1;
        let short = if unique {
            format!("@{name}")
        } else {
            format!("@{rel}")
        };
        let long = format!("@{rel}");
        let hay = format!("{short} {long}").to_lowercase();
        if needle.is_empty() || hay.contains(&needle) || name.to_lowercase().starts_with(&needle) {
            let label = if unique { short } else { long };
            out.push((label, rel));
        }
        if out.len() >= 12 {
            break;
        }
    }
    out
}

pub fn expand_user(text: &str, root: &Path) -> String {
    let mentions = mentions(text);
    if mentions.is_empty() {
        return text.to_string();
    }
    let mut body = text.to_string();
    let mut attached = Vec::new();
    for (_, _, token) in &mentions {
        match read_mention(root, token) {
            Ok((label, contents)) => {
                attached.push(format!("\n\n<file path=\"{label}\">\n{contents}\n</file>"));
            }
            Err(_) => {}
        }
    }
    if attached.is_empty() {
        return body;
    }
    body.push_str("\n\nAttached files:");
    body.push_str(&attached.join(""));
    body
}

pub fn current_mention(text: &str, cursor: usize) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    if cursor > chars.len() {
        return None;
    }
    let mut start = cursor.min(chars.len());
    while start > 0 {
        let ch = chars[start - 1];
        if ch.is_whitespace() {
            break;
        }
        start -= 1;
    }
    if start >= chars.len() || chars[start] != '@' || cursor <= start {
        return None;
    }
    Some(chars[start..cursor.min(chars.len())].iter().collect())
}

fn mentions(text: &str) -> Vec<(usize, usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '@' && (i == 0 || chars[i - 1].is_whitespace()) {
            let start = i;
            i += 1;
            while i < chars.len() && !chars[i].is_whitespace() {
                i += 1;
            }
            let mut end = i;
            while end > start + 1 {
                let last = chars[end - 1];
                if matches!(last, ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '.') {
                    if last == '.' && end > start + 2 {
                        let prev = chars[end - 2];
                        if prev.is_ascii_alphanumeric() {
                            break;
                        }
                    }
                    end -= 1;
                    continue;
                }
                break;
            }
            if end > start + 1 {
                let token: String = chars[start + 1..end].iter().collect();
                if !token.is_empty() {
                    out.push((start, end, token));
                }
            }
            continue;
        }
        i += 1;
    }
    out
}

fn read_mention(root: &Path, token: &str) -> Result<(String, String), ()> {
    let token = token.replace('\\', "/");
    let direct = PathBuf::from(&token);
    let candidates = if direct.is_absolute() {
        vec![direct]
    } else {
        let mut list = vec![root.join(&token)];
        if !token.contains('/') {
            if let Some(found) = find_unique(root, &token) {
                list.insert(0, found);
            }
        }
        list
    };
    for path in candidates {
        if !path.is_file() {
            continue;
        }
        let meta = fs::metadata(&path).map_err(|_| ())?;
        if meta.len() > MAX_BYTES {
            continue;
        }
        let bytes = fs::read(&path).map_err(|_| ())?;
        if bytes.contains(&0) {
            continue;
        }
        let contents = String::from_utf8(bytes).map_err(|_| ())?;
        let label = path
            .strip_prefix(root)
            .unwrap_or(path.as_path())
            .to_string_lossy()
            .replace('\\', "/");
        return Ok((label, contents));
    }
    Err(())
}

fn find_unique(root: &Path, name: &str) -> Option<PathBuf> {
    let needle = name.to_lowercase();
    let mut found = None;
    for path in list_files(root) {
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if file_name.to_lowercase() == needle {
            if found.is_some() {
                return None;
            }
            found = Some(path);
        }
    }
    found
}

fn list_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    visit(root, root, 0, &mut out);
    out.sort();
    out
}

fn visit(root: &Path, dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if out.len() >= MAX_FILES || depth > 6 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        if out.len() >= MAX_FILES {
            return;
        }
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            let skip = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| SKIP_DIRS.iter().any(|skip| skip.eq_ignore_ascii_case(name)));
            if !skip {
                dirs.push(path);
            }
            continue;
        }
        if meta.is_file() {
            out.push(path);
        }
    }
    for child in dirs {
        visit(root, &child, depth + 1, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_mention_reads_the_token_under_the_cursor() {
        assert_eq!(current_mention("see @app", 8).as_deref(), Some("@app"));
        assert_eq!(current_mention("see @app.rs now", 4), None);
        assert_eq!(current_mention("@src/ui", 7).as_deref(), Some("@src/ui"));
    }

    #[test]
    fn expand_user_attaches_a_workspace_file() {
        let folder = std::env::temp_dir().join(format!("tender-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("note.txt"), "hello from disk").unwrap();
        let expanded = expand_user("read @note.txt please", &folder);
        assert!(expanded.contains("hello from disk"));
        assert!(expanded.contains("note.txt"));
        let _ = fs::remove_dir_all(&folder);
    }
}
