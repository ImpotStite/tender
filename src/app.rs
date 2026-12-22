use std::cell::RefCell;
use std::collections::HashSet;
use std::future::Future;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use ratatui::text::Line;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;

pub use crate::api::EFFORTS;
use crate::api::{self, Delta, DEFAULT_MODEL, SYSTEM};
use crate::history::{self, Conversation};
use crate::runtime;
use crate::text::{one_line, ThinkFilter};
use crate::theme::ThemeId;

mod agent;
mod commands;
mod handoff;
mod input;
mod palette;
mod stream;

const TOAST_TTL: Duration = Duration::from_secs(3);
const TOAST_MAX: usize = 4;

pub const COMMANDS: [(&str, &str); 29] = [
    ("/help", "show help and available commands"),
    ("/agent", "enable or toggle Agent mode (on|off|build|plan)"),
    ("/chat", "disable Agent mode and switch to direct Chat"),
    ("/build", "switch Agent mode to Build"),
    ("/plan", "switch Agent mode to read-only Plan"),
    (
        "/permissions",
        "choose Agent permission policy from the selection menu",
    ),
    ("/harness", "show harness status, logs, or restart"),
    ("/handoff", "summarize session into a fresh Agent session"),
    ("/sessions", "open the session manager (Left or Ctrl+O)"),
    (
        "/workspace",
        "show or set the folder used by @file mentions",
    ),
    ("/cost", "show API usage and estimated costs"),
    ("/undo", "undo the last turn and restore its prompt"),
    ("/regen", "regenerate the last response"),
    ("/copy", "copy the last response (or /copy code)"),
    ("/fork", "duplicate the current conversation"),
    ("/title", "rename the current conversation"),
    ("/palette", "open the action palette (Ctrl+P)"),
    ("/search", "search this conversation (Ctrl+F)"),
    ("/reasoning", "toggle reasoning display (Ctrl+T)"),
    ("/theme", "choose a theme from the selection menu"),
    ("/open", "resume a conversation by number"),
    ("/delete", "delete a saved conversation by number"),
    ("/export", "export a conversation as Markdown"),
    ("/new", "start a new conversation"),
    ("/system", "view or set the global system prompt"),
    ("/effort", "choose reasoning effort from the selection menu"),
    ("/max-tokens", "set the response token limit"),
    ("/model", "choose a model from the selection menu"),
    ("/setup", "set the API key and endpoint"),
];

#[derive(Clone, Debug)]
pub struct PaletteItem {
    pub label: String,
    pub description: String,
    pub action: PaletteAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceMenu {
    Model,
    Effort,
    Theme,
    Permissions,
}

#[derive(Clone, Debug)]
pub enum PaletteAction {
    OpenModelMenu,
    OpenEffortMenu,
    OpenThemeMenu,
    OpenPermissionsMenu,
    SetModel(String),
    SetTheme(ThemeId),
    SetPermissions(crate::harness::types::PermissionPolicy),
    OpenConversation(usize),
    OpenSessionPicker,
    OpenStats,
    ForkSession,
    NewConversation,
    ToggleReasoning,
    SetEffort(String),
    ExportMarkdown,
    CopyLastResponse,
    CopyLastCode,
    UndoLastTurn,
    RegenerateLast,
    OpenHelp,
    EnterAgentBuild,
    EnterAgentPlan,
    EnterChatMode,
    ShowHarnessStatus,
    HandoffSession,
    Quit,
}

pub fn is_safe_http_url(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    if rest.is_empty() || rest.starts_with(['/', '?', '#']) {
        return false;
    }
    !url.chars().any(|ch| {
        ch.is_control()
            || ch.is_whitespace()
            || matches!(ch, '"' | '<' | '>' | '\\' | '^' | '|' | '`')
    })
}

pub fn open_url(url: &str) {
    if !is_safe_http_url(url) || cfg!(test) {
        return;
    }
    let url = url.to_string();
    std::thread::spawn(move || {
        #[cfg(windows)]
        open_windows_url(&url);
        #[cfg(not(windows))]
        {
            let _ = open_url_command(&url).spawn();
        }
    });
}

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;
    use std::sync::OnceLock;

    pub type Bool = i32;
    pub type Uint = u32;
    pub const GMEM_MOVEABLE: Uint = 0x0002;
    pub const CF_UNICODETEXT: Uint = 13;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(lib_name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, proc_name: *const u8) -> *const c_void;
        pub fn GlobalAlloc(flags: Uint, bytes: usize) -> *mut c_void;
        pub fn GlobalLock(mem: *mut c_void) -> *mut c_void;
        pub fn GlobalUnlock(mem: *mut c_void) -> Bool;
        pub fn GlobalFree(mem: *mut c_void) -> *mut c_void;
        pub fn GlobalSize(mem: *mut c_void) -> usize;
    }

    pub type ShellExecuteWFn = unsafe extern "system" fn(
        *mut c_void,
        *const u16,
        *const u16,
        *const u16,
        *const u16,
        i32,
    ) -> isize;

    #[derive(Clone, Copy)]
    pub struct User32Clipboard {
        pub open: unsafe extern "system" fn(*mut c_void) -> Bool,
        pub close: unsafe extern "system" fn() -> Bool,
        pub empty: unsafe extern "system" fn() -> Bool,
        pub set_data: unsafe extern "system" fn(Uint, *mut c_void) -> *mut c_void,
        pub get_data: unsafe extern "system" fn(Uint) -> *mut c_void,
    }

    fn load_dll(name: &str) -> *mut c_void {
        let mut wide: Vec<u16> = name.encode_utf16().collect();
        wide.push(0);
        unsafe { LoadLibraryW(wide.as_ptr()) }
    }

    unsafe fn proc_addr(module: *mut c_void, name: &[u8]) -> Option<*const c_void> {
        let ptr = GetProcAddress(module, name.as_ptr());
        if ptr.is_null() {
            None
        } else {
            Some(ptr)
        }
    }

    pub fn shell_execute_w() -> Option<ShellExecuteWFn> {
        static FN: OnceLock<Option<ShellExecuteWFn>> = OnceLock::new();
        *FN.get_or_init(|| {
            let module = load_dll("shell32.dll");
            if module.is_null() {
                return None;
            }
            unsafe {
                proc_addr(module, b"ShellExecuteW\0")
                    .map(|p| std::mem::transmute::<*const c_void, ShellExecuteWFn>(p))
            }
        })
    }

    pub fn user32_clipboard() -> Option<User32Clipboard> {
        static FN: OnceLock<Option<User32Clipboard>> = OnceLock::new();
        *FN.get_or_init(|| {
            let module = load_dll("user32.dll");
            if module.is_null() {
                return None;
            }
            unsafe {
                Some(User32Clipboard {
                    open: std::mem::transmute::<*const c_void, unsafe extern "system" fn(*mut c_void) -> Bool>(
                        proc_addr(module, b"OpenClipboard\0")?,
                    ),
                    close: std::mem::transmute::<*const c_void, unsafe extern "system" fn() -> Bool>(
                        proc_addr(module, b"CloseClipboard\0")?,
                    ),
                    empty: std::mem::transmute::<*const c_void, unsafe extern "system" fn() -> Bool>(
                        proc_addr(module, b"EmptyClipboard\0")?,
                    ),
                    set_data: std::mem::transmute::<
                        *const c_void,
                        unsafe extern "system" fn(Uint, *mut c_void) -> *mut c_void,
                    >(proc_addr(module, b"SetClipboardData\0")?),
                    get_data: std::mem::transmute::<
                        *const c_void,
                        unsafe extern "system" fn(Uint) -> *mut c_void,
                    >(proc_addr(module, b"GetClipboardData\0")?),
                })
            }
        })
    }
}

#[cfg(windows)]
fn open_windows_url(url: &str) {
    let Some(shell_execute) = win32::shell_execute_w() else {
        return;
    };
    let op: Vec<u16> = "open\0".encode_utf16().collect();
    let mut target: Vec<u16> = url.encode_utf16().collect();
    target.push(0);
    unsafe {
        shell_execute(
            std::ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        );
    }
}

#[cfg(not(windows))]
fn open_url_command(url: &str) -> std::process::Command {
    use std::process::{Command, Stdio};
    let mut command = Command::new(if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    });
    command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

pub fn copy_to_clipboard(text: &str) -> bool {
    if cfg!(test) {
        return true;
    }
    #[cfg(windows)]
    {
        copy_windows_clipboard(text)
    }
    #[cfg(not(windows))]
    {
        for (cmd, args) in [
            ("pbcopy", &[][..]),
            ("wl-copy", &[][..]),
            ("xclip", &["-selection", "clipboard"][..]),
            ("xsel", &["--clipboard", "--input"][..]),
        ] {
            if write_command_clipboard(cmd, args, text) {
                return true;
            }
        }
        use std::io::Write;
        let encoded = crate::text::base64(text.as_bytes());
        let _ = write!(std::io::stdout(), "\x1b]52;c;{}\x1b\\", encoded);
        let _ = std::io::stdout().flush();
        true
    }
}

#[cfg(not(windows))]
fn write_command_clipboard(cmd: &str, args: &[&str], text: &str) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let Ok(mut child) = Command::new(cmd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let write_ok = match child.stdin.take() {
        Some(mut stdin) => stdin.write_all(text.as_bytes()).is_ok(),
        None => false,
    };
    child.wait().is_ok_and(|status| status.success()) && write_ok
}

#[cfg(windows)]
fn copy_windows_clipboard(text: &str) -> bool {
    let Some(u32_clip) = win32::user32_clipboard() else {
        return false;
    };
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let bytes = wide.len() * 2;
    unsafe {
        let mut opened = false;
        for _ in 0..8 {
            if (u32_clip.open)(std::ptr::null_mut()) != 0 {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        if !opened {
            return false;
        }
        (u32_clip.empty)();
        let mem = win32::GlobalAlloc(win32::GMEM_MOVEABLE, bytes);
        if mem.is_null() {
            (u32_clip.close)();
            return false;
        }
        let ptr = win32::GlobalLock(mem);
        if ptr.is_null() {
            win32::GlobalFree(mem);
            (u32_clip.close)();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
        win32::GlobalUnlock(mem);
        let ok = !(u32_clip.set_data)(win32::CF_UNICODETEXT, mem).is_null();
        (u32_clip.close)();
        if !ok {
            win32::GlobalFree(mem);
        }
        ok
    }
}

pub fn paste_from_clipboard() -> Option<String> {
    if cfg!(test) {
        return None;
    }
    #[cfg(windows)]
    {
        if let Some(text) = read_windows_clipboard() {
            return Some(text);
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(text) = read_command_clipboard("pbpaste", &[]) {
            return Some(text);
        }
        if let Some(text) = read_command_clipboard("wl-paste", &["-n"]) {
            return Some(text);
        }
        if let Some(text) = read_command_clipboard("xclip", &["-selection", "clipboard", "-o"]) {
            return Some(text);
        }
    }
    None
}

#[cfg(windows)]
fn read_windows_clipboard() -> Option<String> {
    let u32_clip = win32::user32_clipboard()?;
    unsafe {
        if (u32_clip.open)(std::ptr::null_mut()) == 0 {
            return None;
        }
        let handle = (u32_clip.get_data)(win32::CF_UNICODETEXT);
        if handle.is_null() {
            (u32_clip.close)();
            return None;
        }
        let ptr = win32::GlobalLock(handle) as *const u16;
        if ptr.is_null() {
            (u32_clip.close)();
            return None;
        }
        let units = std::slice::from_raw_parts(ptr, win32::GlobalSize(handle) / 2);
        let len = units
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..len]);
        win32::GlobalUnlock(handle);
        (u32_clip.close)();
        Some(text.replace('\r', ""))
    }
}

#[cfg(not(windows))]
fn read_command_clipboard(cmd: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(cmd).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).replace('\r', "");
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

pub fn extract_last_code_block(body: &str) -> Option<String> {
    let mut in_block = false;
    let mut current_block = Vec::new();
    let mut last_block = None;
    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            if in_block {
                in_block = false;
                if !current_block.is_empty() {
                    last_block = Some(current_block.join("\n"));
                }
                current_block.clear();
            } else {
                in_block = true;
                current_block.clear();
            }
        } else if in_block {
            current_block.push(line);
        }
    }
    if in_block && !current_block.is_empty() {
        last_block = Some(current_block.join("\n"));
    }
    last_block
}

pub fn model_context_limit(model: &str) -> u32 {
    api::context_window_for(model)
}

pub fn format_tokens(n: u32) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f32 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f32 / 1_000.0)
    } else {
        n.to_string()
    }
}

pub fn estimate_cost(model: &str, tokens_in: u32, tokens_out: u32, tokens_cached: u32) -> f64 {
    api::rates_for(model).cost(tokens_in, tokens_out, tokens_cached)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    User,
    Assistant,
    Queued,
    Note,
    Error,
}

pub struct Message {
    pub kind: Kind,
    pub body: String,
    pub reasoning: String,
    pub pending: bool,
    pub partial: bool,
    pub tokens_in: Option<u32>,
    pub tokens_out: Option<u32>,
    pub tokens_cached: Option<u32>,
    pub api_content: Option<serde_json::Value>,
    pub tools: Vec<crate::harness::types::ToolCallItem>,
    pub subagents: Vec<crate::harness::types::SubagentItem>,
    pub diffs: Vec<crate::harness::types::FileDiff>,
}

impl Message {
    pub(crate) fn new(kind: Kind, body: impl Into<String>) -> Self {
        Self {
            kind,
            body: body.into(),
            reasoning: String::new(),
            pending: false,
            partial: false,
            tokens_in: None,
            tokens_out: None,
            tokens_cached: None,
            api_content: None,
            tools: Vec::new(),
            subagents: Vec::new(),
            diffs: Vec::new(),
        }
    }

    fn user(body: impl Into<String>) -> Self {
        Self::new(Kind::User, body)
    }

    fn queued(body: impl Into<String>) -> Self {
        Self::new(Kind::Queued, body)
    }

    fn assistant() -> Self {
        Self {
            pending: true,
            ..Self::new(Kind::Assistant, String::new())
        }
    }

    fn note(body: impl Into<String>) -> Self {
        Self::new(Kind::Note, body)
    }

    fn error(body: impl Into<String>) -> Self {
        Self::new(Kind::Error, body)
    }
}

pub struct App {
    rt: tokio::runtime::Runtime,
    client: reqwest::Client,
    tx: UnboundedSender<Delta>,
    rx: UnboundedReceiver<Delta>,
    /// Each generation gets its own channel, so deltas from an aborted stream never reach the next one.
    chat_rx: Option<UnboundedReceiver<Delta>>,
    chat_job: Option<JoinHandle<()>>,
    session_cache: RefCell<Option<Vec<history::Listed>>>,
    #[allow(clippy::type_complexity)]
    attach_cache: RefCell<Option<(String, PathBuf, Instant, Vec<(String, bool)>)>>,
    models_job: Option<JoinHandle<()>>,
    pub should_quit: bool,
    pub messages: Vec<Message>,
    pub input: String,
    pub cursor: usize,
    pub scroll: usize,
    pub stick: bool,
    pub view_rows: usize,
    pub input_width: usize,
    pub help: bool,
    pub show_reasoning: bool,
    pub streaming: bool,
    pub booting: bool,
    pub effort: String,
    pub max_tokens: u32,
    pub model: String,
    pub(crate) model_overrides:
        std::collections::BTreeMap<String, crate::harness::types::ModelOverride>,
    pub default_system_prompt: String,
    pub models: Vec<String>,
    pub session_in: u32,
    pub session_out: u32,
    pub session_cached: u32,
    pub session_cost: f64,
    pub sug_i: usize,
    pub help_scroll: usize,
    pub theme_id: ThemeId,
    pub palette_open: bool,
    pub palette_input: String,
    pub palette_selected: usize,
    pub choice_menu: Option<ChoiceMenu>,
    pub choice_selected: usize,
    pub choice_filter: String,
    pub search_open: bool,
    pub search_query: String,
    pub search_matches: usize,
    pub search_hit: Option<usize>,
    pub session_picker_open: bool,
    pub session_picker_selected: usize,
    pub session_picker_preview: Option<Conversation>,
    pub session_rename: Option<String>,
    pub session_delete_confirm: Option<String>,
    pub stats_open: bool,
    pub interrupt_pending: bool,
    pub message_queue: std::collections::VecDeque<String>,
    pub stream_start: Option<std::time::Instant>,
    pub stream_first_token: Option<std::time::Instant>,
    pub stream_tokens_seen: usize,
    pub stream_tok_per_sec: Option<f32>,
    pub stream_rate_estimated: bool,
    pub stream_ttft_ms: Option<u128>,
    pub reasoning_start: Option<std::time::Instant>,
    pub reasoning_elapsed_secs: Option<f32>,
    pub(super) stream_truncated: bool,
    pub(crate) cache_width: usize,
    pub(crate) cache_theme: ThemeId,
    pub(crate) cache_reasoning: bool,
    pub(crate) cache_stable: usize,
    pub(crate) cache_lines: Vec<Line<'static>>,
    draft_changed_at: Option<std::time::Instant>,
    draft_dirty: bool,
    history: Vec<String>,
    history_pos: Option<usize>,
    stash: String,
    think: ThinkFilter,
    announce_models: bool,
    pub conv: Conversation,
    pending_user: Option<String>,
    pub setup_open: bool,
    pub setup_can_cancel: bool,
    pub setup_env_override: bool,
    pub setup_field: usize,
    pub setup_key: String,
    pub setup_endpoint: String,
    pub setup_key_cursor: usize,
    pub setup_endpoint_cursor: usize,
    pub setup_error: String,
    pub select_anchor: Option<(u16, u16)>,
    pub select_end: Option<(u16, u16)>,
    pub(crate) selecting: bool,
    pub(crate) selection_dragged: bool,
    pub(crate) selection_copy: bool,
    pub(crate) pending_clipboard: Option<String>,
    pub input_rect: Rect,
    pub input_view_scroll: usize,
    pub(crate) input_view_rows: usize,
    pub(crate) input_scroll_bar: Rect,
    dragging_input_scroll: bool,
    pub screen_text: Vec<String>,
    click_count: u8,
    last_click_at: Option<Instant>,
    last_click_pos: (u16, u16),
    input_undo: Vec<(String, usize)>,
    pub(super) quit_armed_at: Option<Instant>,
    copied_code_at: Option<Instant>,
    copied_code: Option<String>,
    pub(crate) code_hits: Vec<CodeHit>,
    pub(crate) cache_code_blocks: Vec<(usize, String)>,
    pub(crate) cache_links: Vec<(usize, u16, u16, String)>,
    pub(crate) list_hits: Vec<ClickHit>,
    pub(crate) chrome_hits: Vec<ClickHit>,
    pub(crate) queue_hits: Vec<ClickHit>,
    pub(crate) cache_queue: Vec<(usize, usize, usize)>,
    pub(crate) edit_hits: Vec<ClickHit>,
    pub(crate) cache_edits: Vec<(usize, u16, u16, usize)>,
    pub(crate) url_hits: Vec<UrlHit>,
    pub notify_ready: bool,
    pub toasts: Vec<(String, Instant)>,
    pub workspace: PathBuf,
    pub workspace_launch: PathBuf,
    pub(crate) expanded_code: HashSet<(usize, usize)>,
    pub(crate) cache_folds: Vec<(usize, FoldKey)>,
    pub(crate) fold_keys: Vec<FoldKey>,
    pub(crate) fold_hits: Vec<ClickHit>,
    pub(super) input_anchor: Option<usize>,
    pub(super) input_sel_end: Option<usize>,
    pub(super) selecting_input: bool,
    pub(crate) scroll_bar: Rect,
    pub(crate) scroll_total: usize,
    dragging_scroll: bool,
    pub(crate) jump_bottom: Rect,
    /// Outer rectangle of the topmost dismissible panel drawn last frame (empty when none).
    pub(crate) modal_rect: Rect,
    pub agent: crate::harness::types::AgentState,
    pub(crate) agent_rt: Option<agent::AgentRuntime>,
    pub(crate) agent_startup_job: Option<JoinHandle<Result<agent::AgentStartBundle, String>>>,
    pub(crate) agent_auto_fallback: bool,
    pub(crate) agent_synced_msg_count: usize,
    pub(crate) agent_op_gen: u64,
    pub(crate) agent_hold_events: bool,
    pub(crate) last_agent_synced_before_send: Option<usize>,
    pub(crate) pending_questions:
        std::collections::VecDeque<crate::harness::types::QuestionRequest>,
    pub(crate) session_cost_tracked: bool,
    pub(crate) expanded_tools: HashSet<(usize, usize)>,
    pub(crate) expanded_diffs: HashSet<(usize, usize)>,
    pub(crate) expanded_reasoning: HashSet<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct CodeHit {
    pub row: u16,
    pub col_start: u16,
    pub col_end: u16,
    pub content: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(dead_code)]
pub(crate) enum FoldKey {
    Code(usize, usize),
    Reasoning(usize),
    Tool(usize, usize),
    Diff(usize, usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClickKind {
    Palette,
    Session,
    Choice,
    Suggestion,
    HeaderModel,
    HeaderEffort,
    HeaderTheme,
    HeaderWorkspace,
    Stop,
    Queue,
    FooterPalette,
    FooterStats,
    FooterSessions,
    FooterSearch,
    FooterHelp,
    Toast,
    Fold,
    EditMessage,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ClickHit {
    pub row: u16,
    pub x: u16,
    pub width: u16,
    pub kind: ClickKind,
    pub index: usize,
}

impl ClickHit {
    pub(crate) fn contains(self, pos: (u16, u16)) -> bool {
        pos.1 == self.row && pos.0 >= self.x && pos.0 < self.x.saturating_add(self.width)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct UrlHit {
    pub row: u16,
    pub col_start: u16,
    pub col_end: u16,
    pub url: String,
}

impl App {
    pub fn new() -> Result<Self, String> {
        Self::new_inner(!cfg!(test))
    }

    fn new_inner(auto_start_agent: bool) -> Result<Self, String> {
        let rt = runtime::build()?;
        let client = api::client()?;
        let (tx, rx) = unbounded_channel();
        let settings = history::load_settings();
        let history::Prefs {
            model,
            effort,
            max_tokens,
            show_reasoning,
            theme: theme_id,
            system_prompt: default_system_prompt,
        } = history::Prefs::from_settings(&settings);
        let model = model.unwrap_or_else(|| DEFAULT_MODEL.to_string());
        let draft = settings
            .get("draft")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string();
        let mut conv = Conversation::new_with_system_prompt(&model, &default_system_prompt);
        conv.effort = effort.clone();
        let workspace_launch = crate::files::workspace_root();
        let workspace = workspace_launch.clone();
        conv.workspace = workspace.to_string_lossy().into_owned();
        let mut app = Self {
            rt,
            client,
            tx,
            rx,
            chat_rx: None,
            chat_job: None,
            session_cache: RefCell::new(None),
            attach_cache: RefCell::new(None),
            models_job: None,
            should_quit: false,
            messages: Vec::new(),
            input: draft.clone(),
            cursor: draft.chars().count(),
            scroll: 0,
            stick: true,
            view_rows: 1,
            input_width: 40,
            help: false,
            show_reasoning,
            streaming: false,
            booting: true,
            effort,
            max_tokens,
            model,
            model_overrides: api::parse_model_overrides(&settings),
            default_system_prompt,
            models: Vec::new(),
            session_in: 0,
            session_out: 0,
            session_cached: 0,
            session_cost: 0.0,
            sug_i: 0,
            help_scroll: 0,
            theme_id,
            palette_open: false,
            palette_input: String::new(),
            palette_selected: 0,
            choice_menu: None,
            choice_selected: 0,
            choice_filter: String::new(),
            search_open: false,
            search_query: String::new(),
            search_matches: 0,
            search_hit: None,
            session_picker_open: false,
            session_picker_selected: 0,
            session_picker_preview: None,
            session_rename: None,
            session_delete_confirm: None,
            stats_open: false,
            interrupt_pending: false,
            message_queue: std::collections::VecDeque::new(),
            stream_start: None,
            stream_first_token: None,
            stream_tokens_seen: 0,
            stream_tok_per_sec: None,
            stream_rate_estimated: false,
            stream_ttft_ms: None,
            reasoning_start: None,
            reasoning_elapsed_secs: None,
            stream_truncated: false,
            cache_width: 0,
            cache_theme: theme_id,
            cache_reasoning: false,
            cache_stable: usize::MAX,
            cache_lines: Vec::new(),
            draft_changed_at: None,
            draft_dirty: false,
            history: Vec::new(),
            history_pos: None,
            stash: String::new(),
            think: ThinkFilter::new(),
            announce_models: false,
            conv,
            pending_user: None,
            setup_open: false,
            setup_can_cancel: false,
            setup_env_override: false,
            setup_field: 0,
            setup_key: String::new(),
            setup_endpoint: String::new(),
            setup_key_cursor: 0,
            setup_endpoint_cursor: 0,
            setup_error: String::new(),
            select_anchor: None,
            select_end: None,
            selecting: false,
            selection_dragged: false,
            selection_copy: false,
            pending_clipboard: None,
            input_rect: Rect::default(),
            input_view_scroll: 0,
            input_view_rows: 1,
            input_scroll_bar: Rect::default(),
            dragging_input_scroll: false,
            screen_text: Vec::new(),
            click_count: 0,
            last_click_at: None,
            last_click_pos: (0, 0),
            input_undo: Vec::new(),
            quit_armed_at: None,
            copied_code_at: None,
            copied_code: None,
            code_hits: Vec::new(),
            cache_code_blocks: Vec::new(),
            cache_links: Vec::new(),
            list_hits: Vec::new(),
            chrome_hits: Vec::new(),
            queue_hits: Vec::new(),
            cache_queue: Vec::new(),
            edit_hits: Vec::new(),
            cache_edits: Vec::new(),
            url_hits: Vec::new(),
            notify_ready: false,
            toasts: Vec::new(),
            workspace,
            workspace_launch,
            expanded_code: HashSet::new(),
            cache_folds: Vec::new(),
            fold_keys: Vec::new(),
            fold_hits: Vec::new(),
            input_anchor: None,
            input_sel_end: None,
            selecting_input: false,
            scroll_bar: Rect::default(),
            scroll_total: 0,
            dragging_scroll: false,
            jump_bottom: Rect::default(),
            modal_rect: Rect::default(),
            agent: crate::harness::types::AgentState {
                mode: if auto_start_agent {
                    crate::harness::types::AgentMode::Build
                } else {
                    crate::harness::types::AgentMode::Chat
                },
                policy: agent::parse_permission_policy(&settings),
                ..crate::harness::types::AgentState::default()
            },
            agent_rt: None,
            agent_startup_job: None,
            agent_auto_fallback: false,
            agent_synced_msg_count: 0,
            agent_op_gen: 0,
            agent_hold_events: false,
            last_agent_synced_before_send: None,
            pending_questions: std::collections::VecDeque::new(),
            session_cost_tracked: false,
            expanded_tools: HashSet::new(),
            expanded_diffs: HashSet::new(),
            expanded_reasoning: HashSet::new(),
        };
        if api::api_key_from_settings(&settings).is_some() {
            app.spawn_models(false);
            if auto_start_agent {
                app.start_agent_background(true);
            }
        } else {
            app.open_setup();
            app.booting = false;
        }
        Ok(app)
    }

    pub fn take_pending_clipboard(&mut self) -> Option<String> {
        self.pending_clipboard.take()
    }

    pub fn open_setup(&mut self) {
        let settings = history::load_settings();
        self.model_overrides = api::parse_model_overrides(&settings);
        let env_key = std::env::var("FORTYTWO_API_KEY").unwrap_or_default();
        let env_key = env_key.trim();
        self.setup_env_override = !env_key.is_empty();
        self.setup_key = if self.setup_env_override {
            env_key.to_string()
        } else {
            settings
                .get("api_key")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string()
        };
        self.setup_endpoint = api::endpoint_from_settings(&settings);
        self.setup_key_cursor = self.setup_key.chars().count();
        self.setup_endpoint_cursor = self.setup_endpoint.chars().count();
        self.setup_field = if self.setup_key.is_empty() { 0 } else { 1 };
        self.setup_error.clear();
        self.setup_can_cancel = api::api_key_from_settings(&settings).is_some();
        self.setup_open = true;
        self.help = false;
        self.palette_open = false;
        self.choice_menu = None;
        self.search_open = false;
        self.session_picker_open = false;
        self.stats_open = false;
    }

    pub fn submit_setup(&mut self) {
        let (key, endpoint) = match api::validate_setup(&self.setup_key, &self.setup_endpoint) {
            Ok(value) => value,
            Err(error) => {
                self.setup_error = error.to_string();
                if self.setup_key.trim().is_empty() {
                    self.setup_field = 0;
                } else {
                    self.setup_field = 1;
                }
                return;
            }
        };
        self.setup_key = key.clone();
        self.setup_endpoint = endpoint.clone();
        self.setup_key_cursor = self.setup_key.chars().count();
        self.setup_endpoint_cursor = self.setup_endpoint.chars().count();
        let mut patch = self.settings_patch();
        patch["api_key"] = serde_json::json!(key);
        patch["endpoint"] = serde_json::json!(endpoint);
        patch["setup_complete"] = serde_json::json!(true);
        if let Err(error) = history::save_settings(&patch) {
            self.setup_error = format!("Could not save the configuration: {error}");
            return;
        }
        self.setup_open = false;
        self.setup_error.clear();
        self.draft_dirty = false;
        self.draft_changed_at = None;
        self.booting = true;
        self.spawn_models(false);
        let agent_reload_pending = self.agent.mode.is_agent()
            && (self.agent_startup_job.is_some()
                || self
                    .agent_rt
                    .as_ref()
                    .is_some_and(|rt| rt.process.is_some()));
        if agent_reload_pending {
            if self.streaming {
                self.toast("Credentials updated; run /harness restart after this turn.");
            } else {
                let sid = self.agent.session_id.clone();
                self.restart_agent_preserving_session(sid);
            }
        } else if self.agent.mode.is_agent() && self.agent_rt.is_none() {
            self.start_agent_background(true);
        }
        self.push(Message::note("API configuration saved."));
    }

    pub fn demo() -> Result<Self, String> {
        let mut app = Self::new_inner(false)?;
        if let Some(job) = app.models_job.take() {
            job.abort();
        }
        app.booting = false;
        app.streaming = false;
        app.setup_open = false;
        if app.models.is_empty() {
            app.models.push(app.model.clone());
        }
        app.session_in = 48_200;
        app.session_out = 860;
        app.session_cached = 12_400;
        app.session_cost = estimate_cost(&app.model, 48_200, 860, 12_400);
        app.session_cost_tracked = true;
        Ok(app)
    }

    pub fn seed_turn(&mut self, user: &str, answer: &str, reasoning: &str) {
        self.messages.push(Message::user(user.to_string()));
        let mut assistant = Message::assistant();
        assistant.body = answer.to_string();
        assistant.reasoning = reasoning.to_string();
        assistant.pending = false;
        assistant.tokens_in = Some(48_200);
        assistant.tokens_out = Some(240);
        assistant.tokens_cached = Some(12_400);
        self.messages.push(assistant);
        self.booting = false;
        self.cache_width = 0;
    }

    pub fn seed_streaming(&mut self, user: &str, partial: &str) {
        self.messages.push(Message::user(user.to_string()));
        let mut assistant = Message::assistant();
        assistant.body = partial.to_string();
        assistant.pending = true;
        self.messages.push(assistant);
        self.booting = false;
        self.streaming = true;
        self.stream_tok_per_sec = Some(28.4);
        self.stream_ttft_ms = Some(640);
        self.stream_rate_estimated = true;
        self.cache_width = 0;
    }

    pub fn theme(&self) -> crate::theme::Theme {
        crate::theme::Theme::get(self.theme_id)
    }

    pub fn new_conversation(&self) -> Conversation {
        let mut conv =
            Conversation::new_with_system_prompt(&self.model, &self.default_system_prompt);
        conv.effort = self.effort.clone();
        conv.workspace = self.workspace_launch.to_string_lossy().into_owned();
        conv
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        let body = one_line(&text.into(), 120);
        if let Some((last, at)) = self.toasts.last_mut() {
            if last == &body {
                *at = Instant::now();
                return;
            }
        }
        self.toasts.push((body, Instant::now()));
        if self.toasts.len() > TOAST_MAX {
            let extra = self.toasts.len() - TOAST_MAX;
            self.toasts.drain(..extra);
        }
    }

    pub fn prune_toasts(&mut self) -> bool {
        let before = self.toasts.len();
        self.toasts.retain(|(_, at)| at.elapsed() < TOAST_TTL);
        before != self.toasts.len()
    }

    #[cfg(test)]
    pub fn toast_text(&self) -> Option<&str> {
        self.toasts
            .iter()
            .rev()
            .find(|(_, at)| at.elapsed() < TOAST_TTL)
            .map(|(text, _)| text.as_str())
    }

    pub(crate) fn set_active_model(&mut self, model: String) {
        self.model = model;
        self.save_config();
        let window = self
            .agent_rt
            .as_ref()
            .map(|rt| api::context_window_for_with_overrides(&self.model, &rt.model_overrides))
            .unwrap_or_else(|| api::context_window_for(&self.model));
        self.agent.gauge.window_tokens = window;
        let needs_harness_reload = self.agent.mode.is_agent()
            && self.agent_rt.as_ref().is_some_and(|rt| {
                rt.process.is_some() && !rt.configured_models.contains(&self.model)
            });
        if needs_harness_reload {
            if self.streaming {
                self.toast("Model switched; run /harness restart after this turn for Agent mode.");
            } else {
                let preserved_sid = self.agent.session_id.clone();
                self.restart_agent_preserving_session(preserved_sid);
                self.toast("Reloaded Agent harness for new model.");
            }
        }
    }

    pub(super) fn push_turn_before_queued(
        &mut self,
        user: Message,
        assistant: Option<Message>,
    ) -> usize {
        let at = self
            .messages
            .iter()
            .position(|m| m.kind == Kind::Queued)
            .unwrap_or(self.messages.len());
        self.messages.insert(at, user);
        let mut after = at + 1;
        if let Some(asst) = assistant {
            self.messages.insert(after, asst);
            after += 1;
        }
        after
    }

    pub fn set_workspace_path(&mut self, raw: &str) -> Result<PathBuf, String> {
        let path = crate::files::resolve_workspace_dir(&self.workspace_launch, raw)?;
        let changed = path != self.workspace;
        self.workspace = path.clone();
        self.conv.workspace = path.to_string_lossy().into_owned();
        self.save_conv_if_started();
        if changed
            && (self.agent_startup_job.is_some()
                || self
                    .agent_rt
                    .as_ref()
                    .is_some_and(|rt| rt.process.is_some()))
        {
            self.shutdown_agent();
            if self.agent.mode.is_agent() {
                self.reset_agent_canvas();
                if let Err(err) = self.ensure_agent_started() {
                    self.push(Message::error(err));
                }
            }
        }
        Ok(path)
    }

    /// Saved conversations, newest first. Parsing every file is too slow to repeat on each
    /// frame, so the list is cached until `invalidate_sessions` runs.
    pub fn sessions(&self) -> Vec<history::Listed> {
        self.session_cache
            .borrow_mut()
            .get_or_insert_with(history::list)
            .clone()
    }

    pub(crate) fn invalidate_sessions(&self) {
        self.session_cache.replace(None);
    }

    pub(super) fn save_conv(&mut self) -> Result<(), String> {
        self.invalidate_sessions();
        history::save(&mut self.conv)
    }

    /// Saves the current conversation only once it holds a user message, so browsing
    /// never leaves empty "(untitled)" files behind.
    pub(super) fn save_conv_if_started(&mut self) {
        if self
            .conv
            .messages
            .iter()
            .any(|entry| entry.role == history::Role::User)
        {
            self.persist_view();
            let _ = self.save_conv();
        }
    }

    pub fn open_session_picker(&mut self) {
        self.close_all_overlays();
        self.invalidate_sessions();
        self.session_picker_open = true;
        self.session_rename = None;
        if self.agent.mode.is_agent() {
            self.refresh_agent_sessions();
            self.session_picker_selected = self
                .agent
                .session_id
                .as_deref()
                .and_then(|active| self.agent.sessions.iter().position(|s| s.id == active))
                .map_or(0, |i| i + 1);
            self.session_picker_preview = None;
            return;
        }
        self.session_picker_selected = self
            .sessions()
            .iter()
            .position(|item| item.id == self.conv.id)
            .map_or(0, |i| i + 1);
        self.update_session_preview();
    }

    pub fn update_session_preview(&mut self) {
        self.session_picker_preview =
            self.session_picker_selected
                .checked_sub(1)
                .and_then(|index| {
                    self.sessions()
                        .get(index)
                        .and_then(|item| history::load(&item.path))
                });
    }

    fn settings_patch(&self) -> serde_json::Value {
        serde_json::json!({
            "model": self.model,
            "effort": self.effort,
            "max_tokens": self.max_tokens,
            "show_reasoning": self.show_reasoning,
            "theme": self.theme_id.as_str(),
            "system_prompt": self.default_system_prompt,
            "draft": self.input,
        })
    }

    fn persist_settings(&self) -> Result<(), String> {
        history::save_settings(&self.settings_patch())
    }

    pub(super) fn persist_effort(&mut self) {
        self.conv.effort = self.effort.clone();
        self.save_config();
        self.save_conv_if_started();
    }

    fn save_config(&mut self) {
        match self.persist_settings() {
            Ok(()) => {
                self.draft_dirty = false;
                self.draft_changed_at = None;
            }
            Err(error) => {
                self.draft_dirty = false;
                self.draft_changed_at = None;
                self.push(Message::error(format!("Could not save settings: {error}")));
            }
        }
    }

    pub fn save_draft_if_due(&mut self) -> bool {
        let due = self
            .draft_changed_at
            .is_some_and(|changed| changed.elapsed() >= std::time::Duration::from_millis(500));
        if self.draft_dirty && due {
            self.save_config();
            true
        } else {
            false
        }
    }

    pub fn flush_settings(&mut self) -> Result<(), String> {
        if !self.draft_dirty {
            return Ok(());
        }
        self.persist_settings()?;
        self.draft_dirty = false;
        self.draft_changed_at = None;
        Ok(())
    }

    fn record(&mut self, partial: bool) {
        let Some(user) = self.pending_user.clone() else {
            return;
        };
        let Some(last) = self.messages.iter().rev().find(|m| m.kind != Kind::Queued) else {
            return;
        };
        let keep = match last.kind {
            Kind::Assistant => !(last.body.trim().is_empty() && last.reasoning.trim().is_empty()),
            Kind::Error | Kind::Note => {
                !last.body.trim().is_empty() && last.body.trim() != "Interrupted."
            }
            _ => false,
        };
        if !keep {
            return;
        }
        let kind = last.kind;
        let body = last.body.clone();
        let reasoning = last.reasoning.clone();
        let tokens_in = last.tokens_in;
        let tokens_out = last.tokens_out;
        let tokens_cached = last.tokens_cached;
        self.pending_user = None;
        self.conv.model = self.model.clone();
        let same_user = self
            .conv
            .messages
            .last()
            .is_some_and(|entry| entry.role == history::Role::User && entry.content == user);
        if !same_user {
            self.conv.messages.push(history::Entry::user(user));
        }
        let mut assistant = history::Entry::assistant(body, kind == Kind::Assistant && partial);
        assistant.reasoning = reasoning;
        assistant.tokens_in = tokens_in;
        assistant.tokens_out = tokens_out;
        assistant.tokens_cached = tokens_cached;
        self.conv.messages.push(assistant);
        self.persist_view();
        if let Err(error) = self.save_conv() {
            self.push(Message::error(error));
        }
    }

    pub fn suggestions(&self) -> Vec<(String, String)> {
        if let Some(mention) = crate::files::current_mention(&self.input, self.cursor) {
            return crate::files::suggestions(&self.workspace, &mention);
        }
        let text = self.input.trim();
        if self.input.contains('\n') {
            return Vec::new();
        }

        if text.starts_with('/') {
            return COMMANDS
                .iter()
                .filter(|(name, _)| name.starts_with(text))
                .map(|(name, desc)| (name.to_string(), desc.to_string()))
                .collect();
        }

        Vec::new()
    }

    pub(super) fn persist_view(&mut self) {
        self.conv.scroll = self.scroll;
        self.conv.stick = self.stick;
    }

    pub(super) fn apply_saved_view(&mut self) {
        self.scroll = self.conv.scroll;
        self.stick = self.conv.stick;
        if self.stick {
            self.scroll = usize::MAX;
        }
    }

    pub(super) fn load_listed(&mut self, item: &history::Listed) -> bool {
        let Some(mut conv) = history::load(&item.path) else {
            return false;
        };
        self.stop();
        self.save_conv_if_started();
        self.pending_user = None;
        self.history_pos = None;
        self.messages.clear();
        for entry in &conv.messages {
            match entry.role {
                history::Role::User => self.messages.push(Message::user(entry.content.as_str())),
                history::Role::Assistant => {
                    let mut assistant = Message::new(Kind::Assistant, entry.content.as_str());
                    assistant.reasoning = entry.reasoning.clone();
                    assistant.partial = entry.partial;
                    assistant.tokens_in = entry.tokens_in;
                    assistant.tokens_out = entry.tokens_out;
                    assistant.tokens_cached = entry.tokens_cached;
                    self.messages.push(assistant);
                }
                history::Role::System => {}
            }
        }
        if !conv.model.is_empty() {
            self.model = conv.model.clone();
        }
        if EFFORTS.contains(&conv.effort.as_str()) {
            self.effort = conv.effort.clone();
        } else {
            conv.effort = self.effort.clone();
        }
        let saved_ws = PathBuf::from(&conv.workspace);
        self.workspace = if !conv.workspace.is_empty() && saved_ws.is_dir() {
            saved_ws
        } else {
            self.workspace_launch.clone()
        };
        self.conv = conv;
        self.clear_transient_session_state();
        self.agent_synced_msg_count = 0;
        self.last_agent_synced_before_send = None;
        self.agent.session_id = None;
        self.apply_saved_view();
        self.cache_width = 0;
        true
    }

    pub(super) fn start_new_conversation(&mut self) {
        self.stop();
        self.save_conv_if_started();
        self.pending_user = None;
        self.history_pos = None;
        self.messages.clear();
        self.clear_transient_session_state();
        self.agent_synced_msg_count = 0;
        self.last_agent_synced_before_send = None;
        self.agent.session_id = None;
        self.scroll = 0;
        self.stick = true;
        self.notify_ready = false;
        self.workspace = self.workspace_launch.clone();
        self.conv = self.new_conversation();
        self.cache_width = 0;
    }

    /// Deletes a saved conversation. Deleting the open one also clears the screen,
    /// otherwise the next save would bring it back.
    pub(super) fn delete_session(&mut self, item: &history::Listed) -> bool {
        let current = item.id == self.conv.id;
        if current {
            self.stop();
        }
        let removed = history::remove(&item.path);
        self.invalidate_sessions();
        if removed && current {
            self.pending_user = None;
            self.messages.clear();
            self.clear_transient_session_state();
            self.agent_synced_msg_count = 0;
            self.last_agent_synced_before_send = None;
            self.agent.session_id = None;
            self.conv = self.new_conversation();
            self.cache_width = 0;
        }
        removed
    }

    pub(super) fn clear_transient_session_state(&mut self) {
        self.agent.tools.clear();
        self.agent.subagents.clear();
        self.agent.diffs.clear();
        self.agent.pending_permissions.clear();
        self.agent.active_question = None;
        self.pending_questions.clear();
        self.agent.question_state = crate::harness::types::QuestionPromptState::default();
        self.agent.gauge.used_tokens = 0;
        self.agent.compacting = false;
        if let Some(ref mut rt) = self.agent_rt {
            rt.handoff_warned_75 = false;
        }
        self.expanded_code.clear();
        self.expanded_tools.clear();
        self.expanded_diffs.clear();
        self.expanded_reasoning.clear();
        self.agent_op_gen = self.agent_op_gen.wrapping_add(1);
    }

    pub(super) fn toggle_reasoning(&mut self) {
        self.show_reasoning = !self.show_reasoning;
        self.save_config();
        let state = if self.show_reasoning {
            "visible"
        } else {
            "hidden"
        };
        self.push(Message::note(format!("Reasoning is {state}.")));
    }

    pub(super) fn copy_last_response(&mut self, code_only: bool) {
        let Some(body) = self
            .messages
            .iter()
            .rev()
            .find(|m| m.kind == Kind::Assistant && !m.pending && !m.body.trim().is_empty())
            .map(|m| m.body.clone())
        else {
            self.push(Message::error("No response to copy."));
            return;
        };
        let text = if code_only {
            extract_last_code_block(&body).unwrap_or(body)
        } else {
            body
        };
        if !copy_to_clipboard(&text) {
            self.push(Message::error("Could not copy to the clipboard."));
            return;
        }
        let len = text.chars().count();
        self.push(Message::note(format!(
            "Copied {} to the clipboard.",
            crate::ui::plural(len, "character", "characters")
        )));
    }

    fn close_all_overlays(&mut self) {
        self.choice_menu = None;
        self.choice_filter.clear();
        self.stats_open = false;
        if self.session_picker_open {
            self.session_picker_open = false;
            self.session_picker_preview = None;
            self.session_rename = None;
            self.session_delete_confirm = None;
        }
        if self.palette_open {
            self.palette_open = false;
            self.palette_input.clear();
        }
        if self.help {
            self.help = false;
            self.help_scroll = 0;
        }
        if self.search_open {
            self.close_search();
        }
    }

    pub(super) fn open_palette(&mut self) {
        self.close_all_overlays();
        self.invalidate_sessions();
        self.palette_open = true;
        self.palette_input.clear();
        self.palette_selected = 0;
    }

    pub(super) fn open_search(&mut self, query: &str) {
        let query = query.to_string();
        self.close_all_overlays();
        self.search_open = true;
        self.search_query = query.clone();
        self.search_hit = None;
        self.expand_matching_search_folds(&query);
    }

    pub(super) fn open_stats(&mut self) {
        self.close_all_overlays();
        self.stats_open = true;
    }

    pub(crate) fn cached_attached_labels(&self) -> Vec<(String, bool)> {
        if !self.input.contains('@') {
            return Vec::new();
        }
        let mut slot = self.attach_cache.borrow_mut();
        if let Some((ref input, ref root, at, ref labels)) = *slot {
            if input == &self.input
                && root == &self.workspace
                && at.elapsed() < Duration::from_secs(1)
            {
                return labels.clone();
            }
        }
        let labels = crate::files::attached_labels(&self.input, &self.workspace);
        *slot = Some((
            self.input.clone(),
            self.workspace.clone(),
            Instant::now(),
            labels.clone(),
        ));
        labels
    }

    pub(super) fn expand_matching_search_folds(&mut self, query: &str) {
        let mut changed = false;
        for (msg_index, message) in self.messages.iter().enumerate() {
            if message.kind != Kind::Assistant {
                continue;
            }
            for fence in crate::ui::matching_folded_fences(&message.body, query) {
                if self.expanded_code.insert((msg_index, fence)) {
                    changed = true;
                }
            }
        }
        if changed || self.cache_lines.is_empty() {
            let width = self.cache_width;
            if changed {
                self.cache_width = 0;
            }
            if width > 0 {
                crate::ui::sync_cache(self, width);
            }
        }
    }

    pub(super) fn close_search(&mut self) {
        self.search_open = false;
        self.search_query.clear();
        self.search_hit = None;
        self.search_matches = 0;
    }

    pub(super) fn open_help(&mut self) {
        self.close_all_overlays();
        self.help = true;
        self.help_scroll = 0;
    }

    /// Closes the topmost dismissible panel. Returns false when none is open.
    pub(super) fn close_top_modal(&mut self) -> bool {
        if self.choice_menu.is_some() {
            self.choice_menu = None;
            self.choice_filter.clear();
        } else if self.stats_open {
            self.stats_open = false;
        } else if self.session_picker_open {
            self.session_picker_open = false;
            self.session_picker_preview = None;
            self.session_rename = None;
            self.session_delete_confirm = None;
        } else if self.palette_open {
            self.palette_open = false;
            self.palette_input.clear();
        } else if self.help {
            self.help = false;
            self.help_scroll = 0;
        } else {
            return false;
        }
        true
    }

    /// True when a dismissible panel is on screen and `pos` lies outside it.
    pub(super) fn click_outside_modal(&self, pos: (u16, u16)) -> bool {
        let r = self.modal_rect;
        if self.setup_open
            || !self.agent.pending_permissions.is_empty()
            || self.agent.active_question.is_some()
            || r.width == 0
            || r.height == 0
        {
            return false;
        }
        pos.0 < r.x
            || pos.0 >= r.x.saturating_add(r.width)
            || pos.1 < r.y
            || pos.1 >= r.y.saturating_add(r.height)
    }

    /// True while a modal covers the transcript, so clicks must not reach it.
    pub(super) fn modal_open(&self) -> bool {
        self.help
            || self.palette_open
            || self.setup_open
            || self.stats_open
            || self.session_picker_open
            || self.choice_menu.is_some()
            || !self.agent.pending_permissions.is_empty()
            || self.agent.active_question.is_some()
    }

    pub fn drain(&mut self) -> bool {
        let mut any = false;
        while let Ok(delta) = self.rx.try_recv() {
            self.on_delta(delta);
            any = true;
        }
        while let Some(delta) = self.chat_rx.as_mut().and_then(|rx| rx.try_recv().ok()) {
            self.on_delta(delta);
            any = true;
        }
        if self.drain_agent() {
            any = true;
        }
        any
    }
}

fn clip_note(text: &str) -> String {
    let clipped = one_line(text, 80);
    if clipped.is_empty() {
        "(empty)".to_string()
    } else {
        clipped
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.shutdown_agent();
        if let Some(job) = self.chat_job.take() {
            job.abort();
        }
        if let Some(job) = self.models_job.take() {
            job.abort();
        }
        self.save_conv_if_started();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat_app() -> App {
        let mut app = App::new().expect("app initialization failed");
        app.setup_open = false;
        app.booting = false;
        app
    }

    /// A workspace that `@` completion can see. A temp dir inside this git
    /// checkout is hidden by `git ls-files --exclude-standard`, so fall back
    /// to the crate root and always delete the folder.
    struct MentionDir(std::path::PathBuf);

    impl Drop for MentionDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn mention_dir(name: &str) -> MentionDir {
        let temp = std::env::temp_dir().join(name);
        let in_repo = temp.ancestors().any(|dir| dir.join(".git").is_dir());
        if !in_repo && std::fs::create_dir_all(&temp).is_ok() {
            return MentionDir(temp);
        }
        let _ = std::fs::remove_dir_all(&temp);
        let local = std::env::current_dir().unwrap().join(name);
        let _ = std::fs::remove_dir_all(&local);
        std::fs::create_dir_all(&local).unwrap();
        MentionDir(local)
    }

    #[test]
    fn extracts_last_code_block_properly() {
        let text = "Here's the code:\n```rust\nfn main() {}\n```\nAnd another:\n```python\nprint('hello')\n```\nDone.";
        let extracted = extract_last_code_block(text);
        assert_eq!(extracted, Some("print('hello')".to_string()));

        let no_code = "Plain text without code.";
        assert_eq!(extract_last_code_block(no_code), None);

        let unclosed = "```rust\nfn main() {}\n";
        assert_eq!(
            extract_last_code_block(unclosed),
            Some("fn main() {}".to_string())
        );
    }

    #[test]
    fn computes_context_limits_and_formats() {
        assert_eq!(
            model_context_limit("deepseek/deepseek-v4.1-flash-1017"),
            api::DEEPSEEK_CONTEXT_TOKENS
        );
        assert_eq!(
            model_context_limit("qwen/qwen4-35b-a3b"),
            api::CONTEXT_TOKENS
        );
        assert_eq!(model_context_limit("autre"), api::CONTEXT_TOKENS);
        assert_eq!(api::CONTEXT_TOKENS, 1_048_576);
        assert_eq!(api::DEEPSEEK_CONTEXT_TOKENS, 1_048_576);
        assert_eq!(api::MAX_OUTPUT_TOKENS, 262_144);

        assert_eq!(format_tokens(500), "500");
        assert_eq!(format_tokens(15_400), "15.4k");
        assert_eq!(format_tokens(1_000_000), "1.0M");
    }

    #[test]
    fn estimates_costs_accurately() {
        let deepseek = estimate_cost("deepseek/deepseek-v4.1-flash-1214", 1_000_000, 1_000_000, 0);
        assert!((deepseek - 0.75).abs() < 1e-9);
        let deepseek_cache =
            estimate_cost("deepseek/deepseek-v4.1-flash-1017", 1_000_000, 0, 1_000_000);
        assert!((deepseek_cache - 0.003).abs() < 1e-9);
        let deepseek_partial = estimate_cost(
            "deepseek/deepseek-v4.1-flash-1214",
            1_000_000,
            500_000,
            200_000,
        );
        assert!((deepseek_partial - 0.4206).abs() < 1e-9);

        let laser = estimate_cost("fortytwo/laser-blue", 1_000_000, 1_000_000, 0);
        assert!((laser - 0.563).abs() < 1e-9);
        let laser_cache = estimate_cost("fortytwo/laser-blue", 1_000_000, 0, 1_000_000);
        assert!((laser_cache - 0.002).abs() < 1e-9);
        let laser_partial = estimate_cost("fortytwo/laser-blue", 1_000_000, 0, 500_000);
        assert!((laser_partial - 0.0575).abs() < 1e-9);

        let cost = estimate_cost("qwen/qwen4-35b-a3b", 1_000_000, 1_000_000, 0);
        assert!((cost - 0.084).abs() < 1e-9);

        let cached = estimate_cost("qwen/qwen4-35b-a3b", 1_000_000, 0, 1_000_000);
        assert!((cached - 0.0006).abs() < 1e-9);

        let partial = estimate_cost("qwen/qwen4-35b-a3b", 1_000_000, 0, 200_000);
        assert!((partial - 0.00972).abs() < 1e-9);

        let nemotron = estimate_cost("nvidia/nemotron-3.5-super-vl", 1_000_000, 1_000_000, 0);
        assert!((nemotron - 0.60).abs() < 1e-9);
        let nemotron_cache = estimate_cost("nvidia/nemotron-3.5-super-vl", 1_000_000, 0, 1_000_000);
        assert!((nemotron_cache - 0.015).abs() < 1e-9);
        assert_eq!(
            estimate_cost("nvidia/nemotron-3.5-super-vl:free", 1_000_000, 1_000_000, 0),
            0.0
        );
    }

    #[test]
    fn queues_messages_during_streaming() {
        let mut app = chat_app();
        app.streaming = true;
        app.input = "Mon message next".to_string();
        app.submit();

        assert_eq!(app.message_queue.len(), 1);
        assert_eq!(app.message_queue[0], "Mon message next");
        assert!(app
            .messages
            .iter()
            .any(|m| m.kind == Kind::Queued && m.body == "Mon message next"));
    }

    #[test]
    fn cancels_the_queue_when_generation_stops() {
        let mut app = chat_app();
        app.streaming = true;
        app.messages.push(Message::queued("suite".to_string()));
        app.message_queue.push_back("suite".to_string());
        app.stop();
        assert!(app.message_queue.is_empty());
        assert!(!app.streaming);
        assert!(!app
            .messages
            .iter()
            .any(|message| message.kind == Kind::Queued));
        assert!(app.toast_text().unwrap_or("").contains("cancelled"));
    }

    #[test]
    fn model_command_aliases_open_the_same_menu() {
        for name in ["/model", "/models"] {
            let mut app = chat_app();
            app.command(name);
            assert_eq!(app.choice_menu, Some(ChoiceMenu::Model), "{name}");
        }
    }

    #[test]
    fn opens_session_picker_on_left_arrow_at_empty_input() {
        let mut app = chat_app();
        app.input = String::new();
        app.cursor = 0;
        app.session_picker_open = false;
        app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        assert!(app.session_picker_open);
    }

    #[test]
    fn session_picker_enter_on_new_row_starts_a_conversation() {
        let mut app = chat_app();
        app.messages.push(Message::user("old".to_string()));
        app.session_picker_open = true;
        app.session_picker_selected = 0;
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(!app.session_picker_open);
        assert!(app.messages.is_empty());
        assert!(app.toast_text().unwrap_or("").contains("New conversation"));
    }

    #[test]
    fn session_picker_n_starts_a_new_conversation() {
        let mut app = chat_app();
        app.messages.push(Message::user("old".to_string()));
        app.session_picker_open = true;
        app.session_picker_selected = 3;
        app.on_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        assert!(!app.session_picker_open);
        assert!(app.messages.is_empty());
        assert!(app.toast_text().unwrap_or("").contains("New conversation"));
    }

    #[test]
    fn session_picker_click_starts_a_new_conversation() {
        let mut app = chat_app();
        app.messages.push(Message::user("old".to_string()));
        app.session_picker_open = true;
        app.list_hits.push(ClickHit {
            row: 5,
            x: 2,
            width: 20,
            kind: ClickKind::Session,
            index: 0,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 5,
            row: 5,
            modifiers: KeyModifiers::NONE,
        });
        assert!(!app.session_picker_open);
        assert!(app.messages.is_empty());
        assert!(app.toast_text().is_some());
    }

    #[test]
    fn mouse_wheel_moves_one_line_and_page_keys_move_a_screen() {
        let mut app = chat_app();
        app.scroll = 40;
        app.view_rows = 24;
        app.stick = true;
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.scroll, 39);
        assert!(!app.stick);
        app.page(1);
        assert_eq!(app.scroll, 62);
    }

    #[test]
    fn mouse_drag_selects_text_and_a_click_clears_it() {
        let mut app = chat_app();
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 4,
            row: 6,
            modifiers: KeyModifiers::NONE,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: 18,
            row: 8,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.select_anchor, Some((4, 6)));
        assert_eq!(app.select_end, Some((18, 8)));
        assert!(app.selection_dragged);
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 18,
            row: 8,
            modifiers: KeyModifiers::NONE,
        });
        assert!(!app.selection_copy);
        assert!(app.selection_dragged);
        assert!(!app.selecting);
        app.on_key(KeyEvent::new(
            KeyCode::Char('c'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ));
        assert!(app.selection_copy);

        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: 2,
            modifiers: KeyModifiers::NONE,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 2,
            row: 2,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.select_anchor, None);
        assert!(!app.selection_copy);
    }

    #[test]
    fn mouse_up_without_drag_events_keeps_selection_until_copy_shortcut() {
        let mut app = chat_app();
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 4,
            row: 6,
            modifiers: KeyModifiers::NONE,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 18,
            row: 8,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.select_anchor, Some((4, 6)));
        assert_eq!(app.select_end, Some((18, 8)));
        assert!(!app.selection_copy);
        app.on_key(KeyEvent::new(
            KeyCode::Char('c'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        ));
        assert!(app.selection_copy);
    }

    #[test]
    fn ctrl_c_copies_selection_instead_of_quitting() {
        let mut app = chat_app();
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 1,
            row: 1,
            modifiers: KeyModifiers::NONE,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 8,
            row: 1,
            modifiers: KeyModifiers::NONE,
        });
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(app.selection_copy);
        assert!(!app.should_quit);
        app.clear_selection();
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(!app.should_quit);
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(app.should_quit);
    }

    #[test]
    fn ctrl_c_needs_a_second_press_within_two_seconds() {
        let mut app = chat_app();
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(!app.should_quit);
        assert!(app.quit_confirm_active());
        app.quit_armed_at = Instant::now().checked_sub(std::time::Duration::from_secs(3));
        app.poll_transients();
        assert!(!app.quit_confirm_active());
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(!app.should_quit);
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(app.should_quit);
    }

    #[test]
    fn escape_clears_selection_before_the_input() {
        let mut app = chat_app();
        app.input = "keep me".to_string();
        app.cursor = 7;
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 0,
            row: 3,
            modifiers: KeyModifiers::NONE,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 6,
            row: 3,
            modifiers: KeyModifiers::NONE,
        });
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.select_anchor, None);
        assert_eq!(app.input, "keep me");
    }

    #[test]
    fn up_recalls_the_last_prompt_without_removing_messages() {
        let mut app = chat_app();
        app.messages.push(Message::user("first question"));
        app.messages.push(Message::assistant());
        app.messages.last_mut().unwrap().pending = false;
        app.messages.last_mut().unwrap().body = "an answer".into();
        app.input.clear();
        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(app.input, "first question");
        assert_eq!(app.messages.len(), 2);
    }

    #[test]
    fn ctrl_z_restores_the_previous_input() {
        let mut app = chat_app();
        app.input.clear();
        app.cursor = 0;
        app.insert("hello");
        app.insert(" world");
        app.undo_input();
        assert_eq!(app.input, "hello");
    }

    #[test]
    fn regenerate_keeps_the_user_message() {
        let mut app = chat_app();
        app.messages.push(Message::user("first question"));
        app.messages.push(Message::assistant());
        app.messages.last_mut().unwrap().pending = false;
        app.messages.last_mut().unwrap().body = "an answer".into();
        app.regenerate();
        assert_eq!(
            app.messages
                .iter()
                .filter(|message| message.kind == Kind::User)
                .count(),
            1
        );
        assert!(!app
            .messages
            .iter()
            .any(|message| { message.kind == Kind::Assistant && message.body == "an answer" }));
    }

    #[test]
    fn double_click_selects_a_word_from_cached_screen_text() {
        let mut app = chat_app();
        app.screen_text = vec!["hello world".to_string()];
        app.last_click_at = Some(Instant::now());
        app.last_click_pos = (1, 0);
        app.click_count = 1;
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 1,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.select_anchor, Some((0, 0)));
        assert_eq!(app.select_end, Some((4, 0)));
        assert!(app.selection_dragged);
    }

    #[test]
    fn click_in_the_input_places_the_caret() {
        let mut app = chat_app();
        app.input = "hello".to_string();
        app.cursor = 5;
        app.input_width = 40;
        app.input_rect = Rect::new(0, 10, 50, 1);
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 6,
            row: 10,
            modifiers: KeyModifiers::NONE,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 6,
            row: 10,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.cursor, 2);
    }

    #[test]
    fn clicking_a_code_copy_hit_copies_without_selecting() {
        let mut app = chat_app();
        app.code_hits.push(CodeHit {
            row: 4,
            col_start: 20,
            col_end: 22,
            content: "fn main() {}".into(),
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 21,
            row: 4,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.copied_code(), Some("fn main() {}"));
        assert_eq!(app.select_anchor, None);
    }

    #[test]
    fn shift_enter_inserts_a_newline() {
        let mut app = chat_app();
        app.input = "hello".to_string();
        app.cursor = 5;
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
        assert_eq!(app.input, "hello\n");
        assert!(!app.should_quit);
    }

    #[test]
    fn ctrl_a_selects_the_input_and_typing_replaces_it() {
        let mut app = chat_app();
        app.input = "draft".to_string();
        app.cursor = 5;
        app.on_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
        assert_eq!(app.input_selection_range(), Some((0, 5)));
        app.insert("new");
        assert_eq!(app.input, "new");
        assert_eq!(app.input_selection_range(), None);
    }

    #[test]
    fn clicking_a_suggestion_completes_it() {
        let mut app = chat_app();
        app.input = "/he".to_string();
        app.cursor = 3;
        app.list_hits.push(ClickHit {
            row: 8,
            x: 0,
            width: 40,
            kind: ClickKind::Suggestion,
            index: 0,
        });
        app.sug_i = 0;
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 4,
            row: 8,
            modifiers: KeyModifiers::NONE,
        });
        assert!(app.input.starts_with('/'));
        assert!(app.input.contains(' '));
    }

    #[test]
    fn shift_arrows_extend_the_input_selection() {
        let mut app = chat_app();
        app.input = "hello".to_string();
        app.cursor = 0;
        app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
        app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
        assert_eq!(app.input_selection_range(), Some((0, 2)));
        assert_eq!(app.cursor, 2);
        assert!(!app.session_picker_open);

        app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
        assert_eq!(app.input_selection_range(), Some((0, 1)));

        app.cursor = 0;
        app.input_anchor = None;
        app.input_sel_end = None;
        app.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
        assert!(!app.session_picker_open);
        assert_eq!(app.cursor, 0);
    }

    #[test]
    fn shift_up_down_extend_the_input_selection() {
        let mut app = chat_app();
        app.input = "hello\nworld".to_string();
        app.cursor = 0;
        app.input_width = 40;
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
        assert_eq!(app.cursor, 6);
        assert_eq!(app.input_selection_range(), Some((0, 6)));
        assert_eq!(&app.input[0..6], "hello\n");
        app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT));
        assert_eq!(app.cursor, 0);
        assert_eq!(app.input_selection_range(), None);
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
        assert_eq!(app.cursor, 6);
        assert_eq!(app.history_pos, None);
    }

    #[test]
    fn alt_gr_characters_are_inserted_in_the_input() {
        let mut app = chat_app();
        let alt_gr = KeyModifiers::CONTROL | KeyModifiers::ALT;
        for ch in ['@', '#', '{', '[', '|', '`', '\\', '~', '€'] {
            app.input.clear();
            app.cursor = 0;
            app.on_key(KeyEvent::new(KeyCode::Char(ch), alt_gr));
            assert_eq!(app.input, ch.to_string());
        }
        app.input = "keep".to_string();
        app.cursor = 4;
        app.on_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL));
        assert_ne!(app.input, "keepv");
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(!app.input.ends_with('c'));
    }

    #[test]
    fn ctrl_v_pastes_like_ctrl_shift_v() {
        let mut app = chat_app();
        app.input = "keep".to_string();
        app.cursor = 4;
        app.on_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL));
        assert_ne!(app.input, "keepv");
        assert!(app.input.starts_with("keep"));
        assert!(!app.should_quit);
    }

    #[test]
    fn mouse_wheel_over_a_long_input_scrolls_the_draft() {
        let mut app = chat_app();
        app.input = "a\nb\nc\nd\ne\nf\ng\nh\n".to_string();
        app.cursor = 0;
        app.input_width = 20;
        app.input_view_rows = 3;
        app.input_view_scroll = 0;
        app.input_rect = Rect::new(0, 20, 40, 3);
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 5,
            row: 21,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.input_view_scroll, 1);
        assert_eq!(app.cursor, 0);
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 5,
            row: 21,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.input_view_scroll, 2);
    }

    #[test]
    fn mouse_on_input_scrollbar_jumps_the_draft() {
        let mut app = chat_app();
        app.input = (0..20).map(|i| format!("line{i}\n")).collect();
        app.cursor = 0;
        app.input_width = 20;
        app.input_view_rows = 4;
        app.input_view_scroll = 0;
        app.input_rect = Rect::new(0, 20, 40, 4);
        app.input_scroll_bar = Rect::new(0, 20, 40, 4);
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 39,
            row: 23,
            modifiers: KeyModifiers::NONE,
        });
        assert!(app.input_view_scroll > 0);
        assert!(app.dragging_input_scroll);
    }

    #[test]
    fn moving_through_a_long_input_keeps_the_cursor_in_view() {
        let mut app = chat_app();
        app.input = "a\nb\nc\nd\ne\nf\n".to_string();
        app.cursor = 0;
        app.input_width = 20;
        app.input_view_rows = 2;
        app.input_view_scroll = 0;
        for _ in 0..4 {
            app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        assert!(app.cursor > 0);
        assert!(app.input_view_scroll > 0);
        app.on_key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
        assert_eq!(app.cursor, 0);
        assert_eq!(app.input_view_scroll, 0);
    }

    #[test]
    fn mouse_on_scrollbar_jumps_the_transcript() {
        let mut app = chat_app();
        app.scroll_bar = Rect::new(79, 2, 1, 20);
        app.scroll_total = 100;
        app.view_rows = 20;
        app.scroll = 0;
        app.stick = true;
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 79,
            row: 12,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.scroll, crate::text::bar_scroll(10, 100, 20));
        assert_eq!(crate::text::bar_thumb(app.scroll, 100, 20), 10);
        assert!(!app.stick);
        assert!(app.dragging_scroll);

        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: 79,
            row: 21,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.scroll, 80);
        assert!(app.stick);

        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 79,
            row: 21,
            modifiers: KeyModifiers::NONE,
        });
        assert!(!app.dragging_scroll);
    }

    #[test]
    fn clicking_the_jump_pill_returns_to_the_bottom() {
        let mut app = chat_app();
        app.stick = false;
        app.scroll = 12;
        app.jump_bottom = Rect::new(50, 18, 22, 1);
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 55,
            row: 18,
            modifiers: KeyModifiers::NONE,
        });
        assert!(app.stick);
        app.stick = false;
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 10,
            row: 18,
            modifiers: KeyModifiers::NONE,
        });
        assert!(!app.stick);
    }

    #[test]
    fn ctrl_x_cuts_the_input_selection() {
        let mut app = chat_app();
        app.input = "hello world".to_string();
        app.cursor = 11;
        app.input_anchor = Some(0);
        app.input_sel_end = Some(5);
        app.on_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        assert_eq!(app.input, " world");
        assert_eq!(app.input_selection_range(), None);
    }

    #[test]
    fn setup_menu_edits_the_active_field_and_rejects_an_empty_key() {
        let mut app = App::new().expect("app initialization failed");
        app.setup_open = true;
        app.setup_can_cancel = true;
        app.setup_field = 0;
        app.setup_key.clear();
        app.setup_key_cursor = 0;
        app.setup_endpoint = "https://example.test/v1".to_string();
        app.setup_endpoint_cursor = app.setup_endpoint.chars().count();

        app.on_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
        assert_eq!(app.setup_key, "k");
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(app.setup_field, 1);
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!app.setup_open);

        app.setup_open = true;
        app.setup_can_cancel = false;
        app.setup_field = 0;
        app.setup_key.clear();
        app.setup_key_cursor = 0;
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.setup_open);
        assert!(app.setup_error.contains("API key"));
    }

    #[test]
    fn history_aliases_open_the_session_picker() {
        for name in ["/history", "/hist", "/sessions"] {
            let mut app = chat_app();
            app.command(name);
            assert!(app.session_picker_open, "{name}");
        }
    }

    #[test]
    fn french_command_spellings_are_unknown() {
        for name in [
            "/aide",
            "/nouveau",
            "/historique",
            "/ouvrir",
            "/supprimer",
            "/modele",
            "/modèle",
            "/copier",
            "/titre",
            "/pensee",
            "/taille",
            "/recherche",
        ] {
            let mut app = chat_app();
            app.command(name);
            assert_eq!(app.choice_menu, None, "{name}");
            assert!(
                app.messages.iter().any(|message| {
                    message.kind == Kind::Error && message.body.contains("Unknown command")
                }),
                "{name}"
            );
        }
    }

    #[test]
    fn header_clicks_open_model_effort_and_theme_menus() {
        let mut app = chat_app();
        app.chrome_hits.push(ClickHit {
            row: 0,
            x: 10,
            width: 8,
            kind: ClickKind::HeaderModel,
            index: 0,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 12,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.choice_menu, Some(ChoiceMenu::Model));

        app.choice_menu = None;
        app.chrome_hits.push(ClickHit {
            row: 0,
            x: 40,
            width: 8,
            kind: ClickKind::HeaderEffort,
            index: 0,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 42,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.choice_menu, Some(ChoiceMenu::Effort));

        app.choice_menu = None;
        app.chrome_hits.push(ClickHit {
            row: 1,
            x: 60,
            width: 10,
            kind: ClickKind::HeaderTheme,
            index: 0,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 64,
            row: 1,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.choice_menu, Some(ChoiceMenu::Theme));
    }

    #[test]
    fn clicking_stop_halts_generation() {
        let mut app = chat_app();
        app.streaming = true;
        app.chrome_hits.push(ClickHit {
            row: 20,
            x: 12,
            width: 6,
            kind: ClickKind::Stop,
            index: 0,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 14,
            row: 20,
            modifiers: KeyModifiers::NONE,
        });
        assert!(!app.streaming);
        assert!(app.toast_text().unwrap_or("").contains("stopped"));
        app.select_anchor = Some((0, 0));
        app.select_end = Some((4, 0));
        app.selection_dragged = true;
        app.screen_text = vec!["hello world".to_string()];
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 14,
            row: 20,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.select_end, Some((4, 0)));
    }

    #[test]
    fn clicking_a_queued_message_removes_it() {
        let mut app = chat_app();
        app.streaming = true;
        app.messages.push(Message::queued("later".to_string()));
        app.message_queue.push_back("later".to_string());
        app.queue_hits.push(ClickHit {
            row: 8,
            x: 0,
            width: 40,
            kind: ClickKind::Queue,
            index: 0,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 4,
            row: 8,
            modifiers: KeyModifiers::NONE,
        });
        assert!(app.message_queue.is_empty());
        assert!(!app
            .messages
            .iter()
            .any(|message| message.kind == Kind::Queued));
    }

    #[test]
    fn search_enter_and_shift_enter_move_between_matches() {
        let mut app = chat_app();
        app.search_open = true;
        app.search_query = "hello".to_string();
        app.cache_lines = vec![
            Line::from("alpha"),
            Line::from("hello rust"),
            Line::from("beta"),
            Line::from("hello again"),
        ];
        app.scroll = 0;
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.search_hit, Some(1));
        assert_eq!(app.scroll, 0);
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.search_hit, Some(3));
        assert_eq!(app.scroll, 1);
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
        assert_eq!(app.search_hit, Some(1));
        app.on_key(KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE));
        assert_eq!(app.search_hit, Some(3));
    }

    #[test]
    fn typing_filters_the_model_choice_menu() {
        let mut app = chat_app();
        app.models = vec![
            "qwen/qwen3".to_string(),
            "openai/gpt".to_string(),
            "qwen/coder".to_string(),
        ];
        app.choice_menu = Some(ChoiceMenu::Model);
        app.on_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
        assert_eq!(app.choice_filter, "q");
        let options = app.choice_options(ChoiceMenu::Model);
        assert_eq!(options.len(), 2);
        assert!(options.iter().all(|(label, _)| label.contains("qwen")));
    }

    #[test]
    fn session_picker_r_on_new_row_does_not_rename() {
        let mut app = chat_app();
        app.session_picker_open = true;
        app.session_picker_selected = 0;
        app.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
        assert!(app.session_rename.is_none());
        app.on_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE));
        assert!(app
            .messages
            .iter()
            .any(|message| message.kind == Kind::Error));
    }

    #[test]
    fn persist_view_restores_scroll_when_reopening() {
        let mut app = chat_app();
        app.scroll = 17;
        app.stick = false;
        app.notify_ready = true;
        app.persist_view();
        assert_eq!(app.conv.scroll, 17);
        assert!(!app.conv.stick);
        app.scroll = 0;
        app.stick = true;
        app.apply_saved_view();
        assert_eq!(app.scroll, 17);
        assert!(!app.stick);
    }

    #[test]
    fn completing_an_at_mention_keeps_the_surrounding_text() {
        let folder = mention_dir(&format!("tender-ws-{}-mention", std::process::id()));
        std::fs::write(folder.0.join("unique_tender_note.txt"), "hello").unwrap();
        let mut app = chat_app();
        app.workspace = folder.0.clone();
        app.input = "see @uni please".to_string();
        app.cursor = 8;
        app.complete();
        assert!(app.input.contains("@unique_tender_note.txt"));
        assert!(app.input.starts_with("see "));
        assert!(app.input.contains(" please"));
    }

    #[test]
    fn completing_an_at_mention_replaces_the_rest_of_the_token() {
        let folder = mention_dir(&format!("tender-ws-{}-mid", std::process::id()));
        std::fs::write(folder.0.join("unique_tender_note.txt"), "hello").unwrap();
        let mut app = chat_app();
        app.workspace = folder.0.clone();
        app.input = "see @unile.txt please".to_string();
        app.cursor = 7;
        app.complete();
        assert!(app.input.contains("@unique_tender_note.txt"));
        assert!(!app.input.contains("le.txt"));
        assert!(app.input.contains(" please"));
    }

    #[test]
    fn notes_become_toasts_instead_of_transcript_messages() {
        let mut app = chat_app();
        app.push(Message::note("Theme: Engine."));
        assert!(app.messages.is_empty());
        assert_eq!(app.toast_text(), Some("Theme: Engine."));
    }

    #[test]
    fn clicking_outside_an_open_panel_closes_it() {
        let mut app = chat_app();
        app.help = true;
        app.modal_rect = Rect::new(10, 5, 30, 10);
        let click = |app: &mut App, column, row| {
            app.on_mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            });
        };
        click(&mut app, 20, 8);
        assert!(app.help, "a click inside the panel keeps it open");
        click(&mut app, 2, 2);
        assert!(!app.help, "a click outside the panel closes it");
    }

    #[test]
    fn toasts_stack_instead_of_replacing() {
        let mut app = chat_app();
        app.toast("first");
        app.toast("second");
        assert_eq!(app.toasts.len(), 2);
        assert_eq!(app.toast_text(), Some("second"));
        app.toast("second");
        assert_eq!(app.toasts.len(), 2);
        app.chrome_hits.push(ClickHit {
            row: 20,
            x: 0,
            width: 40,
            kind: ClickKind::Toast,
            index: 0,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: 20,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.toasts.len(), 1);
        assert_eq!(app.toast_text(), Some("second"));
    }

    #[test]
    fn footer_chip_opens_the_session_picker() {
        let mut app = chat_app();
        app.chrome_hits.push(ClickHit {
            row: 30,
            x: 4,
            width: 12,
            kind: ClickKind::FooterSessions,
            index: 0,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 6,
            row: 30,
            modifiers: KeyModifiers::NONE,
        });
        assert!(app.session_picker_open);
    }

    #[test]
    fn workspace_command_toasts_the_current_folder() {
        let mut app = chat_app();
        app.command("/workspace");
        assert!(app.toast_text().unwrap_or("").contains("Workspace"));
    }

    #[test]
    fn workspace_starts_at_launch_directory() {
        let app = chat_app();
        assert_eq!(app.workspace, app.workspace_launch);
        assert!(app.settings_patch().get("workspace").is_none());
    }

    #[test]
    fn clicking_edit_restores_message_and_truncates_context() {
        let mut app = chat_app();
        app.messages.push(Message::user("first question"));
        let mut first_reply = Message::assistant();
        first_reply.body = "first answer".to_string();
        app.messages.push(first_reply);
        app.messages.push(Message::user("second question"));
        let mut second_reply = Message::assistant();
        second_reply.body = "second answer".to_string();
        app.messages.push(second_reply);

        app.conv
            .messages
            .push(history::Entry::user("first question"));
        app.conv
            .messages
            .push(history::Entry::assistant("first answer", false));
        app.conv
            .messages
            .push(history::Entry::user("second question"));
        app.conv
            .messages
            .push(history::Entry::assistant("second answer", false));

        app.edit_hits.push(ClickHit {
            row: 3,
            x: 7,
            width: 6,
            kind: ClickKind::EditMessage,
            index: 2,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 8,
            row: 3,
            modifiers: KeyModifiers::NONE,
        });

        assert_eq!(app.input, "second question");
        assert_eq!(app.messages.len(), 2);
        assert_eq!(
            app.conv
                .messages
                .iter()
                .filter(|e| e.role == history::Role::User)
                .count(),
            1
        );
        assert_eq!(app.conv.messages.last().unwrap().content, "first answer");
    }

    #[test]
    fn new_conversation_keeps_the_current_effort() {
        let mut app = chat_app();
        app.effort = "xhigh".to_string();
        let conv = app.new_conversation();
        assert_eq!(conv.effort, "xhigh");
    }

    #[test]
    fn repeating_a_prompt_then_undo_keeps_the_earlier_turn() {
        let mut app = chat_app();
        app.messages.push(Message::user("hello"));
        let mut reply = Message::assistant();
        reply.pending = false;
        reply.body = "world".into();
        app.messages.push(reply);
        app.conv.messages.push(history::Entry::user("hello"));
        app.conv
            .messages
            .push(history::Entry::assistant("world", false));

        app.messages.push(Message::user("hello"));
        app.persist_user_turn("hello");
        assert_eq!(
            app.conv
                .messages
                .iter()
                .filter(|entry| entry.role == history::Role::User)
                .count(),
            2
        );

        app.command("/undo");
        assert_eq!(
            app.conv
                .messages
                .iter()
                .filter(|entry| entry.role == history::Role::User)
                .count(),
            1
        );
        assert!(app
            .conv
            .messages
            .iter()
            .any(|entry| { entry.role == history::Role::Assistant && entry.content == "world" }));
        assert_eq!(app.input, "hello");
    }

    #[test]
    fn record_keeps_pending_user_when_generation_was_interrupted() {
        let mut app = chat_app();
        app.pending_user = Some("hello".to_string());
        app.messages.push(Message::user("hello"));
        app.messages.push(Message::note("Interrupted."));
        app.record(true);
        assert_eq!(app.pending_user.as_deref(), Some("hello"));
        assert!(app
            .conv
            .messages
            .iter()
            .all(|entry| entry.role != history::Role::User));
    }

    #[test]
    fn records_the_answer_even_when_a_message_is_queued_after_it() {
        let mut app = chat_app();
        app.messages.push(Message::user("first"));
        let mut answer = Message::assistant();
        answer.body = "reply".to_string();
        app.messages.push(answer);
        app.messages.push(Message::queued("second"));
        app.pending_user = Some("first".to_string());
        app.record(false);
        let last = app.conv.messages.last().expect("recorded entry");
        assert_eq!(last.role, history::Role::Assistant);
        assert_eq!(last.content, "reply");
    }

    #[test]
    fn stopping_drops_the_stream_channel() {
        let mut app = chat_app();
        let (tx, rx) = unbounded_channel();
        app.chat_rx = Some(rx);
        app.streaming = true;
        app.messages.push(Message::assistant());
        app.stop();
        assert!(tx.send(Delta::Content("late".to_string())).is_err());
        app.drain();
        assert!(app.messages.iter().all(|m| !m.body.contains("late")));
    }

    #[test]
    fn deleting_the_open_session_clears_the_screen() {
        let mut app = chat_app();
        app.messages.push(Message::user("hello"));
        app.conv.messages.push(history::Entry::user("hello"));
        app.save_conv().expect("saved");
        let item = app
            .sessions()
            .into_iter()
            .find(|item| item.id == app.conv.id)
            .expect("listed");
        let old_id = app.conv.id.clone();
        assert!(app.delete_session(&item));
        assert!(app.messages.is_empty());
        assert_ne!(app.conv.id, old_id);
        assert!(app.sessions().iter().all(|item| item.id != old_id));
    }

    #[test]
    fn paste_goes_to_the_focused_field() {
        let mut app = chat_app();
        app.open_palette();
        app.handle(Event::Paste("theme\nnord".to_string()));
        assert_eq!(app.palette_input, "theme nord");
        assert!(app.input.is_empty());
    }

    #[test]
    fn opening_a_session_from_a_blank_chat_leaves_no_empty_file() {
        let mut app = chat_app();
        let blank_id = app.conv.id.clone();
        let mut other = app.new_conversation();
        other.messages.push(history::Entry::user("kept"));
        history::save(&mut other).expect("saved");
        let item = history::list()
            .into_iter()
            .find(|item| item.id == other.id)
            .expect("listed");
        assert!(app.load_listed(&item));
        assert!(history::list().iter().all(|item| item.id != blank_id));
    }

    #[test]
    fn rejects_unsafe_open_urls() {
        assert!(is_safe_http_url("https://fortytwo.network/docs?a=1&b=2"));
        assert!(is_safe_http_url(
            "https://en.wikipedia.org/wiki/Rust_(programming_language)"
        ));
        assert!(!is_safe_http_url("javascript:alert(1)"));
        assert!(!is_safe_http_url("file:///C:/Windows/System32/calc.exe"));
        assert!(!is_safe_http_url("https://"));
        assert!(!is_safe_http_url("https://example.com/a\" & calc"));
        assert!(!is_safe_http_url("https://example.com/\ncalc"));
        assert!(!is_safe_http_url("https://example.com/?x=1|calc"));
    }

    #[test]
    fn record_and_load_preserve_message_token_usage() {
        let mut app = chat_app();
        app.pending_user = Some("hello".to_string());
        app.messages.push(Message::user("hello"));
        let mut assistant = Message::assistant();
        assistant.pending = false;
        assistant.body = "hi".to_string();
        assistant.tokens_in = Some(1_500);
        assistant.tokens_out = Some(250);
        assistant.tokens_cached = Some(500);
        app.messages.push(assistant);
        app.record(false);

        let listed = app
            .sessions()
            .into_iter()
            .find(|item| item.id == app.conv.id)
            .expect("listed");
        let mut other = chat_app();
        other.session_in = 99_999;
        assert!(other.load_listed(&listed));
        let restored = other
            .messages
            .iter()
            .rev()
            .find(|m| m.kind == Kind::Assistant)
            .unwrap();
        assert_eq!(restored.tokens_in, Some(1_500));
        assert_eq!(restored.tokens_out, Some(250));
        assert_eq!(restored.tokens_cached, Some(500));
    }

    #[test]
    fn search_expands_matching_folded_code_blocks_and_matches_across_spans() {
        let mut app = chat_app();
        app.messages.push(Message::user("show code"));
        let mut assistant = Message::assistant();
        assistant.pending = false;
        assistant.body = format!(
            "Here is **bo**ld text:\n\n```rust\n{}\nlet hidden_target_needle = 42;\n```\n",
            "let filler = 1;\n".repeat(16)
        );
        app.messages.push(assistant);
        crate::ui::sync_cache(&mut app, 80);
        assert!(app.expanded_code.is_empty());

        app.open_search("bold");
        app.scroll_to_search_match(1);
        assert_eq!(app.search_matches, 1);

        app.open_search("hidden_target_needle");
        app.scroll_to_search_match(1);
        assert!(app.expanded_code.contains(&(1, 0)));
        assert_eq!(app.search_matches, 1);
    }

    #[test]
    fn truncated_reasoning_stays_in_reasoning_and_warns_user() {
        let mut app = chat_app();
        app.max_tokens = 2048;
        app.pending_user = Some("Solve exercise".to_string());
        app.messages.push(Message::user("Solve exercise"));
        app.messages.push(Message::assistant());
        app.streaming = true;

        app.on_delta(Delta::Reasoning("internal thought cut off".to_string()));
        app.on_delta(Delta::Content("  \n".to_string()));
        app.on_delta(Delta::Truncated);
        app.on_delta(Delta::Done);

        let reply = app
            .messages
            .iter()
            .rev()
            .find(|m| m.kind == Kind::Assistant)
            .expect("assistant message");
        assert!(!reply.pending);
        assert!(reply.partial);
        assert!(reply.body.is_empty());
        assert_eq!(reply.reasoning, "internal thought cut off");

        let toast = app.toast_text().unwrap_or("");
        assert!(toast.contains("max_tokens"));
        assert!(toast.contains("Ctrl+T"));

        let saved = app.conv.messages.last().expect("saved assistant entry");
        assert_eq!(saved.role, history::Role::Assistant);
        assert!(saved.partial);
        assert!(saved.content.is_empty());
        assert_eq!(saved.reasoning, "internal thought cut off");

        let transcript = app.transcript();
        assert!(
            transcript
                .iter()
                .all(|item| item.get("role").and_then(|v| v.as_str()) != Some("assistant")),
            "empty-body reasoning-only turns must not be replayed as assistant content"
        );

        // Copying when only reasoning was produced must not copy an empty body.
        app.copy_last_response(false);
        assert!(app
            .messages
            .iter()
            .any(|m| m.kind == Kind::Error && m.body == "No response to copy."));
    }

    #[test]
    fn truncated_content_marks_partial_and_warns_user() {
        let mut app = chat_app();
        app.max_tokens = 1024;
        app.pending_user = Some("Write essay".to_string());
        app.messages.push(Message::user("Write essay"));
        app.messages.push(Message::assistant());
        app.streaming = true;

        app.on_delta(Delta::Content("Partial reply".to_string()));
        app.on_delta(Delta::Truncated);
        app.on_delta(Delta::Done);

        let reply = app
            .messages
            .iter()
            .rev()
            .find(|m| m.kind == Kind::Assistant)
            .expect("assistant message");
        assert!(reply.partial);
        assert_eq!(reply.body, "Partial reply");
        assert!(app.toast_text().unwrap_or("").contains("max_tokens"));
    }

    #[test]
    fn escape_returns_to_bottom_when_scrolled_up_and_input_empty() {
        let mut app = chat_app();
        app.stick = false;
        app.notify_ready = true;
        app.input = "draft".to_string();
        app.cursor = 5;

        // First Esc clears the non-empty input without moving scroll.
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.input.is_empty());
        assert!(!app.stick);

        // Second Esc with empty input jumps back to the bottom.
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.stick);
        assert!(!app.notify_ready);
    }

    #[test]
    fn regression_modal_blocks_mouse_clickthrough_paste_leakage_and_rename_state() {
        let mut app = chat_app();
        app.help = true;
        app.input = "keep".into();
        app.cursor = 4;
        app.handle(Event::Paste("leaked".into()));
        assert_eq!(app.input, "keep");

        app.help = false;
        app.choice_menu = Some(ChoiceMenu::Model);
        app.modal_rect = Rect::new(5, 3, 40, 12);
        app.input_rect = Rect::new(2, 6, 30, 3);
        app.chrome_hits.push(ClickHit {
            row: 6,
            x: 10,
            width: 8,
            kind: ClickKind::HeaderTheme,
            index: 0,
        });
        app.on_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 12,
            row: 6,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.choice_menu, Some(ChoiceMenu::Model));

        app.choice_menu = None;
        app.agent.mode = crate::harness::types::AgentMode::Build;
        app.agent.sessions.clear();
        app.session_picker_open = true;
        app.session_rename = Some("stale".into());
        app.session_delete_confirm = None;
        app.session_picker_selected = 1;
        app.handle(Event::Key(KeyEvent::new(
            KeyCode::Enter,
            KeyModifiers::NONE,
        )));
        assert!(app.session_rename.is_none());
        assert!(!app.session_picker_open);
    }

    #[test]
    fn history_older_clamps_a_position_past_the_end() {
        let mut app = chat_app();
        app.messages.push(Message::user("alpha"));
        app.messages.push(Message::user("beta"));
        app.history_pos = Some(50);
        app.input = "draft".into();
        app.history_older();
        assert_eq!(app.input, "alpha");
        assert_ne!(app.history_pos, Some(50));
    }

    #[test]
    fn undo_edit_and_new_chat_reset_recall_and_clear_the_queue() {
        let mut app = chat_app();
        app.messages.push(Message::user("alpha"));
        let mut reply = Message::assistant();
        reply.pending = false;
        reply.body = "one".into();
        app.messages.push(reply);
        app.history_pos = Some(9);
        app.message_queue.push_back("later".into());
        app.messages.push(Message::queued("later"));
        app.command("/undo");
        assert_eq!(app.history_pos, None);
        assert!(app.message_queue.is_empty());
        assert_eq!(app.input, "alpha");

        app.messages.push(Message::user("beta"));
        app.history_pos = Some(4);
        app.message_queue.push_back("queued".into());
        app.edit_message_at(app.messages.len() - 1);
        assert_eq!(app.history_pos, None);
        assert!(app.message_queue.is_empty());
        assert_eq!(app.input, "beta");

        app.history_pos = Some(2);
        app.start_new_conversation();
        assert_eq!(app.history_pos, None);

        app.messages.push(Message::user("kept"));
        app.conv.messages.push(history::Entry::user("kept"));
        app.save_conv().expect("saved");
        let item = app
            .sessions()
            .into_iter()
            .find(|item| item.id == app.conv.id)
            .expect("listed");
        app.history_pos = Some(3);
        assert!(app.load_listed(&item));
        assert_eq!(app.history_pos, None);
    }

    #[test]
    fn failed_stream_persists_the_error_before_recording() {
        let mut app = chat_app();
        app.pending_user = Some("hello".into());
        app.messages.push(Message::user("hello"));
        app.messages.push(Message::assistant());
        app.streaming = true;
        app.on_delta(Delta::Failed("Quota exceeded".into()));
        assert!(app.pending_user.is_none());
        assert!(app
            .messages
            .iter()
            .any(|m| m.kind == Kind::Error && m.body == "Quota exceeded"));
        assert!(app
            .conv
            .messages
            .iter()
            .any(|entry| entry.content == "Quota exceeded"));
    }

    #[test]
    fn empty_completion_persists_the_note() {
        let mut app = chat_app();
        app.pending_user = Some("hello".into());
        app.messages.push(Message::user("hello"));
        app.messages.push(Message::assistant());
        app.streaming = true;
        app.on_delta(Delta::Done);
        assert!(app.pending_user.is_none());
        assert!(app
            .messages
            .iter()
            .any(|m| { m.kind == Kind::Note && m.body == "The model returned no response." }));
        assert!(app
            .conv
            .messages
            .iter()
            .any(|entry| entry.content == "The model returned no response."));
    }

    #[test]
    fn fork_during_a_stream_records_the_partial_first() {
        let mut app = chat_app();
        app.streaming = true;
        app.pending_user = Some("hello".into());
        app.messages.push(Message::user("hello"));
        let mut assistant = Message::assistant();
        assistant.body = "partial answer".into();
        app.messages.push(assistant);
        app.command("/fork");
        assert!(!app.streaming);
        assert!(app
            .conv
            .messages
            .iter()
            .any(|entry| entry.content == "partial answer"));
    }
}
