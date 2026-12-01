use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::text::base64;

/// Suggestions are recomputed on every frame, so the workspace walk is reused briefly.
const INDEX_TTL: Duration = Duration::from_secs(2);
static INDEX: Mutex<Option<(PathBuf, Instant, Vec<PathBuf>)>> = Mutex::new(None);

const MAX_FILES: usize = 4_000;
const MAX_BYTES: u64 = 256 * 1024;
const MAX_IMAGE_BYTES: u64 = 4 * 1024 * 1024;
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
    let mentions = mentions(text);
    if mentions.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (_, _, token) in &mentions {
        if let Some((_, item)) = resolve_attachment_meta(root, token) {
            if !out.contains(&item) {
                out.push(item);
            }
        }
    }
    out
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
    let mut body = text.to_string();
    let mut attached = Vec::new();
    let mut images = Vec::new();
    let mut seen = HashSet::new();
    for (_, _, token) in &mentions {
        match read_attachment(root, token) {
            Ok(Attachment::Text {
                path,
                label,
                contents,
            }) => {
                if seen.insert(path) {
                    attached.push(format!("\n\n<file path=\"{label}\">\n{contents}\n</file>"));
                }
            }
            Ok(Attachment::Image {
                path, mime, bytes, ..
            }) => {
                if seen.insert(path) {
                    images.push((mime, bytes));
                }
            }
            Err(()) => {}
        }
    }
    if !attached.is_empty() {
        body.push_str("\n\nAttached files:");
        body.push_str(&attached.join(""));
    }
    (body, images)
}

enum Attachment {
    Text {
        path: PathBuf,
        label: String,
        contents: String,
    },
    Image {
        path: PathBuf,
        mime: &'static str,
        bytes: Vec<u8>,
    },
}

pub fn unresolved_mentions(text: &str, root: &Path) -> Vec<String> {
    let mut seen = HashSet::new();
    mentions(text)
        .into_iter()
        .filter_map(|(_, _, token)| {
            if looks_like_file_token(&token)
                && resolve_attachment_meta(root, &token).is_none()
                && seen.insert(token.clone())
            {
                Some(format!("@{token}"))
            } else {
                None
            }
        })
        .collect()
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
/// within `MAX_BYTES` so UI attachment labels match what `read_attachment` sends.
fn resolve_attachment_meta(root: &Path, token: &str) -> Option<(PathBuf, (String, bool))> {
    let token = token.replace('\\', "/");
    if token.is_empty() || Path::new(&token).is_absolute() {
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
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let label = path
            .strip_prefix(&root)
            .unwrap_or(path.as_path())
            .to_string_lossy()
            .replace('\\', "/")
            .to_string();
        if image_mime(&path).is_some() {
            if meta.len() > MAX_IMAGE_BYTES {
                continue;
            }
            return Some((path, (label, true)));
        }
        if meta.len() > MAX_BYTES || !is_valid_text_file(&path) {
            continue;
        }
        return Some((path, (label, false)));
    }
    None
}

fn is_valid_text_file(path: &Path) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    !bytes.contains(&0) && std::str::from_utf8(&bytes).is_ok()
}

fn read_attachment(root: &Path, token: &str) -> Result<Attachment, ()> {
    let (path, (label, is_image)) = resolve_attachment_meta(root, token).ok_or(())?;
    if is_image {
        let mime = image_mime(&path).ok_or(())?;
        let bytes = fs::read(&path).map_err(|_| ())?;
        return Ok(Attachment::Image { path, mime, bytes });
    }
    let bytes = fs::read(&path).map_err(|_| ())?;
    if bytes.contains(&0) {
        return Err(());
    }
    let contents = String::from_utf8(bytes).map_err(|_| ())?;
    Ok(Attachment::Text {
        path,
        label,
        contents,
    })
}

fn image_mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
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

fn join_git_rel(root: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .fold(root.to_path_buf(), |path, part| path.join(part))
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
        let candidate = join_git_rel(root, rel);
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
    let mut index = INDEX
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((cached_root, at, files)) = index.as_ref() {
        if cached_root == root && at.elapsed() < INDEX_TTL {
            return files.clone();
        }
    }
    let out = git_ls_files(root).unwrap_or_else(|| walk_fallback(root));
    *index = Some((root.to_path_buf(), Instant::now(), out.clone()));
    out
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
        let joined = join_git_rel(root, "./src/ui/markdown.rs");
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
}
