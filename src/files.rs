use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ignore::gitignore::GitignoreBuilder;

use crate::text::base64;

/// Suggestions are recomputed on every frame, so the workspace walk is reused briefly.
const INDEX_TTL: Duration = Duration::from_secs(2);
static INDEX: Mutex<Option<(PathBuf, Instant, Vec<PathBuf>)>> = Mutex::new(None);
static REFRESHING: AtomicBool = AtomicBool::new(false);

const MAX_FILES: usize = 4_000;
const MAX_BYTES: u64 = 256 * 1024;
const MAX_IMAGE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_IMAGE_TOTAL_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ATTACHMENT_BYTES: u64 = 1024 * 1024;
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

pub fn resolve_workspace_dir(launch: &Path, raw: &str) -> Result<PathBuf, String> {
    let path = if raw.eq_ignore_ascii_case("reset") {
        launch.to_path_buf()
    } else {
        let candidate = PathBuf::from(raw);
        let resolved = if candidate.is_absolute() {
            candidate
        } else {
            launch.join(candidate)
        };
        resolved.canonicalize().unwrap_or(resolved)
    };
    if !path.is_dir() {
        return Err(format!("Not a folder: {}.", path.display()));
    }
    Ok(path)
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

#[cfg(test)]
pub fn expand_user(text: &str, root: &Path) -> String {
    expand_parts(text, root).0
}

/// Returns `(label, is_image)` for each `@mention` in `text` that resolves to a valid attachment.
pub fn attached_labels(text: &str, root: &Path) -> Vec<(String, bool)> {
    plan_mentions(text, root)
        .0
        .into_iter()
        .map(|item| (item.label, item.is_image))
        .collect()
}

pub fn user_content(text: &str, root: &Path) -> serde_json::Value {
    let (body, images) = expand_parts(text, root);
    if images.is_empty() {
        return serde_json::Value::String(body);
    }
    let mut parts = vec![serde_json::json!({ "type": "text", "text": body })];
    for (mime, bytes) in images {
        let url = format!("data:{mime};base64,{}", base64(&bytes));
        parts.push(serde_json::json!({
            "type": "image_url",
            "image_url": { "url": url }
        }));
    }
    serde_json::Value::Array(parts)
}

fn expand_parts(text: &str, root: &Path) -> (String, Vec<(&'static str, Vec<u8>)>) {
    let mentions = mentions(text);
    if mentions.is_empty() {
        return (text.to_string(), Vec::new());
    }
    let (planned, _) = plan_mentions(text, root);
    let mut body = text.to_string();
    let mut attached = Vec::new();
    let mut images = Vec::new();
    for item in planned {
        match load_planned(&item) {
            Ok(Attachment::Text { label, contents }) => {
                let label = escape_file_attr(&label);
                let contents = escape_file_body(&contents);
                attached.push(format!("\n\n<file path=\"{label}\">\n{contents}\n</file>"));
            }
            Ok(Attachment::Image { mime, bytes }) => images.push((mime, bytes)),
            Err(()) => {}
        }
    }
    if !attached.is_empty() {
        body.push_str("\n\nAttached files:");
        body.push_str(&attached.join(""));
    }
    (body, images)
}

struct Planned {
    path: PathBuf,
    label: String,
    is_image: bool,
    len: u64,
}

fn plan_mentions(text: &str, root: &Path) -> (Vec<Planned>, Vec<String>) {
    let mut used_text = 0u64;
    let mut used_images = 0u64;
    let mut seen_paths = HashSet::new();
    let mut seen_unresolved = HashSet::new();
    let mut planned = Vec::new();
    let mut unresolved = Vec::new();
    for (_, _, token) in mentions(text) {
        let rem_text = MAX_ATTACHMENT_BYTES.saturating_sub(used_text);
        let rem_image = MAX_IMAGE_TOTAL_BYTES.saturating_sub(used_images);
        match resolve_attachment_meta(root, &token, rem_text, rem_image) {
            Some((path, (label, is_image), len)) => {
                if seen_paths.insert(path.clone()) {
                    if is_image {
                        used_images = used_images.saturating_add(len);
                    } else {
                        used_text = used_text.saturating_add(len);
                    }
                    planned.push(Planned {
                        path,
                        label,
                        is_image,
                        len,
                    });
                }
            }
            None if looks_like_file_token(&token) && seen_unresolved.insert(token.clone()) => {
                unresolved.push(format!("@{token}"));
            }
            None => {}
        }
    }
    (planned, unresolved)
}

fn escape_file_attr(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    for ch in label.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\n' | '\r' => out.push(' '),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_file_body(contents: &str) -> String {
    contents.replace("</file>", "<\\/file>")
}

enum Attachment {
    Text { label: String, contents: String },
    Image { mime: &'static str, bytes: Vec<u8> },
}

pub fn unresolved_mentions(text: &str, root: &Path) -> Vec<String> {
    plan_mentions(text, root).1
}

fn looks_like_file_token(token: &str) -> bool {
    token.contains('/') || token.contains('\\') || token.contains('.')
}

pub fn mention_replace_range(text: &str, cursor: usize) -> Option<(usize, usize)> {
    let mention = current_mention(text, cursor)?;
    let chars: Vec<char> = text.chars().collect();
    let cursor = cursor.min(chars.len());
    let start = cursor.saturating_sub(mention.chars().count());
    let mut end = cursor;
    while end < chars.len() && !chars[end].is_whitespace() {
        end += 1;
    }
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
    Some((start, end))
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

/// Resolves a `@token` inside `root`, verifying image size or UTF-8 text validity (no NUL bytes)
/// within the remaining text/image budgets so UI attachment labels match what `read_attachment` sends.
fn resolve_attachment_meta(
    root: &Path,
    token: &str,
    remaining_text: u64,
    remaining_image: u64,
) -> Option<(PathBuf, (String, bool), u64)> {
    let token = token.replace('\\', "/");
    if token.is_empty()
        || Path::new(&token).is_absolute()
        || token.split('/').any(|part| part == "..")
    {
        return None;
    }
    let mut candidates = Vec::new();
    if !token.contains('/') {
        if let Some(found) = find_unique(root, &token) {
            candidates.push(found);
        }
    }
    candidates.push(root.join(&token));
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    for candidate in candidates {
        let Ok(path) = candidate.canonicalize() else {
            continue;
        };
        if !path.is_file() || !path.starts_with(&root) {
            continue;
        }
        let Ok(rel) = path.strip_prefix(&root) else {
            continue;
        };
        if rel_hits_skip_dir(rel) || ignored_by_gitignore(&root, &path) {
            continue;
        }
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let len = meta.len();
        let label = rel.to_string_lossy().replace('\\', "/");
        if image_mime(&path).is_some() {
            if len > MAX_IMAGE_BYTES || len > remaining_image {
                continue;
            }
            return Some((path, (label, true), len));
        }
        if len > MAX_BYTES || len > remaining_text || !is_valid_text_file(&path) {
            continue;
        }
        return Some((path, (label, false), len));
    }
    None
}

fn rel_hits_skip_dir(rel: &Path) -> bool {
    rel.components().any(|component| match component {
        Component::ParentDir => true,
        Component::Normal(name) => {
            let name = name.to_string_lossy();
            SKIP_DIRS
                .iter()
                .any(|skip| skip.eq_ignore_ascii_case(&name))
        }
        _ => false,
    })
}

fn ignored_by_gitignore(root: &Path, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(root) else {
        return false;
    };
    let mut files = Vec::new();
    let mut cursor = path.parent();
    while let Some(dir) = cursor {
        if !dir.starts_with(root) {
            break;
        }
        let candidate = dir.join(".gitignore");
        if candidate.is_file() {
            files.push(candidate);
        }
        if dir == root {
            break;
        }
        cursor = dir.parent();
    }
    if files.is_empty() {
        return false;
    }
    files.reverse();
    let mut builder = GitignoreBuilder::new(root);
    for file in &files {
        let _ = builder.add(file);
    }
    let Ok(gitignore) = builder.build() else {
        return false;
    };
    if gitignore.matched(rel, false).is_ignore() {
        return true;
    }
    let mut acc = PathBuf::new();
    if let Some(parent) = rel.parent() {
        for component in parent.components() {
            acc.push(component);
            if gitignore.matched(&acc, true).is_ignore() {
                return true;
            }
        }
    }
    false
}

fn is_valid_text_file(path: &Path) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    !bytes.contains(&0) && std::str::from_utf8(&bytes).is_ok()
}

fn load_planned(item: &Planned) -> Result<Attachment, ()> {
    if item.is_image {
        let mime = image_mime(&item.path).ok_or(())?;
        let bytes = fs::read(&item.path).map_err(|_| ())?;
        if bytes.len() as u64 > item.len {
            return Err(());
        }
        return Ok(Attachment::Image { mime, bytes });
    }
    let bytes = fs::read(&item.path).map_err(|_| ())?;
    if bytes.contains(&0) || bytes.len() as u64 > item.len {
        return Err(());
    }
    let contents = String::from_utf8(bytes).map_err(|_| ())?;
    Ok(Attachment::Text {
        label: item.label.clone(),
        contents,
    })
}

fn image_mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ => None,
    }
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

fn join_git_rel(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut path = root.to_path_buf();
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || Path::new(part).is_absolute() {
            return None;
        }
        path.push(part);
        if !path.starts_with(root) {
            return None;
        }
    }
    Some(path)
}

fn git_ls_files(root: &Path) -> Option<Vec<PathBuf>> {
    if !root.ancestors().any(|dir| dir.join(".git").exists()) {
        return None;
    }
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut out = Vec::new();
    for entry in output.stdout.split(|b| *b == 0) {
        if entry.is_empty() {
            continue;
        }
        let Ok(rel) = std::str::from_utf8(entry) else {
            continue;
        };
        let Some(candidate) = join_git_rel(root, rel) else {
            continue;
        };
        if !candidate.starts_with(root) {
            continue;
        }
        if candidate.is_file() {
            out.push(candidate);
            if out.len() >= MAX_FILES {
                break;
            }
        }
    }
    out.sort();
    Some(out)
}

fn list_files(root: &Path) -> Vec<PathBuf> {
    // A fresh cache returns immediately. A stale cache for the same root is
    // returned too, and refreshed off the UI thread. A miss (first lookup, or
    // another workspace) is filled here so `@` completion sees the files.
    let stale = {
        let index = INDEX
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((cached_root, at, files)) = index.as_ref() {
            if cached_root == root && at.elapsed() < INDEX_TTL {
                return files.clone();
            }
            if cached_root == root {
                Some(files.clone())
            } else {
                None
            }
        } else {
            None
        }
    };
    if let Some(stale) = stale {
        if !REFRESHING.swap(true, Ordering::AcqRel) {
            let root = root.to_path_buf();
            std::thread::spawn(move || {
                let _clear = RefreshFlag;
                let out = git_ls_files(&root).unwrap_or_else(|| walk_fallback(&root));
                let mut index = INDEX
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let same_root = index
                    .as_ref()
                    .is_some_and(|(cached_root, _, _)| cached_root == &root);
                if same_root {
                    *index = Some((root, Instant::now(), out));
                }
            });
        }
        return stale;
    }
    let out = git_ls_files(root).unwrap_or_else(|| walk_fallback(root));
    let mut index = INDEX
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *index = Some((root.to_path_buf(), Instant::now(), out.clone()));
    out
}

struct RefreshFlag;

impl Drop for RefreshFlag {
    fn drop(&mut self) {
        REFRESHING.store(false, Ordering::Release);
    }
}

fn walk_fallback(root: &Path) -> Vec<PathBuf> {
    let mut builder = ignore::WalkBuilder::new(root);
    builder
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .require_git(false)
        .max_depth(Some(9))
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            let is_dir = entry.file_type().is_some_and(|ft| ft.is_dir());
            if !is_dir {
                return true;
            }
            let name = entry.file_name().to_string_lossy();
            !SKIP_DIRS
                .iter()
                .any(|skip| skip.eq_ignore_ascii_case(&name))
        });
    let mut walked = Vec::new();
    for entry in builder.build().flatten() {
        if walked.len() >= MAX_FILES {
            break;
        }
        if entry.file_type().is_some_and(|ft| ft.is_file()) {
            walked.push(entry.into_path());
        }
    }
    walked.sort();
    walked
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

    #[test]
    fn user_content_sends_png_as_an_image_part() {
        let folder = std::env::temp_dir().join(format!("tender-img-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let png: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        fs::write(folder.join("photo.png"), png).unwrap();
        let content = user_content("look at @photo.png", &folder);
        let parts = content.as_array().expect("multimodal content");
        assert_eq!(parts[0]["text"], "look at @photo.png");
        let url = parts[1]["image_url"]["url"].as_str().unwrap();
        assert!(url.starts_with("data:image/png;base64,"));
        assert!(url.contains(&base64(png)));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn expand_user_rejects_paths_outside_the_workspace() {
        let folder = std::env::temp_dir().join(format!("tender-jail-{}", std::process::id()));
        let secret = std::env::temp_dir().join(format!("tender-secret-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let _ = fs::remove_file(&secret);
        fs::create_dir_all(&folder).unwrap();
        fs::write(&secret, "SECRET").unwrap();
        fs::write(folder.join("ok.txt"), "inside").unwrap();

        let absolute = expand_user(&format!("read @{}", secret.display()), &folder);
        assert!(!absolute.contains("SECRET"));

        let escaped = expand_user(
            &format!("read @../{}", secret.file_name().unwrap().to_string_lossy()),
            &folder,
        );
        assert!(!escaped.contains("SECRET"));

        let ok = expand_user("read @ok.txt", &folder);
        assert!(ok.contains("inside"));

        let _ = fs::remove_dir_all(&folder);
        let _ = fs::remove_file(&secret);
    }

    #[test]
    fn resolve_workspace_dir_reset_returns_the_launch_folder() {
        let launch = std::env::temp_dir();
        let path = resolve_workspace_dir(&launch, "reset").unwrap();
        assert_eq!(path, launch);
    }

    #[test]
    fn mention_replace_range_covers_the_rest_of_the_token() {
        assert_eq!(mention_replace_range("see @file.txt", 7), Some((4, 13)));
        assert_eq!(mention_replace_range("@app.rs now", 4), Some((0, 7)));
    }

    #[test]
    fn unresolved_mentions_ignore_bare_handles() {
        assert!(unresolved_mentions("ping @bob", Path::new(".")).is_empty());
        let folder = std::env::temp_dir().join(format!("tender-missing-{}", std::process::id()));
        let _ = fs::create_dir_all(&folder);
        let missing = unresolved_mentions("read @nope.txt", &folder);
        assert_eq!(missing, vec!["@nope.txt".to_string()]);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn expand_user_deduplicates_repeated_mentions() {
        let folder = std::env::temp_dir().join(format!("tender-dedup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("dup.txt"), "payload").unwrap();

        let expanded = expand_user("compare @dup.txt and @dup.txt", &folder);
        assert_eq!(expanded.matches("<file path=\"dup.txt\">").count(), 1);

        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn join_git_rel_normalizes_separators() {
        let root = Path::new("repo");
        let joined = join_git_rel(root, "./src/ui/markdown.rs").unwrap();
        assert_eq!(joined, root.join("src").join("ui").join("markdown.rs"));
        assert_eq!(
            joined
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/"),
            "src/ui/markdown.rs"
        );
    }

    #[test]
    fn attached_labels_rejects_binary_nul_after_first_kib() {
        let folder = std::env::temp_dir().join(format!("tender-nul-late-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let mut bytes = vec![b'a'; 1500];
        bytes.push(0);
        bytes.extend_from_slice(b"tail");
        fs::write(folder.join("late.dat"), bytes).unwrap();

        assert!(attached_labels("read @late.dat", &folder).is_empty());
        assert_eq!(
            unresolved_mentions("read @late.dat", &folder),
            vec!["@late.dat".to_string()]
        );

        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn fallback_walk_respects_gitignore_without_git_dir() {
        let folder = std::env::temp_dir().join(format!("tender-ignore-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("ignored_dir")).unwrap();
        fs::create_dir_all(folder.join("src")).unwrap();
        fs::write(folder.join(".gitignore"), "ignored.log\nignored_dir/\n").unwrap();
        fs::write(folder.join("ignored.log"), "secret").unwrap();
        fs::write(folder.join("ignored_dir/nested.rs"), "ignored").unwrap();
        fs::write(folder.join("src/main.rs"), "fn main() {}").unwrap();

        let listed = walk_fallback(&folder);
        let rels: Vec<String> = listed
            .iter()
            .filter_map(|p| p.strip_prefix(&folder).ok())
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect();
        assert!(rels.contains(&"src/main.rs".to_string()));
        assert!(!rels.iter().any(|r| r.contains("ignored")));

        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn join_git_rel_rejects_parent_segments() {
        let root = Path::new("repo");
        assert!(join_git_rel(root, "../secret").is_none());
        assert!(join_git_rel(root, "src/../../etc/passwd").is_none());
        assert!(join_git_rel(root, "src/./main.rs").is_some());
    }

    #[test]
    fn resolve_attachment_meta_rejects_gitignore_and_skip_dirs() {
        let folder = std::env::temp_dir().join(format!("tender-gi-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join(".git")).unwrap();
        fs::write(folder.join(".gitignore"), ".env\n").unwrap();
        fs::write(folder.join(".env"), "SECRET").unwrap();
        fs::write(folder.join("ok.rs"), "fn main() {}").unwrap();
        fs::write(folder.join(".git").join("config"), "gitdir").unwrap();

        assert!(resolve_attachment_meta(
            &folder,
            ".env",
            MAX_ATTACHMENT_BYTES,
            MAX_IMAGE_TOTAL_BYTES
        )
        .is_none());
        assert!(resolve_attachment_meta(
            &folder,
            ".git/config",
            MAX_ATTACHMENT_BYTES,
            MAX_IMAGE_TOTAL_BYTES
        )
        .is_none());
        assert!(resolve_attachment_meta(
            &folder,
            "ok.rs",
            MAX_ATTACHMENT_BYTES,
            MAX_IMAGE_TOTAL_BYTES
        )
        .is_some());
        assert!(expand_user("read @ok.rs", &folder).contains("fn main()"));
        assert!(!expand_user("read @.env", &folder).contains("SECRET"));
        assert!(!expand_user("read @.git/config", &folder).contains("gitdir"));

        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn image_budget_allows_up_to_four_mebibytes_separately_from_text() {
        let folder = std::env::temp_dir().join(format!("tender-budget-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let chunk = vec![0u8; (MAX_IMAGE_TOTAL_BYTES / 2) as usize + 1];
        fs::write(folder.join("a.png"), &chunk).unwrap();
        fs::write(folder.join("b.png"), &chunk).unwrap();
        let text = "see @a.png and @b.png";
        let missing = unresolved_mentions(text, &folder);
        assert!(missing.iter().any(|item| item.contains("b.png")));
        assert!(!missing.iter().any(|item| item.contains("a.png")));
        let content = user_content(text, &folder);
        let parts = content.as_array().expect("one image part");
        assert_eq!(parts.len(), 2);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn file_tag_escapes_quotes_newlines_and_closing_tag() {
        assert_eq!(escape_file_attr("a\"b\nc"), "a\\\"b c");
        assert_eq!(escape_file_body("x</file>y"), "x<\\/file>y");

        let folder = std::env::temp_dir().join(format!("tender-escape-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("note.txt"), "before </file> after").unwrap();
        let expanded = expand_user("read @note.txt", &folder);
        assert!(expanded.contains("<\\/file>"));
        assert_eq!(expanded.matches("</file>").count(), 1);
        assert!(expanded.contains("<file path=\"note.txt\">"));
        let _ = fs::remove_dir_all(&folder);
    }
}
