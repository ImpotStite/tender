use std::fs;
use std::io::stdout;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode};
use crossterm::execute;
use crossterm::terminal::SetTitle;
use ratatui::backend::TestBackend;
use ratatui::style::Color;
use ratatui::style::Modifier;
use ratatui::Terminal;
use serde_json::{json, Value};
use unicode_width::UnicodeWidthStr;

use crate::app::App;
use crate::theme::ThemeId;
use crate::ui;

const COLS: u16 = 104;
const ROWS: u16 = 36;

type Scene = fn() -> Result<App, String>;

const SCENES: [(&str, Scene); 11] = [
    ("01-welcome", scene_welcome),
    ("02-conversation", scene_chat),
    ("03-generation", scene_streaming),
    ("04-commands", scene_commands),
    ("05-help", scene_help),
    ("06-palette", scene_palette),
    ("07-stats", scene_stats),
    ("08-engine", scene_chat),
    ("09-monad", scene_monad),
    ("10-setup", scene_setup),
    ("11-agent", scene_agent),
];

pub fn export() -> i32 {
    ui::freeze_anim(Some((true, 2)));
    let root = PathBuf::from("shots");
    let json_dir = root.join("json");
    if let Err(err) = fs::create_dir_all(&json_dir) {
        eprintln!("Could not create {}: {err}", json_dir.display());
        return 1;
    }
    let mut failed = false;
    for (name, scene) in SCENES {
        let json_path = json_dir.join(format!("{name}.json"));
        let png_path = root.join(format!("{name}.png"));
        let result = scene()
            .and_then(|app| write_scene(app, &json_path))
            .and_then(|()| render_png(&json_path, &png_path));
        match result {
            Ok(()) => println!("{}", png_path.display()),
            Err(err) => {
                eprintln!("{name}: {err}");
                failed = true;
            }
        }
    }
    i32::from(failed)
}

pub fn preview(scene: &str) -> i32 {
    ui::freeze_anim(Some((true, 2)));
    let built = match scene {
        "welcome" | "" => scene_welcome(),
        "conversation" | "chat" => scene_chat(),
        "agent" => scene_agent(),
        other => {
            eprintln!("Unknown preview scene: {other}");
            return 2;
        }
    };
    let mut app = match built {
        Ok(app) => app,
        Err(err) => {
            eprintln!("{err}");
            return 1;
        }
    };
    let ms = std::env::var("TENDER_PREVIEW_MS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(4000);
    let _ = execute!(stdout(), SetTitle("Tender"));
    let mut terminal = ratatui::init();
    let _restore = PreviewRestore;
    let color_mode = crate::theme::detect_color_mode();
    let deadline = Instant::now() + Duration::from_millis(ms);
    loop {
        if terminal
            .draw(|frame| ui::draw_with_color_mode(frame, &mut app, color_mode))
            .is_err()
        {
            return 1;
        }
        if Instant::now() >= deadline {
            break;
        }
        match event::poll(Duration::from_millis(50)) {
            Ok(true) => {
                if let Ok(Event::Key(key)) = event::read() {
                    if matches!(key.code, KeyCode::Esc | KeyCode::Char('q')) {
                        break;
                    }
                }
            }
            Ok(false) => {}
            Err(_) => break,
        }
    }
    0
}

struct PreviewRestore;

impl Drop for PreviewRestore {
    fn drop(&mut self) {
        ratatui::restore();
    }
}

fn scene_welcome() -> Result<App, String> {
    let mut app = App::demo()?;
    app.theme_id = ThemeId::Engine;
    app.input.clear();
    app.cursor = 0;
    Ok(app)
}

fn scene_chat() -> Result<App, String> {
    let mut app = App::demo()?;
    app.theme_id = ThemeId::Engine;
    app.show_reasoning = true;
    app.seed_turn(
        "Briefly explain a for loop in Solidity.",
        "A `for` loop repeats a block while its condition is true.\n\n```solidity\nuint sum = 0;\nfor (uint i = 0; i < 10; i++) {\n    sum += i;\n}\n```\n\nGas costs grow with each iteration. Keep the bound fixed.",
        "Keep it brief, with a bounded example and a warning about gas.",
    );
    app.input = "What about an array?".to_string();
    app.cursor = app.input.chars().count();
    Ok(app)
}

fn scene_monad() -> Result<App, String> {
    let mut app = scene_chat()?;
    app.theme_id = ThemeId::Monad;
    Ok(app)
}

fn scene_streaming() -> Result<App, String> {
    let mut app = App::demo()?;
    app.theme_id = ThemeId::GruvboxDark;
    app.seed_streaming(
        "What if the bound is unknown?",
        "Unbounded loops consume gas until the block gas limit is reached.",
    );
    Ok(app)
}

fn scene_commands() -> Result<App, String> {
    let mut app = App::demo()?;
    app.theme_id = ThemeId::GruvboxDark;
    app.input = "/t".to_string();
    app.cursor = 2;
    Ok(app)
}

fn scene_help() -> Result<App, String> {
    let mut app = App::demo()?;
    app.theme_id = ThemeId::GruvboxDark;
    app.help = true;
    Ok(app)
}

fn scene_palette() -> Result<App, String> {
    let mut app = App::demo()?;
    app.theme_id = ThemeId::GruvboxDark;
    app.models = vec![
        "qwen/qwen3.8-27b".to_string(),
        "qwen/qwen3-coder".to_string(),
    ];
    app.palette_open = true;
    app.palette_input = "theme".to_string();
    Ok(app)
}

fn scene_setup() -> Result<App, String> {
    let mut app = App::demo()?;
    app.theme_id = ThemeId::Engine;
    app.setup_open = true;
    app.setup_can_cancel = false;
    app.setup_field = 0;
    app.setup_key.clear();
    app.setup_key_cursor = 0;
    app.setup_endpoint = "https://api.fortytwo.network/v1".to_string();
    app.setup_endpoint_cursor = app.setup_endpoint.chars().count();
    Ok(app)
}

fn scene_stats() -> Result<App, String> {
    let mut app = App::demo()?;
    app.theme_id = ThemeId::GruvboxDark;
    app.stats_open = true;
    app.stream_tok_per_sec = Some(31.2);
    app.stream_ttft_ms = Some(640);
    app.stream_rate_estimated = false;
    Ok(app)
}

fn scene_agent() -> Result<App, String> {
    use crate::harness::types::{
        AgentMode, ContextGauge, FileDiff, HarnessStatus, SubagentItem, ToolCallItem,
        ToolCallStatus,
    };

    let mut app = App::demo()?;
    app.theme_id = ThemeId::Engine;
    app.agent.mode = AgentMode::Build;
    app.agent.status = HarnessStatus::Ready {
        version: "1.19.5".to_string(),
    };
    app.agent.session_id = Some("ses_demo_agent".to_string());
    app.agent.gauge = ContextGauge {
        used_tokens: 68_400,
        window_tokens: 262_144,
    };
    app.seed_turn(
        "Check proxy tests and tighten timeout handling.",
        "Updated `src/proxy.rs` upstream connect timeout and verified all proxy tests pass.",
        "",
    );
    let subagent = SubagentItem {
        id: "sub_demo".to_string(),
        agent: "explore".to_string(),
        description: "Audit timeout constants in src/".to_string(),
        status: ToolCallStatus::Running,
    };
    let tool1 = ToolCallItem {
        id: "call_demo_1".to_string(),
        message_id: "msg_demo".to_string(),
        tool: "edit".to_string(),
        title: Some("src/proxy.rs".to_string()),
        status: ToolCallStatus::Completed,
        input_summary: "src/proxy.rs".to_string(),
        input_detail: "{}".to_string(),
        output: Some("Applied clean timeout constant.".to_string()),
        diff: Some(
            "@@ -16 +16 @@\n-const TIMEOUT: u64 = 10;\n+const TIMEOUT: u64 = 20;".to_string(),
        ),
        error: None,
        started_ms: Some(10),
        ended_ms: Some(42),
    };
    let tool2 = ToolCallItem {
        id: "call_demo_2".to_string(),
        message_id: "msg_demo".to_string(),
        tool: "bash".to_string(),
        title: Some("cargo test proxy".to_string()),
        status: ToolCallStatus::Running,
        input_summary: "cargo test proxy".to_string(),
        input_detail: "{}".to_string(),
        output: None,
        diff: None,
        error: None,
        started_ms: Some(50),
        ended_ms: None,
    };
    let diff = FileDiff {
        file: "src/proxy.rs".to_string(),
        patch: "@@ -16 +16 @@\n-const TIMEOUT: u64 = 10;\n+const TIMEOUT: u64 = 20;".to_string(),
        additions: 1,
        deletions: 1,
        status: Some("modified".to_string()),
    };
    if let Some(last) = app.messages.last_mut() {
        last.subagents.push(subagent.clone());
        last.tools.extend([tool1.clone(), tool2.clone()]);
        last.diffs.push(diff.clone());
    }
    app.agent.subagents.push(subagent);
    app.agent.tools.extend([tool1, tool2]);
    app.agent.diffs.push(diff);
    Ok(app)
}

fn write_scene(mut app: App, path: &std::path::Path) -> Result<(), String> {
    let backend = TestBackend::new(COLS, ROWS);
    let mut terminal = Terminal::new(backend)
        .map_err(|err| format!("Could not create the test terminal: {err}"))?;
    terminal
        .draw(|frame| ui::draw(frame, &mut app))
        .map_err(|err| format!("Could not render: {err}"))?;
    let buffer = terminal.backend().buffer();
    let rows: Vec<Value> = (0..ROWS)
        .map(|y| {
            let mut skip = 0usize;
            let cells: Vec<Value> = (0..COLS)
                .map(|x| {
                    let cell = &buffer[(x, y)];
                    let symbol = if skip > 0 {
                        skip -= 1;
                        String::new()
                    } else {
                        let symbol = cell.symbol();
                        skip = UnicodeWidthStr::width(symbol).saturating_sub(1);
                        symbol.replace(|c: char| c.is_control(), " ")
                    };
                    json!({
                        "t": symbol,
                        "f": to_rgb(cell.fg),
                        "b": to_rgb(cell.bg),
                        "bold": cell.modifier.contains(Modifier::BOLD),
                    })
                })
                .collect();
            Value::Array(cells)
        })
        .collect();
    let json = json!({ "w": COLS, "h": ROWS, "rows": rows });
    fs::write(path, json.to_string()).map_err(|err| format!("Could not write: {err}"))
}

fn to_rgb(color: Color) -> [u8; 3] {
    match color {
        Color::Rgb(r, g, b) => [r, g, b],
        Color::Black => [0, 0, 0],
        Color::Red => [205, 49, 49],
        Color::Green => [13, 188, 121],
        Color::Yellow => [229, 229, 16],
        Color::Blue => [36, 114, 200],
        Color::Magenta => [188, 63, 188],
        Color::Cyan => [17, 168, 205],
        Color::Gray => [170, 170, 170],
        Color::DarkGray => [128, 128, 128],
        Color::LightRed => [255, 102, 102],
        Color::LightGreen => [102, 255, 153],
        Color::LightYellow => [255, 255, 102],
        Color::LightBlue => [102, 153, 255],
        Color::LightMagenta => [255, 102, 255],
        Color::LightCyan => [102, 255, 255],
        Color::White => [255, 255, 255],
        Color::Indexed(index) => ansi256(index),
        Color::Reset => [40, 40, 40],
    }
}

fn ansi256(index: u8) -> [u8; 3] {
    if index < 16 {
        return to_rgb(match index {
            0 => Color::Black,
            1 => Color::Red,
            2 => Color::Green,
            3 => Color::Yellow,
            4 => Color::Blue,
            5 => Color::Magenta,
            6 => Color::Cyan,
            7 => Color::Gray,
            8 => Color::DarkGray,
            9 => Color::LightRed,
            10 => Color::LightGreen,
            11 => Color::LightYellow,
            12 => Color::LightBlue,
            13 => Color::LightMagenta,
            14 => Color::LightCyan,
            _ => Color::White,
        });
    }
    if (16..232).contains(&index) {
        let offset = index - 16;
        let r = offset / 36;
        let g = (offset % 36) / 6;
        let b = offset % 6;
        let level = |step: u8| if step == 0 { 0 } else { 55 + 40 * step };
        return [level(r), level(g), level(b)];
    }
    let gray = 8 + 10 * (index - 232);
    [gray, gray, gray]
}

fn render_png(json: &std::path::Path, png: &std::path::Path) -> Result<(), String> {
    let script = r#"
param([string]$JsonPath, [string]$PngPath)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
$raw = Get-Content -LiteralPath $JsonPath -Raw -Encoding UTF8
$data = $raw | ConvertFrom-Json
$cellW = 10
$cellH = 20
$width = [int]$data.w * $cellW
$height = [int]$data.h * $cellH
$bmp = New-Object System.Drawing.Bitmap $width, $height
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.TextRenderingHint = [System.Drawing.Text.TextRenderingHint]::AntiAliasGridFit
$g.Clear([System.Drawing.Color]::FromArgb(20, 20, 20))
$regular = [System.Drawing.FontStyle]::Regular
$boldStyle = [System.Drawing.FontStyle]::Bold
$pixel = [System.Drawing.GraphicsUnit]::Pixel
$fontName = "Consolas"
foreach ($name in @("Geist Mono", "Cascadia Mono", "Cascadia Code", "Consolas", "Courier New")) {
    $probe = [System.Drawing.Font]::new($name, 13, $regular, $pixel)
    if ($probe.Name -eq $name -or $probe.FontFamily.Name -eq $name) {
        $fontName = $name
        $probe.Dispose()
        break
    }
    $probe.Dispose()
}
$font = [System.Drawing.Font]::new($fontName, 13, $regular, $pixel)
$fontBold = [System.Drawing.Font]::new($fontName, 13, $boldStyle, $pixel)
$format = New-Object System.Drawing.StringFormat
$format.FormatFlags = [System.Drawing.StringFormatFlags]::NoWrap
$y = 0
foreach ($row in $data.rows) {
    $x = 0
    foreach ($cell in $row) {
        $bg = [System.Drawing.Color]::FromArgb([int]$cell.b[0], [int]$cell.b[1], [int]$cell.b[2])
        $brushBg = New-Object System.Drawing.SolidBrush $bg
        $g.FillRectangle($brushBg, $x * $cellW, $y * $cellH, $cellW, $cellH)
        $brushBg.Dispose()
        $text = [string]$cell.t
        if ($text.Length -gt 0) {
            $fg = [System.Drawing.Color]::FromArgb([int]$cell.f[0], [int]$cell.f[1], [int]$cell.f[2])
            $x0 = [single]($x * $cellW)
            $y0 = [single]($y * $cellH)
            $x1 = $x0 + $cellW
            $y1 = $y0 + $cellH
            $mx = $x0 + ($cellW / 2)
            $my = $y0 + ($cellH / 2)
            $pen = New-Object System.Drawing.Pen $fg, 2
            $drawn = $true
            $code = [int][char]$text[0]
            switch ($code) {
                0x2500 { $g.DrawLine($pen, $x0, $my, $x1, $my) }
                0x2501 {
                    $heavy = New-Object System.Drawing.Pen $fg, 3
                    $g.DrawLine($heavy, $x0, $my, $x1, $my)
                    $heavy.Dispose()
                }
                0x2502 { $g.DrawLine($pen, $mx, $y0, $mx, $y1) }
                0x258E {
                    $bar = New-Object System.Drawing.SolidBrush $fg
                    $g.FillRectangle($bar, $x0, $y0, 3, $cellH)
                    $bar.Dispose()
                }
                0x250C { $g.DrawLine($pen, $mx, $my, $x1, $my); $g.DrawLine($pen, $mx, $my, $mx, $y1) }
                0x2510 { $g.DrawLine($pen, $x0, $my, $mx, $my); $g.DrawLine($pen, $mx, $my, $mx, $y1) }
                0x2514 { $g.DrawLine($pen, $mx, $y0, $mx, $my); $g.DrawLine($pen, $mx, $my, $x1, $my) }
                0x2518 { $g.DrawLine($pen, $mx, $y0, $mx, $my); $g.DrawLine($pen, $x0, $my, $mx, $my) }
                0x251C { $g.DrawLine($pen, $mx, $y0, $mx, $y1); $g.DrawLine($pen, $mx, $my, $x1, $my) }
                0x2524 { $g.DrawLine($pen, $mx, $y0, $mx, $y1); $g.DrawLine($pen, $x0, $my, $mx, $my) }
                0x252C { $g.DrawLine($pen, $x0, $my, $x1, $my); $g.DrawLine($pen, $mx, $my, $mx, $y1) }
                0x2534 { $g.DrawLine($pen, $x0, $my, $x1, $my); $g.DrawLine($pen, $mx, $y0, $mx, $my) }
                0x253C { $g.DrawLine($pen, $x0, $my, $x1, $my); $g.DrawLine($pen, $mx, $y0, $mx, $y1) }
                0x256D { $g.DrawLine($pen, $mx, $my, $x1, $my); $g.DrawLine($pen, $mx, $my, $mx, $y1) }
                0x256E { $g.DrawLine($pen, $x0, $my, $mx, $my); $g.DrawLine($pen, $mx, $my, $mx, $y1) }
                0x2570 { $g.DrawLine($pen, $mx, $y0, $mx, $my); $g.DrawLine($pen, $mx, $my, $x1, $my) }
                0x256F { $g.DrawLine($pen, $mx, $y0, $mx, $my); $g.DrawLine($pen, $x0, $my, $mx, $my) }
                0x2588 {
                    $block = New-Object System.Drawing.SolidBrush $fg
                    $g.FillRectangle($block, $x0, ($y0 + 4), $cellW, ($cellH - 8))
                    $block.Dispose()
                }
                0x2591 {
                    $block = New-Object System.Drawing.SolidBrush $fg
                    $g.FillRectangle($block, ($x0 + 2), ($y0 + 7), ($cellW - 4), ($cellH - 14))
                    $block.Dispose()
                }
                default { $drawn = $false }
            }
            $pen.Dispose()
            if (-not $drawn) {
                $brush = New-Object System.Drawing.SolidBrush $fg
                $used = if ($cell.bold) { $fontBold } else { $font }
                $g.DrawString($text, $used, $brush, ($x0 - 1), ($y0 + 3), $format)
                $brush.Dispose()
            }
        }
        $x += 1
    }
    $y += 1
}
$bmp.Save($PngPath, [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose()
$bmp.Dispose()
$font.Dispose()
$fontBold.Dispose()
"#;
    let script_path = PathBuf::from("shots").join("render-frame.ps1");
    fs::write(&script_path, script).map_err(|err| format!("Could not write the script: {err}"))?;
    let status = Command::new("powershell")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &script_path.to_string_lossy(),
            json.to_string_lossy().as_ref(),
            png.to_string_lossy().as_ref(),
        ])
        .status()
        .map_err(|err| format!("Could not start PowerShell: {err}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "PNG rendering failed ({})",
            status.code().unwrap_or(-1)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ChoiceMenu, Kind, Message};
    use crate::history::{self, Conversation, Entry};

    fn render_grid(app: &mut App, cols: u16, rows: u16) -> Value {
        ui::freeze_anim(Some((true, 2)));
        let backend = TestBackend::new(cols, rows);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal.draw(|frame| ui::draw(frame, app)).expect("draw");
        let buffer = terminal.backend().buffer();
        let out_rows: Vec<Value> = (0..rows)
            .map(|y| {
                let mut skip = 0usize;
                let cells: Vec<Value> = (0..cols)
                    .map(|x| {
                        let cell = &buffer[(x, y)];
                        let symbol = if skip > 0 {
                            skip -= 1;
                            String::new()
                        } else {
                            let s = cell.symbol();
                            skip = UnicodeWidthStr::width(s).saturating_sub(1);
                            s.replace(|c: char| c.is_control(), " ")
                        };
                        json!({
                            "t": symbol,
                            "f": to_rgb(cell.fg),
                            "b": to_rgb(cell.bg),
                            "bo": cell.modifier.contains(Modifier::BOLD),
                            "it": cell.modifier.contains(Modifier::ITALIC),
                            "ul": cell.modifier.contains(Modifier::UNDERLINED),
                            "dm": cell.modifier.contains(Modifier::DIM),
                        })
                    })
                    .collect();
                Value::Array(cells)
            })
            .collect();
        ui::freeze_anim(None);
        json!({ "w": cols, "h": rows, "rows": out_rows })
    }

    fn rich_chat_app() -> App {
        let mut app = App::demo().expect("demo");
        app.theme_id = ThemeId::Engine;
        app.model = "deepseek/deepseek-v4.1-flash-1017".to_string();
        app.effort = "high".to_string();
        app.show_reasoning = true;
        app.seed_turn(
            "Briefly explain a for loop in Solidity and compare gas usage.",
            "A `for` loop repeats a block while its condition holds.\n\n```solidity\nuint sum = 0;\nfor (uint i = 0; i < 10; i++) {\n    sum += i;\n}\n```\n\n| Pattern | Gas profile | Safety |\n| --- | --- | --- |\n| Bounded loop | Predictable | Safe |\n| Unbounded loop | Grows linearly | Block limit risk |\n\nGas costs grow with each iteration. Keep the bound fixed.",
            "Keep it concise with a bounded Solidity example and a compact gas comparison table.",
        );
        app.input = "What about storage arrays?".to_string();
        app.cursor = app.input.chars().count();
        app
    }

    fn build_showcase_scenes() -> Vec<(&'static str, u16, u16, App)> {
        let mut out = Vec::new();

        // 01: Welcome
        let mut welcome = App::demo().expect("demo");
        welcome.theme_id = ThemeId::Engine;
        welcome.model = "deepseek/deepseek-v4.1-flash-1017".to_string();
        welcome.effort = "high".to_string();
        welcome.input.clear();
        welcome.cursor = 0;
        out.push(("01-welcome", COLS, ROWS, welcome));

        // 02: Conversation (standard 104x36)
        out.push(("02-conversation", COLS, ROWS, rich_chat_app()));

        // 03: Conversation ultrawide (148x32)
        out.push(("03-ultrawide", 148, 32, rich_chat_app()));

        // 04: Streaming + queued message
        let mut streaming = App::demo().expect("demo");
        streaming.theme_id = ThemeId::Engine;
        streaming.model = "deepseek/deepseek-v4.1-flash-1017".to_string();
        streaming.effort = "high".to_string();
        streaming.seed_streaming(
            "What happens if the loop bound is unbounded?",
            "Unbounded loops consume gas on every iteration until the transaction hits the block gas limit and reverts.",
        );
        streaming.messages.push(Message::new(
            Kind::Queued,
            "Show a safe pagination pattern next.",
        ));
        streaming.input.clear();
        streaming.cursor = 0;
        out.push(("04-streaming", COLS, ROWS, streaming));

        // 05: Action Palette over active conversation
        let mut palette = rich_chat_app();
        palette.models = vec![
            "deepseek/deepseek-v4.1-flash-1017".to_string(),
            "qwen/qwen3.8-27b".to_string(),
            "nvidia/nemotron-3.5-super-vl".to_string(),
        ];
        palette.palette_open = true;
        palette.palette_input.clear();
        palette.palette_selected = 1;
        out.push(("05-palette", COLS, ROWS, palette));

        // 06: API Usage & Costs over active conversation
        let mut stats = rich_chat_app();
        stats.stats_open = true;
        stats.stream_tok_per_sec = Some(42.6);
        stats.stream_ttft_ms = None;
        stats.stream_rate_estimated = false;
        out.push(("06-stats", COLS, ROWS, stats));

        // 07: Session Picker with preview + saved sessions
        let mut s1 = Conversation::new("deepseek/deepseek-v4.1-flash-1017");
        s1.title = "Solidity gas bounds & pagination".to_string();
        s1.title_custom = true;
        s1.messages
            .push(Entry::user("Briefly explain a for loop in Solidity."));
        s1.messages.push(Entry::assistant(
            "A for loop repeats a block while its condition holds. Keep bounds fixed to cap gas.",
            false,
        ));
        let _ = history::save(&mut s1);

        let mut s2 = Conversation::new("qwen/qwen3.8-27b");
        s2.title = "Refactor SSE stream parser".to_string();
        s2.title_custom = true;
        s2.messages.push(Entry::user(
            "How should we handle partial UTF-8 chunks in SSE?",
        ));
        s2.messages.push(Entry::assistant(
            "Buffer raw bytes until a newline delimiter before decoding UTF-8 lines.",
            false,
        ));
        let _ = history::save(&mut s2);

        let mut sessions = rich_chat_app();
        sessions.open_session_picker();
        let target_idx = sessions
            .sessions()
            .iter()
            .position(|item| item.title == "Refactor SSE stream parser")
            .map(|i| i + 1)
            .unwrap_or(1);
        sessions.session_picker_selected = target_idx;
        sessions.update_session_preview();
        out.push(("07-sessions", COLS, ROWS, sessions));

        // 08: Choice Menu (Model picker with filter)
        let mut choice = rich_chat_app();
        choice.models = vec![
            "deepseek/deepseek-v4.1-flash-1017".to_string(),
            "qwen/qwen3.8-27b".to_string(),
            "qwen/qwen3-coder".to_string(),
            "nvidia/nemotron-3.5-super-vl".to_string(),
            "nvidia/nemotron-3.5-super-vl:free".to_string(),
        ];
        choice.choice_menu = Some(ChoiceMenu::Model);
        choice.choice_filter = "qwen".to_string();
        choice.choice_selected = 0;
        out.push(("08-choice", COLS, ROWS, choice));

        // 09: Setup modal with inline validation error
        let mut setup = rich_chat_app();
        setup.setup_open = true;
        setup.setup_can_cancel = true;
        setup.setup_field = 0;
        setup.setup_key.clear();
        setup.setup_key_cursor = 0;
        setup.setup_endpoint = "https://api.fortytwo.network/v1".to_string();
        setup.setup_endpoint_cursor = setup.setup_endpoint.chars().count();
        setup.setup_error = "Enter an API key to continue.".to_string();
        out.push(("09-setup", COLS, ROWS, setup));

        // 10: Toasts + scrolled-up Jump Pill
        let mut toasts = rich_chat_app();
        toasts.seed_turn(
            "Show how to chunk an array safely.",
            "Process items in fixed windows using `start` and `end` indices so each transaction stays well under the gas limit.\n\n```solidity\nfunction processBatch(uint start, uint count) external {\n    uint end = start + count;\n    if (end > items.length) end = items.length;\n    for (uint i = start; i < end; i++) {\n        // process items[i]\n    }\n}\n```",
            "Demonstrate cursor-based batching.",
        );
        toasts.stick = false;
        toasts.scroll = 0;
        toasts.notify_ready = true;
        toasts.toast("Copied 248 characters to the clipboard.");
        toasts.toast("Theme: Engine.");
        out.push(("10-toasts", COLS, ROWS, toasts));

        // 11: Conversation Search (match count, highlight, focus isolation)
        let mut search = rich_chat_app();
        search.search_open = true;
        search.search_query = "Solidity".to_string();
        out.push(("11-search", COLS, ROWS, search));

        // 12: Help modal + TokyoNight theme (shows WCAG AA muted contrast too)
        let mut help = rich_chat_app();
        help.theme_id = ThemeId::TokyoNight;
        help.help = true;
        out.push(("12-help-tokyo", COLS, ROWS, help));

        // 13: Commands list (when typing / on empty chat)
        let mut commands = App::demo().expect("demo");
        commands.theme_id = ThemeId::Engine;
        commands.input = "/".to_string();
        commands.cursor = 1;
        commands.sug_i = 15;
        out.push(("13-commands", COLS, ROWS, commands));

        // 14: Agent mode scene
        let agent = scene_agent().expect("agent scene");
        out.push(("14-agent", COLS, ROWS, agent));

        out
    }

    #[test]
    fn showcase_scenes_render_cleanly_and_optionally_dump_json() {
        let dump_dir = std::env::var_os("TENDER_DUMP_SCENES").map(PathBuf::from);
        if let Some(ref dir) = dump_dir {
            fs::create_dir_all(dir).expect("create dump dir");
        }
        let scenes = build_showcase_scenes();
        for (name, cols, rows, mut app) in scenes {
            let grid = render_grid(&mut app, cols, rows);
            assert_eq!(grid["w"].as_u64(), Some(u64::from(cols)));
            assert_eq!(grid["h"].as_u64(), Some(u64::from(rows)));
            if let Some(ref dir) = dump_dir {
                let path = dir.join(format!("{name}.json"));
                fs::write(&path, grid.to_string()).expect("write scene json");
            }
        }
    }
}
