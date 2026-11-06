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
use unicode_width::UnicodeWidthStr;

use crate::app::App;
use crate::theme::ThemeId;
use crate::ui;

const COLS: u16 = 104;
const ROWS: u16 = 36;

pub fn export() -> i32 {
    ui::freeze_anim(Some((true, 2)));
    let root = PathBuf::from("shots");
    let json_dir = root.join("json");
    if let Err(err) = fs::create_dir_all(&json_dir) {
        eprintln!("Could not create {}: {err}", json_dir.display());
        return 1;
    }
    let scenes: [(&str, fn() -> Result<App, String>); 10] = [
        ("01-welcome", scene_welcome),
        ("02-conversation", scene_chat),
        ("03-generation", scene_streaming),
        ("04-commands", scene_commands),
        ("05-help", scene_help),
        ("06-palette", scene_palette),
        ("07-stats", scene_stats),
        ("08-engine", scene_engine),
        ("09-monad", scene_monad),
        ("10-setup", scene_setup),
    ];
    let mut failed = false;
    for (name, scene) in scenes {
        let app = match scene() {
            Ok(app) => app,
            Err(err) => {
                eprintln!("{name} : {err}");
                failed = true;
                continue;
            }
        };
        let json_path = json_dir.join(format!("{name}.json"));
        let png_path = root.join(format!("{name}.png"));
        if let Err(err) = write_scene(app, &json_path) {
            eprintln!("{name} : {err}");
            failed = true;
            continue;
        }
        if let Err(err) = render_png(&json_path, &png_path) {
            eprintln!("{name} : {err}");
            failed = true;
            continue;
        }
        println!("{}", png_path.display());
    }
    if failed {
        1
    } else {
        0
    }
}

pub fn preview(scene: &str) -> i32 {
    ui::freeze_anim(Some((true, 2)));
    let built = match scene {
        "welcome" | "" => scene_welcome(),
        "conversation" | "chat" => scene_chat(),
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
    let deadline = Instant::now() + Duration::from_millis(ms);
    loop {
        if terminal.draw(|frame| ui::draw(frame, &mut app)).is_err() {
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

fn scene_engine() -> Result<App, String> {
    let mut app = scene_chat()?;
    app.theme_id = ThemeId::Engine;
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

fn write_scene(mut app: App, path: &std::path::Path) -> Result<(), String> {
    let backend = TestBackend::new(COLS, ROWS);
    let mut terminal = Terminal::new(backend)
        .map_err(|err| format!("Could not create the test terminal: {err}"))?;
    terminal
        .draw(|frame| ui::draw(frame, &mut app))
        .map_err(|err| format!("Could not render: {err}"))?;
    let buffer = terminal.backend().buffer();
    let mut json = String::new();
    json.push_str(&format!("{{\"w\":{COLS},\"h\":{ROWS},\"rows\":["));
    for y in 0..ROWS {
        if y > 0 {
            json.push(',');
        }
        json.push('[');
        let mut skip = 0usize;
        for x in 0..COLS {
            if x > 0 {
                json.push(',');
            }
            let cell = &buffer[(x, y)];
            let symbol = if skip > 0 {
                skip -= 1;
                ""
            } else {
                let symbol = cell.symbol();
                let width = UnicodeWidthStr::width(symbol);
                skip = width.saturating_sub(1);
                symbol
            };
            let bold = cell.modifier.contains(Modifier::BOLD);
            json.push_str(&format!(
                "{{\"t\":\"{}\",\"f\":{},\"b\":{},\"bold\":{}}}",
                json_escape(symbol),
                rgb_json(cell.fg),
                rgb_json(cell.bg),
                if bold { "true" } else { "false" }
            ));
        }
        json.push(']');
    }
    json.push_str("]}");
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend(json.into_bytes());
    fs::write(path, bytes).map_err(|err| format!("Could not write: {err}"))
}

fn rgb_json(color: Color) -> String {
    let [r, g, b] = to_rgb(color);
    format!("[{r},{g},{b}]")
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

fn json_escape(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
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
                0x2502 { $g.DrawLine($pen, $mx, $y0, $mx, $y1) }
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
