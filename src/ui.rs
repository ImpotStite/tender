use std::cell::{Cell, RefCell};
use std::collections::HashSet;

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;

use crate::app::{App, FoldKey, Kind, Message, COMMANDS};
use crate::text::{self, clip, display_width};
use crate::theme::{ColorMode, Theme, ThemeId};

pub mod agent;
pub mod agent_overlays;
mod format;
mod markdown;
mod overlays;

use format::{dim_backdrop, format_token_usage, meter_parts, quantize_buffer, reduced_motion};
pub(crate) use format::{format_int, plural};

#[cfg(test)]
use markdown::push_markdown;
use markdown::{
    apply_search_highlight, fence_sizes, push_markdown_folded, CodeBlocks, LinkHits,
    CODE_COPY_DONE, CODE_COPY_ICON, FOLD_CODE_LINES,
};
#[cfg(test)]
use markdown::{
    clean_latex_math, highlight_code_line, inline_spans, is_table_row, is_table_separator,
    parse_ordered_list, FOLD_CODE_PREVIEW_LINES,
};
pub(crate) use markdown::{line_matches_search, matching_folded_fences};
use overlays::*;

thread_local! {
    static PAINT: Cell<Theme> = Cell::new(Theme::get(ThemeId::DEFAULT));
}

fn bind_theme(theme: Theme) {
    PAINT.with(|cell| cell.set(theme));
}

fn paint() -> Theme {
    PAINT.with(|cell| cell.get())
}

#[derive(Default)]
struct Rendered {
    lines: Vec<Line<'static>>,
    code_blocks: CodeBlocks,
    links: LinkHits,
    queue: Vec<(usize, usize, usize)>,
    folds: Vec<(usize, FoldKey)>,
    code_fold_bars: Vec<(usize, usize)>,
}

fn has_transcript_content(app: &App) -> bool {
    !app.messages.is_empty()
        || (app.agent.mode.is_agent()
            && (!app.agent.tools.is_empty()
                || !app.agent.subagents.is_empty()
                || !app.agent.diffs.is_empty()))
}

pub(crate) fn sync_cache(app: &mut App, width: usize) {
    bind_theme(app.theme());
    refresh_cache(app, width);
}

pub(crate) fn search_match_lines(app: &App, query: &str) -> Vec<usize> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let mut matches: Vec<usize> = app
        .cache_lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line_matches_search(line, query))
        .map(|(idx, _)| idx)
        .collect();
    if app.cache_width > 0 {
        let base = app.cache_lines.len();
        let pending = pending_lines(app, app.cache_width);
        for (idx, line) in pending.lines.iter().enumerate() {
            if line_matches_search(line, query) {
                matches.push(base + idx);
            }
        }
    }
    matches
}

const HELP_KEYS: [(&str, &str); 22] = [
    (
        "enter",
        "send a message or queue it while a response is streaming",
    ),
    (
        "/agent",
        "enter Agent mode (/build or /plan; /chat returns)",
    ),
    ("/permissions", "set Agent policy (strict | ask | auto)"),
    ("y / a / n", "approve once, always, or deny tool permission"),
    (
        "left arrow",
        "open recent conversations when the input is empty or the cursor is at the start of the line",
    ),
    ("ctrl+o", "visual session manager"),
    ("ctrl+p", "action palette"),
    ("f2", "API usage and costs (/cost)"),
    ("ctrl+f", "search the conversation"),
    ("ctrl+y", "copy the response to the clipboard"),
    ("ctrl+t", "show or hide reasoning"),
    ("shift+enter", "insert a newline"),
    ("ctrl+a", "select all text in the input"),
    ("ctrl+x", "cut the selected text in the input"),
    ("/undo", "undo the last turn and restore the prompt"),
    ("/copy", "copy the response (or /copy code)"),
    (
        "esc",
        "clear selection, stop generation, clear input, or return to the bottom",
    ),
    ("ctrl+end", "return to the bottom of the transcript"),
    ("ctrl+z", "undo the last change in the input"),
    (
        "up",
        "reuse the last prompt as an edit, without removing the conversation",
    ),
    ("ctrl+r", "regenerate the last response"),
    ("⧉", "click the icon on a response or code block to copy it"),
];

pub fn draw(frame: &mut Frame, app: &mut App) {
    let theme = app.theme();
    bind_theme(theme);
    let area = frame.area();
    fill(frame, area, theme.bg);
    if area.width < 40 || area.height < 14 {
        draw_guard(frame, area);
        return;
    }

    let text_width = (area.width as usize).saturating_sub(6).max(1);
    app.input_width = text_width;
    let input = text::layout_input(&app.input, app.cursor, text_width);
    let suggestions = app.suggestions();
    if app.sug_i >= suggestions.len() {
        app.sug_i = 0;
    }
    let extra = (area.height as usize).saturating_sub(9);
    let max_input_rows = extra.saturating_add(1).clamp(1, 12);
    let mut input_rows = input.lines.len().clamp(1, max_input_rows);
    input_rows = input_rows.min(extra + 1).max(1);
    let avail = extra.saturating_sub(input_rows - 1);
    let command_list = !has_transcript_content(app) && !suggestions.is_empty();
    let mut sug_n = if app.help || command_list {
        0
    } else {
        suggestions.len().min(4).min(avail)
    };
    if !app.help && suggestions.len() > sug_n && sug_n > 1 && sug_n + 1 > avail {
        sug_n -= 1;
    }
    let more = usize::from(!app.help && suggestions.len() > sug_n && sug_n > 0 && sug_n < avail);
    let attachments = app.cached_attached_labels();
    let attach_row = usize::from(!attachments.is_empty() && avail > sug_n + more);
    let max_input_scroll = input.lines.len().saturating_sub(input_rows);
    if app.input_view_scroll > max_input_scroll {
        app.input_view_scroll = max_input_scroll;
    }
    app.input_view_rows = input_rows;
    let input_scroll = app.input_view_scroll;
    let bottom = (sug_n + more + attach_row + input_rows + 3) as u16;

    let rows = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(3),
        Constraint::Length(bottom),
    ])
    .split(area);

    app.list_hits.clear();
    app.chrome_hits.clear();
    app.queue_hits.clear();
    app.edit_hits.clear();
    app.fold_hits.clear();
    app.fold_keys.clear();
    app.url_hits.clear();
    app.modal_rect = Rect::default();
    draw_header(frame, rows[0], app);
    draw_transcript(frame, rows[1], app);
    draw_dock(
        frame,
        rows[2],
        app,
        &input,
        DockState {
            suggestions: &suggestions,
            sug_n,
            more: more == 1,
            attachments: if attach_row == 1 { &attachments } else { &[] },
            input_rows,
            input_scroll,
        },
    );
    if app.modal_open() {
        dim_backdrop(frame, area, theme.bg);
    }
    let mut drew_overlay = false;
    if app.help {
        draw_help(frame, area, app);
        drew_overlay = true;
    }
    if app.palette_open {
        draw_palette(frame, area, app);
        drew_overlay = true;
    }
    if app.session_picker_open {
        draw_session_picker(frame, area, app);
        drew_overlay = true;
    }
    if app.stats_open {
        draw_stats(frame, area, app);
        drew_overlay = true;
    }
    if app.choice_menu.is_some() {
        draw_choice_menu(frame, area, app);
        drew_overlay = true;
    }
    if app.setup_open {
        draw_setup(frame, area, app);
        drew_overlay = true;
    }
    if let Some(ref req) = app.agent.active_question {
        if drew_overlay {
            dim_backdrop(frame, area, theme.bg);
        }
        app.modal_rect = crate::ui::agent_overlays::draw_question_modal(
            frame,
            area,
            req,
            &app.agent.question_state,
            &theme,
        );
        drew_overlay = true;
    }
    if let Some(req) = app.agent.pending_permissions.front() {
        if drew_overlay {
            dim_backdrop(frame, area, theme.bg);
        }
        app.modal_rect = crate::ui::agent_overlays::draw_permission_modal(
            frame,
            area,
            req,
            0,
            app.agent.pending_permissions.len(),
            &theme,
        );
    }
    cache_screen(frame, app);
    cache_url_hits(app);
    paint_selection(frame, app);
    draw_quit_hint(frame, area, app);
}

pub fn draw_with_color_mode(frame: &mut Frame, app: &mut App, mode: ColorMode) {
    draw(frame, app);
    let area = frame.area();
    quantize_buffer(frame, area, mode);
}

fn flash_copy_icon(line: &mut Line<'static>) {
    for span in &mut line.spans {
        if span.content.as_ref() == CODE_COPY_ICON {
            span.content = CODE_COPY_DONE.into();
            span.style = span.style.fg(paint().green);
        }
    }
}

fn copy_icon_columns(line: &Line, origin_x: u16) -> Option<(u16, u16)> {
    let mut col = 0u16;
    for span in &line.spans {
        let text = span.content.as_ref();
        let width = display_width(text) as u16;
        if text.contains(CODE_COPY_ICON) || text.contains(CODE_COPY_DONE) {
            let start = origin_x.saturating_add(col.saturating_sub(1));
            let end = origin_x.saturating_add(col.saturating_add(width));
            return Some((start, end));
        }
        col = col.saturating_add(width);
    }
    None
}

fn draw_quit_hint(frame: &mut Frame, area: Rect, app: &App) {
    if !app.quit_confirm_active() {
        return;
    }
    let theme = app.theme();
    let text = " Ctrl+C again to quit ";
    let width = (display_width(text) as u16)
        .min(area.width.saturating_sub(2))
        .max(1);
    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area.y + area.height.saturating_sub(2);
    let rect = Rect::new(x, y, width, 1);
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            clip(text, width as usize),
            Style::default()
                .fg(theme.bg)
                .bg(theme.yellow)
                .add_modifier(Modifier::BOLD),
        ))),
        rect,
    );
}

fn cache_url_hits(app: &mut App) {
    for (row, line) in app.screen_text.iter().enumerate() {
        for (start, end, url) in crate::text::url_spans(line) {
            app.url_hits.push(crate::app::UrlHit {
                row: row as u16,
                col_start: start as u16,
                col_end: end as u16,
                url,
            });
        }
    }
}

fn cache_screen(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    let buffer = frame.buffer_mut();
    app.screen_text.clear();
    app.screen_text
        .resize(area.y.saturating_add(area.height) as usize, String::new());
    for y in area.top()..area.bottom() {
        let mut line = String::new();
        let mut skip = 0usize;
        for col in area.left()..area.right() {
            let symbol = buffer[(col, y)].symbol().to_string();
            if skip > 0 {
                skip -= 1;
                continue;
            }
            skip = display_width(&symbol).saturating_sub(1);
            line.push_str(&symbol);
        }
        app.screen_text[y as usize] = line;
    }
}

fn selection_ends(a: (u16, u16), b: (u16, u16)) -> ((u16, u16), (u16, u16)) {
    if (a.1, a.0) <= (b.1, b.0) {
        (a, b)
    } else {
        (b, a)
    }
}

fn cell_in_selection(x: u16, y: u16, start: (u16, u16), end: (u16, u16)) -> bool {
    if y < start.1 || y > end.1 {
        return false;
    }
    if start.1 == end.1 {
        return x >= start.0 && x <= end.0;
    }
    if y == start.1 {
        return x >= start.0;
    }
    if y == end.1 {
        return x <= end.0;
    }
    true
}

fn paint_selection(frame: &mut Frame, app: &mut App) {
    let Some(anchor) = app.select_anchor else {
        return;
    };
    let Some(end) = app.select_end else {
        return;
    };
    if !app.selecting && !app.selection_dragged {
        return;
    }
    let (start, stop) = selection_ends(anchor, end);
    let area = frame.area();
    let buffer = frame.buffer_mut();
    let mut copied = String::new();
    for y in start.1..=stop.1 {
        if y < area.y || y >= area.y.saturating_add(area.height) {
            continue;
        }
        let mut line = String::new();
        let mut skip = 0usize;
        for col in area.left()..area.right() {
            let selected = cell_in_selection(col, y, start, stop);
            let cell = &buffer[(col, y)];
            let symbol = cell.symbol().to_string();
            let fg = cell.fg;
            let bg = cell.bg;
            let modifier = cell.modifier;
            if selected {
                buffer[(col, y)].set_style(
                    Style::default()
                        .fg(fg)
                        .bg(bg)
                        .add_modifier(modifier)
                        .add_modifier(Modifier::REVERSED),
                );
            }
            if skip > 0 {
                skip -= 1;
                continue;
            }
            skip = display_width(&symbol).saturating_sub(1);
            if selected {
                line.push_str(&symbol);
            }
        }
        if !copied.is_empty() {
            copied.push('\n');
        }
        copied.push_str(line.trim_end());
    }
    if app.selection_copy {
        app.selection_copy = false;
        let text = copied.trim_end().to_string();
        if !text.is_empty() {
            app.pending_clipboard = Some(text);
        }
    }
}

fn draw_guard(frame: &mut Frame, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = (area.width as usize).saturating_sub(2).max(1);
    let mut rows = text::wrap_words("Enlarge the window to use Tender.", width);
    let max_rows = area.height as usize;
    if rows.len() > max_rows {
        rows.truncate(max_rows);
    }
    let top = area.y + area.height.saturating_sub(rows.len() as u16) / 2;
    let bottom = area.y.saturating_add(area.height);
    for (index, row) in rows.iter().enumerate() {
        let y = top.saturating_add(index as u16);
        if y < area.y || y >= bottom {
            continue;
        }
        let text_w = display_width(row) as u16;
        let mut rect_w = text_w.max(1).min(area.width);
        let x = area.x + area.width.saturating_sub(rect_w) / 2;
        let room = area.x.saturating_add(area.width).saturating_sub(x);
        rect_w = rect_w.min(room);
        if rect_w == 0 || x < area.x {
            continue;
        }
        let shown = if text_w > rect_w {
            clip(row, rect_w as usize)
        } else {
            row.clone()
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                shown,
                Style::default().fg(paint().muted),
            ))),
            Rect::new(x, y, rect_w, 1),
        );
    }
}

fn push_chrome(app: &mut App, row: u16, x: u16, width: usize, kind: crate::app::ClickKind) {
    if width == 0 {
        return;
    }
    app.chrome_hits.push(crate::app::ClickHit {
        row,
        x,
        width: width as u16,
        kind,
        index: 0,
    });
}

fn add_chrome_span(
    app: &mut App,
    spans: &mut Vec<Span<'static>>,
    x: &mut u16,
    row: u16,
    text: String,
    style: Style,
    kind: Option<crate::app::ClickKind>,
) {
    let w = display_width(&text);
    if let Some(kind) = kind {
        push_chrome(app, row, *x, w, kind);
    }
    spans.push(Span::styled(text, style));
    *x = x.saturating_add(w as u16);
}

fn draw_header(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme();
    fill(frame, area, theme.surface);
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).split(area);
    draw_header_brand(frame, rows[0], app);
    if area.height > 1 {
        draw_header_meta(frame, rows[1], app);
    }
}

fn draw_header_brand(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme();
    let width = area.width as usize;
    let is_agent = app.agent.mode.is_agent();
    let (dot_color, status) = if is_agent {
        match &app.agent.status {
            crate::harness::types::HarnessStatus::Starting => (theme.yellow, "agent starting…"),
            crate::harness::types::HarnessStatus::Ready { .. } => (theme.green, "agent ready"),
            crate::harness::types::HarnessStatus::Busy => (theme.yellow, "agent running…"),
            crate::harness::types::HarnessStatus::Compacting => (theme.yellow, "agent compacting…"),
            crate::harness::types::HarnessStatus::Error(_) => (theme.red, "harness error"),
            crate::harness::types::HarnessStatus::Stopped => (theme.muted, "agent stopped"),
        }
    } else if app.streaming {
        (theme.yellow, "generating…")
    } else if app.booting {
        (theme.muted, "connecting…")
    } else {
        (theme.green, "ready")
    };
    let (badge_text, badge_fg) = if width >= 56 {
        (
            format!(" [{}] ", app.agent.mode.badge()),
            match app.agent.mode {
                crate::harness::types::AgentMode::Chat => theme.muted,
                crate::harness::types::AgentMode::Build => theme.green,
                crate::harness::types::AgentMode::Plan => theme.yellow,
            },
        )
    } else {
        let short = match app.agent.mode {
            crate::harness::types::AgentMode::Chat => "[CHAT]",
            crate::harness::types::AgentMode::Build => "[BUILD]",
            crate::harness::types::AgentMode::Plan => "[PLAN]",
        };
        (
            format!(" {short} "),
            match app.agent.mode {
                crate::harness::types::AgentMode::Chat => theme.muted,
                crate::harness::types::AgentMode::Build => theme.green,
                crate::harness::types::AgentMode::Plan => theme.yellow,
            },
        )
    };
    let effort = format!(" {} ", app.effort);
    let right_w = display_width(&effort) + 2;
    let max_left = width.saturating_sub(right_w);
    let brand_base_w = 2 + 1 + display_width(" Tender") + display_width(&badge_text);
    let avail_after_badge = max_left.saturating_sub(brand_base_w);
    let model = if app.booting && !is_agent {
        "…".to_string()
    } else {
        let model_cap = avail_after_badge
            .saturating_sub(2)
            .min((width / 3).max(8))
            .max(4);
        clip(&app.model, model_cap)
    };
    let model_badge = format!(" {model} ");
    let avail_for_status = avail_after_badge.saturating_sub(display_width(&model_badge));
    let status_text = if avail_for_status >= 6 {
        format!("  {}", clip(status, avail_for_status.saturating_sub(2)))
    } else {
        String::new()
    };
    let mut x = area.x;
    let mut spans = Vec::new();
    add_chrome_span(
        app,
        &mut spans,
        &mut x,
        area.y,
        "  ".to_string(),
        Style::default().bg(theme.surface),
        None,
    );
    add_chrome_span(
        app,
        &mut spans,
        &mut x,
        area.y,
        "●".to_string(),
        Style::default().fg(dot_color).bg(theme.surface),
        None,
    );
    add_chrome_span(
        app,
        &mut spans,
        &mut x,
        area.y,
        " Tender".to_string(),
        Style::default()
            .fg(theme.fg)
            .bg(theme.surface)
            .add_modifier(Modifier::BOLD),
        None,
    );
    add_chrome_span(
        app,
        &mut spans,
        &mut x,
        area.y,
        badge_text,
        Style::default()
            .fg(badge_fg)
            .bg(theme.surface)
            .add_modifier(Modifier::BOLD),
        None,
    );
    add_chrome_span(
        app,
        &mut spans,
        &mut x,
        area.y,
        model_badge,
        Style::default()
            .fg(theme.cyan)
            .bg(theme.surface_hi)
            .add_modifier(Modifier::BOLD),
        Some(crate::app::ClickKind::HeaderModel),
    );
    if !status_text.is_empty() {
        add_chrome_span(
            app,
            &mut spans,
            &mut x,
            area.y,
            status_text,
            Style::default().fg(theme.muted).bg(theme.surface),
            None,
        );
    }
    let used = (x.saturating_sub(area.x) as usize) + right_w;
    let gap = width.saturating_sub(used);
    add_chrome_span(
        app,
        &mut spans,
        &mut x,
        area.y,
        " ".repeat(gap),
        Style::default().bg(theme.surface),
        None,
    );
    add_chrome_span(
        app,
        &mut spans,
        &mut x,
        area.y,
        effort,
        Style::default()
            .fg(theme.yellow)
            .bg(theme.surface_hi)
            .add_modifier(Modifier::BOLD),
        Some(crate::app::ClickKind::HeaderEffort),
    );
    add_chrome_span(
        app,
        &mut spans,
        &mut x,
        area.y,
        "  ".to_string(),
        Style::default().bg(theme.surface),
        None,
    );
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_header_meta(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme();
    let width = area.width as usize;
    if app.booting {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "  connecting to model…",
                Style::default().fg(theme.muted).bg(theme.surface),
            )))
            .style(Style::default().bg(theme.surface)),
            area,
        );
        return;
    }
    let theme_name = app.theme_id.display_name();
    let right = format!(" {theme_name} ");
    let right_w = display_width(&right);
    let right_pad = 2usize;
    let left_budget = width.saturating_sub(right_w + right_pad + 1);
    let prefix_label = if width >= 56 { "  context " } else { "  " };
    let ws_name = app
        .workspace
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| app.workspace.to_string_lossy().into_owned());
    let ws_badge = format!(" {}/ ", clip(&ws_name, 22));
    let ws_w = display_width(&ws_badge);
    let mut spans = if app.agent.mode.is_agent() {
        let mut gauge = app.agent.gauge;
        if gauge.window_tokens == 0 {
            gauge.window_tokens = crate::app::model_context_limit(&app.model);
        }
        let pct = gauge.percent();
        let line = crate::ui::agent::render_context_gauge(gauge, app.agent.compacting, &theme);
        let tail_w: usize = line
            .spans
            .iter()
            .map(|s| display_width(s.content.as_ref()))
            .sum();
        let prefix_w = display_width(prefix_label);
        let bar_room = left_budget.saturating_sub(prefix_w + tail_w + 2);
        let bar_w = if bar_room >= 4 {
            18usize.min(width / 5).min(bar_room).max(4)
        } else {
            0
        };
        let mut s = vec![Span::styled(
            prefix_label,
            Style::default().fg(theme.muted).bg(theme.surface),
        )];
        if bar_w > 0 {
            let (bar_fg, bar_bg, bar_color) = meter_parts(pct, bar_w, theme);
            s.push(Span::styled(
                bar_fg,
                Style::default().fg(bar_color).bg(theme.surface),
            ));
            s.push(Span::styled(
                bar_bg,
                Style::default().fg(theme.line).bg(theme.surface),
            ));
            s.push(Span::styled("  ", Style::default().bg(theme.surface)));
        }
        for mut span in line.spans {
            span.style = span.style.bg(theme.surface);
            s.push(span);
        }
        s
    } else {
        let last_tokens = app
            .messages
            .iter()
            .rev()
            .find_map(|message| message.tokens_in)
            .unwrap_or(0);
        let limit = crate::app::model_context_limit(&app.model);
        let pct = ((last_tokens as f32 / limit as f32) * 100.0).clamp(0.0, 100.0) as u32;
        let tail = format!(
            "{pct:>3}%  {} / {}",
            crate::app::format_tokens(last_tokens),
            crate::app::format_tokens(limit)
        );
        let prefix_w = display_width(prefix_label);
        let tail_w = display_width(&tail);
        let bar_room = left_budget.saturating_sub(prefix_w + tail_w + 2);
        let bar_w = if bar_room >= 4 {
            18usize.min(width / 5).min(bar_room).max(4)
        } else {
            0
        };
        let mut s = vec![Span::styled(
            prefix_label,
            Style::default().fg(theme.muted).bg(theme.surface),
        )];
        if bar_w > 0 {
            let (bar_fg, bar_bg, bar_color) = meter_parts(pct, bar_w, theme);
            s.push(Span::styled(
                bar_fg,
                Style::default().fg(bar_color).bg(theme.surface),
            ));
            s.push(Span::styled(
                bar_bg,
                Style::default().fg(theme.line).bg(theme.surface),
            ));
            s.push(Span::styled("  ", Style::default().bg(theme.surface)));
        }
        s.push(Span::styled(
            tail,
            Style::default().fg(theme.muted).bg(theme.surface),
        ));
        s
    };
    let left_used: usize = spans
        .iter()
        .map(|s| display_width(s.content.as_ref()))
        .sum();
    let show_ws = width >= left_used + ws_w + 1 + right_w + right_pad + 2;
    let used = left_used + right_w + right_pad + if show_ws { ws_w + 1 } else { 0 };
    let gap = width.saturating_sub(used);
    spans.push(Span::styled(
        " ".repeat(gap),
        Style::default().bg(theme.surface),
    ));
    let mut cursor_x = left_used + gap;
    if show_ws {
        let ws_x = area.x.saturating_add(cursor_x as u16);
        push_chrome(
            app,
            area.y,
            ws_x,
            ws_w,
            crate::app::ClickKind::HeaderWorkspace,
        );
        spans.push(Span::styled(
            ws_badge,
            Style::default().fg(theme.muted).bg(theme.surface_hi),
        ));
        spans.push(Span::styled(" ", Style::default().bg(theme.surface)));
        cursor_x += ws_w + 1;
    }
    let theme_x = area.x.saturating_add(cursor_x as u16);
    push_chrome(
        app,
        area.y,
        theme_x,
        right_w,
        crate::app::ClickKind::HeaderTheme,
    );
    spans.push(Span::styled(
        right,
        Style::default().fg(theme.fg).bg(theme.surface_hi),
    ));
    spans.push(Span::styled("  ", Style::default().bg(theme.surface)));
    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(theme.surface)),
        area,
    );
}

fn draw_transcript(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme();
    fill(frame, area, theme.bg);
    if !has_transcript_content(app) {
        app.code_hits.clear();
        app.url_hits.clear();
        app.scroll_bar = Rect::default();
        app.scroll_total = 0;
        app.jump_bottom = Rect::default();
        app.queue_hits.clear();
        app.edit_hits.clear();
        app.fold_hits.clear();
        app.fold_keys.clear();
        let suggestions = app.suggestions();
        if suggestions.is_empty() {
            draw_welcome(frame, area, app);
        } else {
            draw_command_list(frame, area, app, &suggestions);
        }
        draw_toast_stack(frame, area, app);
        app.view_rows = area.height as usize;
        return;
    }
    let content_area = Rect {
        width: area.width.saturating_sub(1),
        ..area
    };
    let text_width = (area.width as usize).saturating_sub(4).max(8);
    refresh_cache(app, text_width);
    compensate_stream_fold_scroll(app, text_width);
    let Rendered {
        lines: dynamic,
        code_blocks: pending_blocks,
        links: pending_links,
        queue: pending_queue,
        folds: pending_folds,
        ..
    } = pending_lines(app, text_width);
    let static_len = app.cache_lines.len();
    let total = static_len + dynamic.len();
    let view = area.height as usize;
    let max_scroll = total.saturating_sub(view);
    if app.stick || app.scroll == usize::MAX {
        app.scroll = max_scroll;
    }
    if app.scroll > max_scroll {
        app.scroll = max_scroll;
    }
    if app.scroll >= max_scroll {
        app.stick = true;
        app.notify_ready = false;
    }
    app.view_rows = view;
    let end = (app.scroll + view).min(total);
    let mut visible: Vec<Line<'static>> = Vec::with_capacity(view);
    let search_q = app.search_query.trim().to_lowercase();
    for index in app.scroll..end {
        let mut line = if index < static_len {
            app.cache_lines[index].clone()
        } else {
            dynamic[index - static_len].clone()
        };
        if app.search_open && !search_q.is_empty() {
            line = Line::from(apply_search_highlight(line.spans, &search_q));
        }
        visible.push(line);
    }
    let flashing = app.copy_flash_active();
    let copied = app.copied_code().map(str::to_string);
    app.code_hits.clear();
    for (vis_i, line) in visible.iter_mut().enumerate() {
        let index = app.scroll + vis_i;
        let content = app
            .cache_code_blocks
            .iter()
            .find(|(line_idx, _)| *line_idx == index)
            .map(|(_, body)| body.clone())
            .or_else(|| {
                pending_blocks
                    .iter()
                    .find(|(line_idx, _)| static_len + *line_idx == index)
                    .map(|(_, body)| body.clone())
            });
        let Some(content) = content else {
            continue;
        };
        if flashing && copied.as_deref() == Some(content.as_str()) {
            flash_copy_icon(line);
        }
        if let Some((col_start, col_end)) = copy_icon_columns(line, content_area.x) {
            app.code_hits.push(crate::app::CodeHit {
                row: content_area.y + vis_i as u16,
                col_start,
                col_end,
                content,
            });
        }
    }
    for (vis_i, _) in visible.iter().enumerate() {
        let index = app.scroll + vis_i;
        let row = content_area.y + vis_i as u16;
        let from_cache = app
            .cache_links
            .iter()
            .filter(|(line_idx, _, _, _)| *line_idx == index);
        let from_pending = pending_links
            .iter()
            .filter(|(line_idx, _, _, _)| static_len + *line_idx == index);
        for (_, start, end, url) in from_cache.chain(from_pending) {
            app.url_hits.push(crate::app::UrlHit {
                row,
                col_start: content_area.x.saturating_add(*start),
                col_end: content_area.x.saturating_add(*end),
                url: url.clone(),
            });
        }
    }
    let visible_end = app.scroll + visible.len();
    frame.render_widget(
        Paragraph::new(visible).style(Style::default().bg(theme.bg).fg(theme.fg)),
        content_area,
    );
    app.scroll_bar = Rect::new(
        area.x + area.width.saturating_sub(1),
        area.y,
        1,
        area.height,
    );
    app.scroll_total = total;
    draw_bar(frame, area, app.scroll, total, view, true, paint().bg);

    app.fold_hits.clear();
    app.fold_keys.clear();
    let all_folds = app.cache_folds.iter().copied().chain(
        pending_folds
            .iter()
            .map(|&(line_idx, key)| (static_len + line_idx, key)),
    );
    for (line_idx, key) in all_folds {
        if line_idx >= app.scroll && line_idx < visible_end {
            let vis = line_idx - app.scroll;
            let index = app.fold_keys.len();
            app.fold_keys.push(key);
            app.fold_hits.push(crate::app::ClickHit {
                row: content_area.y + vis as u16,
                x: content_area.x,
                width: content_area.width,
                kind: crate::app::ClickKind::Fold,
                index,
            });
        }
    }

    app.queue_hits.clear();
    let all_queue =
        app.cache_queue
            .iter()
            .copied()
            .chain(pending_queue.iter().map(|&(q_start, q_end, msg_index)| {
                (static_len + q_start, static_len + q_end, msg_index)
            }));
    for (q_start, q_end, msg_index) in all_queue {
        for line_idx in q_start..q_end {
            if line_idx >= app.scroll && line_idx < visible_end {
                let vis = line_idx - app.scroll;
                app.queue_hits.push(crate::app::ClickHit {
                    row: content_area.y + vis as u16,
                    x: content_area.x,
                    width: content_area.width,
                    kind: crate::app::ClickKind::Queue,
                    index: msg_index,
                });
            }
        }
    }

    app.edit_hits.clear();
    for (line_idx, col, w, msg_index) in &app.cache_edits {
        if *line_idx >= app.scroll && *line_idx < visible_end {
            let vis = line_idx - app.scroll;
            app.edit_hits.push(crate::app::ClickHit {
                row: content_area.y + vis as u16,
                x: content_area.x.saturating_add(*col),
                width: *w,
                kind: crate::app::ClickKind::EditMessage,
                index: *msg_index,
            });
        }
    }

    draw_toast_stack(frame, area, app);

    app.jump_bottom = Rect::default();
    if !app.stick && total > view {
        let lines_below = total.saturating_sub(app.scroll + view);
        if lines_below > 0 {
            let count_str = plural(lines_below, "line", "lines");
            let pill_text = if app.notify_ready {
                format!(" ▼ {count_str} · response ready ")
            } else {
                format!(" ▼ {count_str} · jump to bottom ")
            };
            let pill_w = (display_width(&pill_text) as u16 + 2).min(area.width.saturating_sub(2));
            let pill_x = area.x + area.width.saturating_sub(pill_w + 3);
            let pill_y = area.y + area.height.saturating_sub(2);
            let pill_rect = Rect::new(pill_x, pill_y, pill_w, 1);
            app.jump_bottom = pill_rect;
            frame.render_widget(Clear, pill_rect);
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled("▎", Style::default().fg(theme.cyan).bg(theme.surface_hi)),
                    Span::styled(
                        clip(&pill_text, pill_w.saturating_sub(2) as usize),
                        Style::default()
                            .fg(theme.fg)
                            .bg(theme.surface_hi)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(" ", Style::default().bg(theme.surface_hi)),
                ])),
                pill_rect,
            );
        }
    }
}

fn stable_message_count(messages: &[Message]) -> usize {
    messages
        .iter()
        .rposition(|message| message.kind == Kind::Assistant && message.pending)
        .unwrap_or(messages.len())
}

fn pending_assistant_index(messages: &[Message]) -> Option<usize> {
    messages
        .iter()
        .rposition(|message| message.kind == Kind::Assistant && message.pending)
}

/// Fences that should render collapsed. A pending assistant keeps its last fence
/// open, because that block is still growing.
fn folded_code_fences(
    message: &Message,
    msg_index: usize,
    expanded: &HashSet<(usize, usize)>,
    keep_tail_open: bool,
) -> Vec<usize> {
    if message.kind != Kind::Assistant {
        return Vec::new();
    }
    let sizes = fence_sizes(&message.body);
    let open_tail = keep_tail_open.then(|| sizes.len().checked_sub(1)).flatten();
    sizes
        .iter()
        .enumerate()
        .filter(|(index, n)| {
            **n > FOLD_CODE_LINES
                && !expanded.contains(&(msg_index, *index))
                && Some(*index) != open_tail
        })
        .map(|(index, _)| index)
        .collect()
}

thread_local! {
    static CACHE_MSG_STARTS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    static STREAM_PENDING: RefCell<Option<(String, usize)>> = const { RefCell::new(None) };
}

fn line_plain(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

fn render_message_lines(
    app: &App,
    msg_index: usize,
    width: usize,
    keep_tail_open: bool,
) -> Vec<Line<'static>> {
    let Some(message) = app.messages.get(msg_index) else {
        return Vec::new();
    };
    let folded = folded_code_fences(message, msg_index, &app.expanded_code, keep_tail_open);
    let mut out = Rendered::default();
    let ctx = MsgRenderCtx::from_app(app);
    push_message(&mut out, msg_index, message, width, false, &folded, &ctx);
    out.lines
}

/// Lines that keep their index when the growing tail fence collapses.
fn preserved_prefix(open: &[Line<'_>], closed: &[Line<'_>]) -> usize {
    let mut i = 0;
    while i < open.len() && i < closed.len() && line_plain(&open[i]) == line_plain(&closed[i]) {
        i += 1;
    }
    if i < open.len() && i < closed.len() {
        let after = i + 1;
        let mut k = 0;
        while after + k < open.len()
            && after + k < closed.len()
            && line_plain(&open[after + k]) == line_plain(&closed[after + k])
        {
            k += 1;
        }
        if k > 0 {
            return after + k;
        }
    }
    i
}

fn shrink_scroll_for_folded_tail(app: &mut App, width: usize, msg_index: usize) {
    let finished = matches!(
        app.messages.get(msg_index),
        Some(message) if message.kind == Kind::Assistant && !message.pending
    );
    if !finished {
        return;
    }
    let open = render_message_lines(app, msg_index, width, true);
    let closed = render_message_lines(app, msg_index, width, false);
    let delta = open.len().saturating_sub(closed.len());
    if delta == 0 {
        return;
    }
    let start = CACHE_MSG_STARTS.with(|slot| slot.borrow().get(msg_index).copied());
    let Some(start) = start else {
        app.scroll = app.scroll.saturating_sub(delta);
        return;
    };
    let cut = start + preserved_prefix(&open, &closed);
    if app.scroll > cut {
        let above = delta.min(app.scroll - cut);
        app.scroll -= above;
    }
}

fn compensate_stream_fold_scroll(app: &mut App, width: usize) {
    let current = pending_assistant_index(&app.messages);
    let prev = STREAM_PENDING.with(|slot| slot.borrow().clone());
    let conv = app.conv.id.clone();
    if let Some((prev_conv, prev_idx)) = prev {
        if prev_conv == conv && current != Some(prev_idx) && !app.stick && app.scroll != usize::MAX
        {
            shrink_scroll_for_folded_tail(app, width, prev_idx);
        }
    }
    STREAM_PENDING.with(|slot| {
        *slot.borrow_mut() = current.map(|idx| (conv, idx));
    });
}

struct MsgRenderCtx<'a> {
    show_reasoning: bool,
    theme: Theme,
    expanded_tools: &'a HashSet<(usize, usize)>,
    expanded_diffs: &'a HashSet<(usize, usize)>,
}

impl<'a> MsgRenderCtx<'a> {
    fn from_app(app: &'a App) -> Self {
        Self {
            show_reasoning: app.show_reasoning,
            theme: app.theme(),
            expanded_tools: &app.expanded_tools,
            expanded_diffs: &app.expanded_diffs,
        }
    }
}

fn refresh_cache(app: &mut App, width: usize) {
    let stable = stable_message_count(&app.messages);
    if app.cache_width == width
        && app.cache_reasoning == app.show_reasoning
        && app.cache_theme == app.theme_id
        && app.cache_stable == stable
        && !app.cache_lines.is_empty()
    {
        return;
    }
    let mut out = Rendered {
        lines: vec![Line::from("")],
        ..Rendered::default()
    };
    let mut queue = Vec::new();
    let mut folds = Vec::new();
    let mut edits = Vec::new();
    let mut msg_starts = Vec::new();
    {
        let ctx = MsgRenderCtx::from_app(app);
        for (msg_index, message) in app.messages[..stable].iter().enumerate() {
            let sizes = if message.kind == Kind::Assistant {
                fence_sizes(&message.body)
            } else {
                Vec::new()
            };
            let folded = folded_code_fences(message, msg_index, &app.expanded_code, false);
            let start = out.lines.len();
            msg_starts.push(start);
            let code_at = out.code_blocks.len();
            let bar_at = out.code_fold_bars.len();
            let fold_at = out.folds.len();
            push_message(&mut out, msg_index, message, width, false, &folded, &ctx);
            if message.kind == Kind::User {
                if let Some(role_line) = out.lines.get(start) {
                    if let Some(last_span) = role_line.spans.last() {
                        if last_span.content.as_ref() == "✎ edit" {
                            let col: usize = role_line.spans[..role_line.spans.len() - 1]
                                .iter()
                                .map(|s| display_width(s.content.as_ref()))
                                .sum();
                            edits.push((
                                start,
                                col as u16,
                                display_width("✎ edit") as u16,
                                msg_index,
                            ));
                        }
                    }
                }
            }
            let copy_offset = usize::from(
                message.kind == Kind::Assistant
                    && !message.pending
                    && !message.body.trim().is_empty(),
            );
            for (fence, (line_idx, _)) in out
                .code_blocks
                .get(code_at + copy_offset..)
                .into_iter()
                .flatten()
                .enumerate()
            {
                if sizes.get(fence).copied().unwrap_or(0) > FOLD_CODE_LINES {
                    folds.push((*line_idx, FoldKey::Code(msg_index, fence)));
                }
            }
            for &(bar_line, fence) in out.code_fold_bars.get(bar_at..).into_iter().flatten() {
                folds.push((bar_line, FoldKey::Code(msg_index, fence)));
            }
            for &(fold_line, key) in out.folds.get(fold_at..).into_iter().flatten() {
                folds.push((fold_line, key));
            }
            if message.kind == Kind::Queued {
                queue.push((start, out.lines.len(), msg_index));
            }
        }
    }
    CACHE_MSG_STARTS.with(|slot| *slot.borrow_mut() = msg_starts);
    app.cache_lines = out.lines;
    app.cache_code_blocks = out.code_blocks;
    app.cache_links = out.links;
    app.cache_queue = queue;
    app.cache_edits = edits;
    app.cache_folds = folds;
    app.cache_width = width;
    app.cache_reasoning = app.show_reasoning;
    app.cache_theme = app.theme_id;
    app.cache_stable = stable;
}

fn pending_lines(app: &App, width: usize) -> Rendered {
    let mut out = Rendered::default();
    let stable = stable_message_count(&app.messages);
    let ctx = MsgRenderCtx::from_app(app);
    for (offset, message) in app.messages[stable..].iter().enumerate() {
        let msg_index = stable + offset;
        let start = out.lines.len();
        let animate = message.kind == Kind::Assistant && message.pending;
        let folded = folded_code_fences(message, msg_index, &app.expanded_code, animate);
        push_message(&mut out, msg_index, message, width, animate, &folded, &ctx);
        if message.kind == Kind::Queued {
            out.queue.push((start, out.lines.len(), msg_index));
        }
    }
    let has_per_message_agent_items = app
        .messages
        .iter()
        .any(|m| !m.tools.is_empty() || !m.subagents.is_empty() || !m.diffs.is_empty());
    if app.agent.mode.is_agent() && !has_per_message_agent_items {
        let theme = &ctx.theme;
        if !app.agent.subagents.is_empty() {
            out.lines.extend(crate::ui::agent::render_subagents(
                &app.agent.subagents,
                width,
                theme,
            ));
            out.lines.push(Line::from(""));
        }
        for (idx, tool) in app.agent.tools.iter().enumerate() {
            let line_idx = out.lines.len();
            out.folds.push((line_idx, FoldKey::Tool(0, idx)));
            let expanded = app.expanded_tools.contains(&(0, idx));
            out.lines.extend(crate::ui::agent::render_tool_card(
                tool, expanded, width, theme,
            ));
        }
        for (idx, diff) in app.agent.diffs.iter().enumerate() {
            let line_idx = out.lines.len();
            out.folds.push((line_idx, FoldKey::Diff(0, idx)));
            let expanded = app.expanded_diffs.contains(&(0, idx));
            out.lines.extend(crate::ui::agent::render_diff_block(
                diff, expanded, width, theme,
            ));
        }
    }
    out
}

fn push_message(
    out: &mut Rendered,
    msg_index: usize,
    message: &Message,
    width: usize,
    animate: bool,
    folded_fences: &[usize],
    ctx: &MsgRenderCtx<'_>,
) {
    let Rendered {
        lines,
        code_blocks,
        links,
        folds,
        code_fold_bars,
        ..
    } = out;
    let show_reasoning = ctx.show_reasoning;
    let (label, color) = match message.kind {
        Kind::User => ("You", paint().purple),
        Kind::Assistant => (crate::APP_NAME, paint().cyan),
        Kind::Queued => ("Queued", paint().yellow),
        Kind::Note => ("Note", paint().muted),
        Kind::Error => ("Error", paint().red),
    };
    let meta = if message.kind == Kind::Queued {
        "click to cancel".to_string()
    } else {
        match (message.tokens_in, message.tokens_out, message.tokens_cached) {
            (Some(inn), Some(out), cached) => format_token_usage(inn, cached.unwrap_or(0), out),
            _ => String::new(),
        }
    };
    let meta = if message.partial {
        if meta.is_empty() {
            "interrupted".to_string()
        } else {
            format!("{meta} · interrupted")
        }
    } else {
        meta
    };
    let filled_badge = matches!(message.kind, Kind::Error | Kind::Queued);
    let copyable =
        message.kind == Kind::Assistant && !message.pending && !message.body.trim().is_empty();
    let editable = message.kind == Kind::User && !message.body.is_empty();
    let row_idx = lines.len();
    lines.push(role_row(
        label,
        color,
        filled_badge,
        &meta,
        copyable,
        editable,
    ));
    if copyable {
        code_blocks.push((row_idx, message.body.clone()));
    }
    if show_reasoning && !message.reasoning.trim().is_empty() {
        lines.push(with_subtle_rail(
            Line::from(Span::styled(
                "  reasoning",
                Style::default()
                    .fg(paint().muted)
                    .add_modifier(Modifier::BOLD | Modifier::ITALIC),
            )),
            paint().line,
        ));
        let inner = width.saturating_sub(4).max(8);
        for row in text::wrap_words(message.reasoning.trim(), inner) {
            lines.push(with_subtle_rail(
                Line::from(vec![
                    Span::raw("  "),
                    Span::styled(row, Style::default().fg(paint().muted)),
                ]),
                paint().line,
            ));
        }
        if !message.body.trim().is_empty() {
            lines.push(Line::from(""));
        }
    }
    let has_agent_cards =
        !message.subagents.is_empty() || !message.tools.is_empty() || !message.diffs.is_empty();
    if !message.subagents.is_empty() {
        lines.extend(crate::ui::agent::render_subagents(
            &message.subagents,
            width,
            &ctx.theme,
        ));
        lines.push(Line::from(""));
    }
    for (idx, tool) in message.tools.iter().enumerate() {
        let line_idx = lines.len();
        folds.push((line_idx, FoldKey::Tool(msg_index, idx)));
        let expanded = ctx.expanded_tools.contains(&(msg_index, idx));
        lines.extend(crate::ui::agent::render_tool_card(
            tool, expanded, width, &ctx.theme,
        ));
    }
    let mut body = message.body.clone();
    if !message.tools.is_empty() && !body.trim().is_empty() {
        lines.push(Line::from(""));
    }
    let pulsing =
        animate && message.pending && body.trim().is_empty() && message.reasoning.trim().is_empty();
    if pulsing {
        body = pulse();
    }
    let show_stream_cursor = animate && message.pending && blink() && !pulsing;
    let body_color = match message.kind {
        Kind::Error => paint().red,
        Kind::Note => paint().blue,
        _ => paint().fg,
    };
    let inner = width.saturating_sub(2).max(8);
    if body.is_empty() || (!message.pending && body.trim().is_empty()) {
        if message.kind == Kind::Assistant
            && !message.pending
            && !message.reasoning.trim().is_empty()
        {
            let notice = if show_reasoning {
                if message.partial {
                    Some("(stopped during reasoning — raise /max-tokens if it hit the limit)")
                } else {
                    None
                }
            } else if message.partial {
                Some("(no final answer — press Ctrl+T to inspect reasoning or raise /max-tokens)")
            } else {
                Some("(reasoning only — press Ctrl+T to inspect)")
            };
            if let Some(notice) = notice {
                let notice_style = Style::default()
                    .fg(paint().muted)
                    .add_modifier(Modifier::ITALIC);
                for row in text::wrap_words(notice, inner) {
                    lines.push(with_rail(
                        Line::from(vec![Span::raw("  "), Span::styled(row, notice_style)]),
                        color,
                    ));
                }
            }
        } else if !has_agent_cards && !show_stream_cursor {
            lines.push(with_rail(Line::from(""), color));
        }
    } else if message.kind == Kind::Assistant {
        let mut body_lines = Vec::new();
        let live_fence = if animate {
            fence_sizes(&body).len().checked_sub(1)
        } else {
            None
        };
        let (blocks, md_links, md_fold_bars) = push_markdown_folded(
            &mut body_lines,
            &body,
            inner,
            body_color,
            folded_fences,
            true,
            live_fence,
        );
        let start = lines.len();
        for line in body_lines {
            lines.push(with_rail(line, color));
        }
        for (idx, content) in blocks {
            code_blocks.push((start + idx, content));
        }
        for (idx, fence) in md_fold_bars {
            code_fold_bars.push((start + idx, fence));
        }
        for (idx, col_start, col_end, url) in md_links {
            links.push((
                start + idx,
                col_start.saturating_add(2),
                col_end.saturating_add(2),
                url,
            ));
        }
    } else if message.kind == Kind::User {
        for row in text::wrap_words(&body, inner) {
            lines.push(with_rail(
                Line::from(vec![
                    Span::raw("  "),
                    Span::styled(row, Style::default().fg(body_color)),
                ]),
                color,
            ));
        }
    } else {
        for row in text::wrap_words(&body, inner) {
            lines.push(with_rail(
                Line::from(Span::styled(row, Style::default().fg(body_color))),
                color,
            ));
        }
    }
    if show_stream_cursor {
        lines.push(with_rail(
            Line::from(Span::styled(
                "▍".to_string(),
                Style::default().fg(body_color),
            )),
            color,
        ));
    }
    if !message.diffs.is_empty() && !body.trim().is_empty() {
        lines.push(Line::from(""));
    }
    for (idx, diff) in message.diffs.iter().enumerate() {
        let line_idx = lines.len();
        folds.push((line_idx, FoldKey::Diff(msg_index, idx)));
        let expanded = ctx.expanded_diffs.contains(&(msg_index, idx));
        lines.extend(crate::ui::agent::render_diff_block(
            diff, expanded, width, &ctx.theme,
        ));
    }
    lines.push(Line::from(""));
}

fn role_row(
    label: &str,
    accent: Color,
    filled_badge: bool,
    meta: &str,
    copyable: bool,
    editable: bool,
) -> Line<'static> {
    let mut spans = if filled_badge {
        vec![Span::styled(
            format!(" {label} "),
            Style::default()
                .fg(paint().bg)
                .bg(accent)
                .add_modifier(Modifier::BOLD),
        )]
    } else {
        let label_fg = if label == "You" { paint().fg } else { accent };
        vec![
            Span::styled("▎", Style::default().fg(accent)),
            Span::raw(" "),
            Span::styled(
                label.to_string(),
                Style::default().fg(label_fg).add_modifier(Modifier::BOLD),
            ),
        ]
    };
    if !meta.is_empty() {
        spans.push(Span::styled(
            format!("  {meta}"),
            Style::default().fg(paint().muted),
        ));
    }
    if copyable {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(
            CODE_COPY_ICON,
            Style::default().fg(paint().muted),
        ));
    }
    if editable {
        spans.push(Span::raw("  "));
        spans.push(Span::styled("✎ edit", Style::default().fg(paint().muted)));
    }
    Line::from(spans)
}

fn draw_toast_stack(frame: &mut Frame, area: Rect, app: &mut App) {
    if app.search_open || app.toasts.is_empty() || area.height < 3 {
        return;
    }
    const TOAST_ROWS: u16 = 3;
    let theme = app.theme();
    let reserve = if app.stick { 1 } else { 3 };
    let max_n = ((area.height.saturating_sub(reserve)) / TOAST_ROWS).clamp(1, 3) as usize;
    let n = app.toasts.len().min(max_n);
    let start = app.toasts.len() - n;
    let total_rows = n as u16 * TOAST_ROWS;
    let y0 = area.y + area.height.saturating_sub(total_rows + reserve);
    let max_w = area.width.saturating_sub(4).clamp(20, 52);
    let card_bg = theme.surface;
    let border_style = Style::default().fg(theme.line).bg(card_bg);
    for (i, (text, _)) in app.toasts.iter().enumerate().skip(start) {
        let vis = (i - start) as u16;
        let y = y0 + vis * TOAST_ROWS;
        let inner_max = (max_w as usize).saturating_sub(8).max(6);
        let shown = clip(text, inner_max);
        let bar_w = (display_width(&shown) as u16 + 8)
            .clamp(20, max_w)
            .min(area.width.saturating_sub(2));
        let x = area.x + area.width.saturating_sub(bar_w + 2);
        let h = TOAST_ROWS.min(area.y + area.height - y);
        let rect = Rect::new(x, y, bar_w, h);
        frame.render_widget(Clear, rect);
        let inner_w = (bar_w as usize).saturating_sub(2);
        let top = Line::from(Span::styled(
            format!("╭{}╮", "─".repeat(inner_w)),
            border_style,
        ));
        let body_pad = inner_w.saturating_sub(display_width(&shown) + 6);
        let mid = Line::from(vec![
            Span::styled("│", border_style),
            Span::styled("▎ ", Style::default().fg(theme.cyan).bg(card_bg)),
            Span::styled(shown, Style::default().fg(theme.fg).bg(card_bg)),
            Span::styled(" ".repeat(body_pad + 2), Style::default().bg(card_bg)),
            Span::styled("× ", Style::default().fg(theme.muted).bg(card_bg)),
            Span::styled("│", border_style),
        ]);
        let bot = Line::from(Span::styled(
            format!("╰{}╯", "─".repeat(inner_w)),
            border_style,
        ));
        frame.render_widget(
            Paragraph::new(vec![top, mid, bot]).style(Style::default().bg(card_bg)),
            rect,
        );
        for row in 0..rect.height {
            app.chrome_hits.push(crate::app::ClickHit {
                row: y + row,
                x,
                width: bar_w,
                kind: crate::app::ClickKind::Toast,
                index: i,
            });
        }
    }
}

fn with_rail(line: Line<'static>, accent: Color) -> Line<'static> {
    let mut spans = Vec::with_capacity(line.spans.len() + 2);
    spans.push(Span::styled("▎", Style::default().fg(accent)));
    spans.push(Span::styled(" ", Style::default()));
    spans.extend(line.spans);
    Line::from(spans)
}

fn with_subtle_rail(line: Line<'static>, accent: Color) -> Line<'static> {
    let mut spans = Vec::with_capacity(line.spans.len() + 2);
    spans.push(Span::styled("│", Style::default().fg(accent)));
    spans.push(Span::styled(" ", Style::default()));
    spans.extend(line.spans);
    Line::from(spans)
}

pub(super) fn draw_bar(
    frame: &mut Frame,
    area: Rect,
    scroll: usize,
    total: usize,
    view: usize,
    enabled: bool,
    bg: Color,
) {
    if !enabled || area.width == 0 {
        return;
    }
    let x = area.x + area.width - 1;
    let thumb = text::bar_thumb(scroll, total, view.max(1));
    for row in 0..area.height {
        let (ch, color) = if total <= view {
            (" ", paint().line)
        } else if row as usize == thumb {
            ("█", paint().muted)
        } else {
            ("│", paint().line)
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                ch,
                Style::default().fg(color).bg(bg),
            ))),
            Rect::new(x, area.y + row, 1, 1),
        );
    }
}

fn fill(frame: &mut Frame, area: Rect, color: Color) {
    frame.render_widget(Block::default().style(Style::default().bg(color)), area);
}

fn line_lr(
    left: &str,
    left_style: Style,
    right: &str,
    right_style: Style,
    width: usize,
) -> Line<'static> {
    let right = clip(right, width.saturating_sub(display_width(left)));
    let gap = width.saturating_sub(display_width(left) + display_width(&right));
    Line::from(vec![
        Span::styled(left.to_string(), left_style),
        Span::styled(" ".repeat(gap), left_style),
        Span::styled(right, right_style),
    ])
}

thread_local! {
    static FROZEN_ANIM: Cell<Option<(bool, u64)>> = const { Cell::new(None) };
}

pub fn freeze_anim(phase: Option<(bool, u64)>) {
    FROZEN_ANIM.with(|slot| slot.set(phase));
}

pub fn anim_phase() -> (bool, u64) {
    if let Some(phase) = FROZEN_ANIM.with(|slot| slot.get()) {
        return phase;
    }
    if reduced_motion() {
        return (true, 0);
    }
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    ((ms / 520).is_multiple_of(2), ((ms / 100) % 8) as u64)
}

fn blink() -> bool {
    anim_phase().0
}

fn pulse() -> String {
    if FROZEN_ANIM.with(|slot| slot.get()).is_none() && reduced_motion() {
        return "●".to_string();
    }
    const FRAMES: [&str; 8] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧"];
    FRAMES[(anim_phase().1 as usize) % FRAMES.len()].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inline_markdown_spans() {
        let spans = inline_spans(
            "Text with **bold**, *italic*, ~~strikethrough~~, and `code`",
            paint().fg,
        );
        assert!(!spans.is_empty());
        // Check that bold text is present.
        assert!(spans
            .iter()
            .any(|s| s.style.add_modifier.contains(Modifier::BOLD) && s.content == "bold"));
        // Check that italic text is present.
        assert!(spans
            .iter()
            .any(|s| s.style.add_modifier.contains(Modifier::ITALIC) && s.content == "italic"));
        // Check that strikethrough text is present.
        assert!(spans
            .iter()
            .any(|s| s.style.add_modifier.contains(Modifier::CROSSED_OUT)
                && s.content == "strikethrough"));
        // Check that inline code is present.
        assert!(spans.iter().any(|s| s.content == " code "));
    }

    #[test]
    fn parses_inline_links() {
        let spans = inline_spans(
            "Visit [Engine](https://engine.fortytwo.network) and [Wiki](https://en.wikipedia.org/wiki/Rust_(programming_language)) now",
            paint().fg,
        );
        assert!(spans
            .iter()
            .any(|s| s.content == "Engine" && s.style.add_modifier.contains(Modifier::UNDERLINED)));
        assert!(spans
            .iter()
            .any(|s| s.content == " (https://engine.fortytwo.network)"));
        assert!(spans
            .iter()
            .any(|s| s.content == "Wiki" && s.style.add_modifier.contains(Modifier::UNDERLINED)));
        assert!(spans
            .iter()
            .any(|s| s.content == " (https://en.wikipedia.org/wiki/Rust_(programming_language))"));
    }

    #[test]
    fn renders_aligned_tables_with_inline_formatting() {
        let md = "| **Key** | `Val` |\n| --- | --- |\n| **alpha** | `beta` |\n| x | y |";
        let mut lines = Vec::new();
        push_markdown(&mut lines, md, 60, paint().fg);
        let widths: Vec<usize> = lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| display_width(span.content.as_ref()))
                    .sum::<usize>()
            })
            .collect();
        assert!(!widths.is_empty());
        assert!(widths.iter().all(|&w| w == widths[0]));
        assert!(lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content == "alpha")));
        assert!(!lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.contains("**alpha**"))));
    }

    #[test]
    fn parses_ordered_list_prefixes() {
        assert_eq!(parse_ordered_list("1. first"), Some(("1.", "first")));
        assert_eq!(parse_ordered_list("42. answer"), Some(("42.", "answer")));
        assert_eq!(parse_ordered_list("not a number"), None);
    }

    #[test]
    fn identifies_table_rows_and_separators() {
        assert!(is_table_row("| Col1 | Col2 |"));
        assert!(!is_table_row("plain text"));

        let sep_row = vec!["---".to_string(), ":---:".to_string(), "---:".to_string()];
        assert!(is_table_separator(&sep_row));

        let data_row = vec!["A".to_string(), "B".to_string()];
        assert!(!is_table_separator(&data_row));
    }

    #[test]
    fn highlights_code_tokens() {
        let spans = highlight_code_line("let mut count: u32 = 42; // counter");
        assert!(spans
            .iter()
            .any(|s| s.content == "let" && s.style.add_modifier.contains(Modifier::BOLD)));
        assert!(spans
            .iter()
            .any(|s| s.content == "mut" && s.style.add_modifier.contains(Modifier::BOLD)));
        assert!(spans
            .iter()
            .any(|s| s.content == "u32" && s.style.fg == Some(paint().cyan)));
        assert!(spans
            .iter()
            .any(|s| s.content == "42" && s.style.fg == Some(paint().yellow)));
        assert!(spans.iter().any(|s| s.content.contains("// counter")));
    }

    #[test]
    fn renders_comprehensive_markdown() {
        let md = r#"
# Main Heading
## Subtitle

A paragraph with **bold**, *italic text*, and `code`.

---

- [ ] To do
- [x] Completed task
- Regular bullet
1. First item
2. Second item

> An inspiring quote

| Key | Value |
| --- | --- |
| nom | engine |
| ver | 1.0.0 |

```rust
fn main() {
    println!("Hello World");
}
```
"#;
        let mut lines = Vec::new();
        push_markdown(&mut lines, md, 60, paint().fg);
        assert!(!lines.is_empty());
        // Check that table and code borders were rendered.
        assert!(lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.contains('┌'))));
        assert!(lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.as_ref() == CODE_COPY_ICON)));
        assert!(lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.contains('└'))));
        assert!(lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.contains('☑'))));
        assert!(lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.contains('☐'))));
    }

    #[test]
    fn cleans_latex_math_expressions() {
        assert_eq!(
            clean_latex_math("5437 = 453 \\times 12 + 1"),
            "5437 = 453 × 12 + 1"
        );
        assert_eq!(
            clean_latex_math("\\gcd(5437, 453) = 1"),
            "gcd(5437, 453) = 1"
        );
        assert_eq!(
            clean_latex_math("1 = 5437 \\times \\boxed{1} + 453 \\times \\boxed{-12}"),
            "1 = 5437 × [1] + 453 × [-12]"
        );
        assert_eq!(clean_latex_math("\\frac{1}{2}"), "1/2");
        assert_eq!(clean_latex_math("\\frac{x + 1}{y - 1}"), "(x + 1)/(y - 1)");
        assert_eq!(clean_latex_math("x^2 + y_1 = z^3"), "x² + y₁ = z³");
        assert_eq!(
            clean_latex_math("\\alpha + \\beta \\le \\gamma"),
            "α + β ≤ γ"
        );
        assert_eq!(clean_latex_math("\\sqrt{16}"), "√(16)");
        assert_eq!(clean_latex_math("\\sqrt[3]{8}"), "³√(8)");
        assert_eq!(clean_latex_math("x^{-1}"), "x⁻¹");
        assert_eq!(clean_latex_math("e^{\\pi}"), "e^(π)");
        assert_eq!(clean_latex_math("\\left\\{ x \\right\\}"), "{ x }");
        assert_eq!(clean_latex_math("\\left( x \\right."), "( x ");
    }

    #[test]
    fn parses_inline_math() {
        let spans = inline_spans("So $\\gcd(5437, 453) = 1$ (coprime)", paint().fg);
        assert!(spans.iter().any(|s| s.content == "gcd(5437, 453) = 1"
            && s.style.fg == Some(paint().yellow)
            && s.style.add_modifier.contains(Modifier::BOLD)));

        let spans_dollar = inline_spans("Price: \\$100, not $x = 10$", paint().fg);
        assert!(spans_dollar.iter().any(|s| s.content.contains("$100")));
        assert!(spans_dollar
            .iter()
            .any(|s| s.content == "x = 10" && s.style.fg == Some(paint().yellow)));
    }

    #[test]
    fn renders_block_math_and_bezout_identity() {
        let sample = r#"
Algorithme d'Euclide :

$$5437 = 453 \times 12 + 1$$

So $\gcd(5437, 453) = 1$ (they are coprime).

Back substitution:

$$1 = 5437 - 453 \times 12$$

Bezout identity:

$$1 = 5437 \times \boxed{1} + 453 \times \boxed{-12}$$

Thus $u = 1$ and $v = -12$.

Check: $5437 \times 1 + 453 \times (-12) = 5437 - 5436 = 1$ ✓
"#;
        let mut lines = Vec::new();
        push_markdown(&mut lines, sample, 80, paint().fg);
        assert!(!lines.is_empty());
        assert!(lines.iter().any(|l| l
            .spans
            .iter()
            .any(|s| s.content.contains("5437 = 453 × 12 + 1"))));
        assert!(lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.contains("[1]"))));
        assert!(lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.contains("[-12]"))));
        assert!(lines.iter().any(|l| l
            .spans
            .iter()
            .any(|s| s.content.contains("gcd(5437, 453) = 1"))));
        assert!(lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.contains("u = 1"))));
        assert!(lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.contains("v = -12"))));
    }

    #[test]
    fn highlights_search_matches() {
        let spans = vec![Span::raw("Hello everyone")];
        let highlighted = apply_search_highlight(spans, "every");
        assert_eq!(highlighted.len(), 3);
        assert_eq!(highlighted[0].content, "Hello ");
        assert_eq!(highlighted[1].content, "every");
        assert!(highlighted[1].style.add_modifier.contains(Modifier::BOLD));
        assert_eq!(highlighted[2].content, "one");
    }

    #[test]
    fn highlights_search_matches_across_style_spans() {
        let spans = vec![
            Span::raw("Hel"),
            Span::styled("lo world", Style::default().add_modifier(Modifier::BOLD)),
        ];
        let highlighted = apply_search_highlight(spans, "hello");
        let joined: String = highlighted
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert!(joined.starts_with("Hello"));
        assert!(highlighted
            .iter()
            .any(|span| span.style.add_modifier.contains(Modifier::BOLD)
                && span.style.bg == Some(paint().yellow)));
    }

    #[test]
    fn highlights_search_matches_on_expanded_case_folding() {
        let spans = vec![Span::raw("AİB")];
        let highlighted = apply_search_highlight(spans, "i\u{0307}");
        assert!(highlighted.iter().any(|span| span.content == "İ"));
    }

    #[test]
    fn markdown_link_labels_are_click_targets() {
        let mut lines = Vec::new();
        let (_, links) = push_markdown(
            &mut lines,
            "See [the docs](https://example.com/a) please.",
            80,
            paint().fg,
        );
        assert!(
            links
                .iter()
                .any(|(_, _, _, url)| url == "https://example.com/a"),
            "expected a click target on the markdown label"
        );
    }

    #[test]
    fn assistant_role_row_has_a_copy_icon() {
        let message = Message {
            kind: Kind::Assistant,
            body: "Hello from Tender.".into(),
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
        };
        let mut out = Rendered::default();
        let empty = HashSet::new();
        let ctx = MsgRenderCtx {
            show_reasoning: false,
            theme: paint(),
            expanded_tools: &empty,
            expanded_diffs: &empty,
        };
        push_message(&mut out, 0, &message, 60, false, &[], &ctx);
        assert!(out.lines.iter().any(|line| {
            line.spans
                .iter()
                .any(|span| span.content.as_ref() == CODE_COPY_ICON)
        }));
        assert!(out
            .code_blocks
            .iter()
            .any(|(_, body)| body == "Hello from Tender."));
    }

    #[test]
    fn copies_code_block_content_from_the_header_icon() {
        let mut lines = Vec::new();
        let (blocks, _) = push_markdown(&mut lines, "```rust\nfn main() {}\n```", 40, paint().fg);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].1, "fn main() {}");
    }

    #[test]
    fn formats_code_diff_blocks() {
        let diff = "```diff\n+ let x = 1;\n- let x = 0;\n@@ -1,1 +1,1 @@\n```";
        let mut lines = Vec::new();
        push_markdown(&mut lines, diff, 80, paint().fg);
        assert!(!lines.is_empty());
        assert!(lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.contains("+ let x = 1;"))));
        assert!(lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.contains("- let x = 0;"))));
        assert!(lines.iter().any(|l| l
            .spans
            .iter()
            .any(|s| s.content.contains("@@ -1,1 +1,1 @@"))));
        // Gutter contains line numbers
        assert!(lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.contains("  1 │ "))));
    }

    #[test]
    fn folds_long_code_fences() {
        let body = format!("```rs\n{}```", "fn x() {}\n".repeat(20));
        assert!(fence_sizes(&body)[0] > FOLD_CODE_LINES);
        let mut lines = Vec::new();
        let (blocks, _, fold_bars) =
            push_markdown_folded(&mut lines, &body, 40, paint().fg, &[0], true, None);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].1.lines().count(), 20);
        assert_eq!(fold_bars.len(), 1);
        // Header + 5 preview lines + expand bar + footer = 8 lines (vs 22 lines expanded)
        assert_eq!(
            lines.len(),
            FOLD_CODE_PREVIEW_LINES + 3,
            "folded fence should render 5-line preview + expand bar, got {}",
            lines.len()
        );
        let rendered: String = lines
            .iter()
            .flat_map(|line| line.spans.iter().map(|s| s.content.as_ref()))
            .collect();
        assert!(rendered.contains("1 │ "));
        assert!(rendered.contains("5 │ "));
        assert!(!rendered.contains("6 │ "));
        assert!(rendered.contains("+15 lines"));
        assert!(rendered.contains("15 more lines"));

        let mut wide_lines = Vec::new();
        push_markdown_folded(&mut wide_lines, &body, 60, paint().fg, &[0], true, None);
        let wide: String = wide_lines
            .iter()
            .flat_map(|line| line.spans.iter().map(|s| s.content.as_ref()))
            .collect();
        assert!(wide.contains("15 more lines (click to expand)"));
    }

    #[test]
    fn supports_all_themes() {
        use crate::theme::{Theme, ThemeId};
        for &id in ThemeId::all() {
            let theme = Theme::get(id);
            assert_ne!(theme.bg, theme.fg);
            assert_eq!(ThemeId::parse(id.as_str()), Some(id));
        }
    }

    #[test]
    fn streaming_pending_lines_stay_live_with_queued_messages() {
        let mut app = App::demo().expect("demo");
        app.seed_streaming("first", "streaming part");
        app.streaming = true;
        let pending_idx = app.messages.len() - 1;
        app.message_queue.push_back("queued follow-up".to_string());
        app.messages.push(Message {
            kind: Kind::Queued,
            body: "queued follow-up".to_string(),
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
        });

        assert_eq!(stable_message_count(&app.messages), pending_idx);
        refresh_cache(&mut app, 60);
        let dyn_rendered = pending_lines(&app, 60);
        let text: String = dyn_rendered
            .lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
            .collect();
        assert!(text.contains("streaming part"));
        assert!(text.contains("queued follow-up"));
        assert_eq!(dyn_rendered.queue.len(), 1);
        assert_eq!(dyn_rendered.queue[0].2, pending_idx + 1);
    }

    #[test]
    fn highlights_sql_and_multiline_block_comments() {
        let md = "```sql\n-- SQL comment\nSELECT 1; /* multi\nline */\n```";
        let mut lines = Vec::new();
        push_markdown(&mut lines, md, 60, paint().fg);
        let muted = paint().muted;
        assert!(lines.iter().any(|l| l
            .spans
            .iter()
            .any(|s| s.content.contains("-- SQL comment") && s.style.fg == Some(muted))));
        assert!(lines.iter().any(|l| l
            .spans
            .iter()
            .any(|s| s.content.contains("line */") && s.style.fg == Some(muted))));
    }

    #[test]
    fn assistant_folded_code_block_targets_fence_header_line() {
        let mut app = App::demo().expect("demo");
        let msg_idx = app.messages.len();
        app.messages.push(Message {
            kind: Kind::Assistant,
            body: format!("Intro\n\n```rust\n{}```", "let x = 1;\n".repeat(20)),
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
        });

        sync_cache(&mut app, 60);
        assert_eq!(app.cache_folds.len(), 2);
        let (line_idx, key) = app.cache_folds[0];
        assert_eq!(key, FoldKey::Code(msg_idx, 0));
        let header_text: String = app.cache_lines[line_idx]
            .spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect();
        assert!(
            header_text.contains("rust"),
            "fold hit should sit on fence header, got {header_text:?}"
        );
        let (bar_idx, bar_key) = app.cache_folds[1];
        assert_eq!(bar_key, FoldKey::Code(msg_idx, 0));
        let bar_text: String = app.cache_lines[bar_idx]
            .spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect();
        assert!(
            bar_text.contains("more lines"),
            "second fold hit should sit on preview expand bar, got {bar_text:?}"
        );
    }

    #[test]
    fn session_picker_row_keeps_count_label_with_long_titles() {
        let line = session_row_line(
            42,
            "A very long conversation title that must be clipped cleanly",
            17,
            true,
            true,
            Theme::get(ThemeId::DEFAULT),
        );
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(text.contains("[active] "));
        assert!(text.contains("17 msg"));
        assert!(display_width(&text) <= 42);
    }

    #[test]
    fn narrow_table_shrinks_within_target_width() {
        let md = "| A | B | C | VeryLongHeaderNameThatMustShrink |\n| --- | --- | --- | --- |\n| 1 | 2 | 3 | VeryLongContentCellValueToShrinkDown |";
        let mut lines = Vec::new();
        push_markdown(&mut lines, md, 40, paint().fg);
        let widths: Vec<usize> = lines
            .iter()
            .filter(|l| !l.spans.is_empty())
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| display_width(s.content.as_ref()))
                    .sum::<usize>()
            })
            .collect();
        assert!(!widths.is_empty());
        assert!(widths.iter().all(|&w| w == widths[0]));
        assert!(
            widths[0] <= 40,
            "expected table width <= 40, got {}",
            widths[0]
        );
    }

    #[test]
    fn search_match_lines_includes_queued_pending_messages() {
        let mut app = App::demo().expect("demo");
        app.seed_streaming("first", "streaming reply");
        app.streaming = true;
        app.message_queue
            .push_back("queued unique_followup_needle".to_string());
        app.messages.push(Message {
            kind: Kind::Queued,
            body: "queued unique_followup_needle".to_string(),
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
        });

        sync_cache(&mut app, 60);
        let matches = search_match_lines(&app, "unique_followup_needle");
        assert_eq!(matches.len(), 1);
        assert!(matches[0] >= app.cache_lines.len());
    }

    #[test]
    fn highlights_rust_lifetime_without_swallowing_comments() {
        let md = "```rust\nstruct Foo<'a> { /* keep_muted */ }\n```";
        let mut lines = Vec::new();
        push_markdown(&mut lines, md, 60, paint().fg);
        let muted = paint().muted;
        assert!(lines.iter().any(|l| l
            .spans
            .iter()
            .any(|s| s.content.contains("/* keep_muted */") && s.style.fg == Some(muted))));
    }

    #[test]
    fn unclosed_emphasis_markers_stay_literal() {
        for sample in [
            "returns m**e % n",
            "returns c**d % n",
            "a**b + c**d",
            "(a + b)**2 + (c + d)**2",
            "m**(e) + c**(d)",
            "2 * 3 * 4",
            "foo_bar_baz",
            "**unclosed bold",
            "~~unclosed strike",
        ] {
            let spans = inline_spans(sample, paint().fg);
            let joined: String = spans.iter().map(|s| s.content.as_ref()).collect();
            assert_eq!(joined, sample, "sample should stay literal: {sample}");
            assert!(
                spans.iter().all(|s| {
                    !s.style
                        .add_modifier
                        .intersects(Modifier::BOLD | Modifier::ITALIC | Modifier::CROSSED_OUT)
                }),
                "unexpected emphasis styling on {sample:?}"
            );
        }

        // Valid intraword bold (with space before opener), dunders inside bold, and nested emphasis still work.
        let intraword = inline_spans("Here is **bo**ld text", paint().fg);
        assert!(intraword
            .iter()
            .any(|s| s.content == "bo" && s.style.add_modifier.contains(Modifier::BOLD)));
        assert!(intraword.iter().any(|s| s.content == "ld text"));

        let dunder = inline_spans("**Python __main__ module**", paint().fg);
        assert_eq!(dunder.len(), 1);
        assert_eq!(dunder[0].content, "Python __main__ module");
        assert!(dunder[0].style.add_modifier.contains(Modifier::BOLD));

        let nested = inline_spans("**bold *and italic***", paint().fg);
        assert!(nested.iter().any(|s| s.content == "and italic"
            && s.style.add_modifier.contains(Modifier::BOLD)
            && s.style.add_modifier.contains(Modifier::ITALIC)));

        let split_bold = inline_spans("***bold** and italic*", paint().fg);
        assert!(split_bold.iter().any(|s| s.content == "bold"
            && s.style.add_modifier.contains(Modifier::BOLD)
            && s.style.add_modifier.contains(Modifier::ITALIC)));
        assert!(split_bold.iter().any(|s| s.content == " and italic"
            && !s.style.add_modifier.contains(Modifier::BOLD)
            && s.style.add_modifier.contains(Modifier::ITALIC)));

        let split_italic = inline_spans("***italic* and bold**", paint().fg);
        assert!(split_italic.iter().any(|s| s.content == "italic"
            && s.style.add_modifier.contains(Modifier::BOLD)
            && s.style.add_modifier.contains(Modifier::ITALIC)));
        assert!(split_italic.iter().any(|s| s.content == " and bold"
            && s.style.add_modifier.contains(Modifier::BOLD)
            && !s.style.add_modifier.contains(Modifier::ITALIC)));

        let adjacent = inline_spans("*italic***bold**", paint().fg);
        assert!(adjacent.iter().any(|s| s.content == "italic"
            && !s.style.add_modifier.contains(Modifier::BOLD)
            && s.style.add_modifier.contains(Modifier::ITALIC)));
        assert!(adjacent.iter().any(|s| s.content == "bold"
            && s.style.add_modifier.contains(Modifier::BOLD)
            && !s.style.add_modifier.contains(Modifier::ITALIC)));
    }

    #[test]
    fn wrapped_inline_code_and_links_keep_styles_without_inverting() {
        let text = "For signature we use `s = (h(m))^d mod n`, called signature not encryption. Denote `e` as exponent.";
        let mut lines = Vec::new();
        push_markdown(&mut lines, text, 34, paint().fg);
        assert!(lines.len() >= 3, "expected paragraph to wrap across lines");
        let full_text: String = lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
            .collect();
        assert!(
            !full_text.contains('`'),
            "backticks should not leak when inline code wraps: {full_text:?}"
        );
        // The first inline code span wraps across lines 0 and 1, keeping its background on both.
        let code_bg = Some(paint().surface);
        assert!(lines[0].spans.iter().any(|s| s.style.bg == code_bg));
        assert!(lines[1].spans.iter().any(|s| s.style.bg == code_bg));
        // Prose between the two inline code spans must NOT get code background styling.
        for line in &lines {
            for span in &line.spans {
                if span.content.contains("called") || span.content.contains("Denote") {
                    assert_ne!(
                        span.style.bg, code_bg,
                        "prose was inverted into inline code: {:?}",
                        span.content
                    );
                }
            }
        }

        // Exact-width boundary and leading indentation must never produce blank lines or leading spaces.
        let mut exact = Vec::new();
        push_markdown(&mut exact, "hello world", 5, paint().fg);
        let exact_rows: Vec<String> = exact
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        assert_eq!(exact_rows, vec!["  hello", "  world"]);

        let mut leading = Vec::new();
        push_markdown(&mut leading, "  superlongword", 8, paint().fg);
        let leading_rows: Vec<String> = leading
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        assert_eq!(leading_rows, vec!["    superl", "  ongword"]);

        // Wrapped markdown links remain clickable with exact columns on each wrapped line.
        let mut link_lines = Vec::new();
        let (_, links) = push_markdown(
            &mut link_lines,
            "Read [the comprehensive documentation guide](https://example.com/docs) today.",
            28,
            paint().fg,
        );
        assert!(link_lines.len() >= 2);
        assert_eq!(
            links,
            vec![
                (0, 7, 23, "https://example.com/docs".to_string()),
                (1, 2, 20, "https://example.com/docs".to_string()),
            ]
        );
    }

    #[test]
    fn user_messages_render_plain_text_without_markdown_code_pills() {
        let message = Message {
            kind: Kind::User,
            body: "le 26 `eme et le 1000 `eme `a 101 et m**e % n".into(),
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
        };
        let mut out = Rendered::default();
        let empty = HashSet::new();
        let ctx = MsgRenderCtx {
            show_reasoning: false,
            theme: paint(),
            expanded_tools: &empty,
            expanded_diffs: &empty,
        };
        push_message(&mut out, 0, &message, 80, false, &[], &ctx);
        let body_lines = &out.lines[1..out.lines.len() - 1];
        let joined: String = body_lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
            .collect();
        assert!(joined.contains("`eme et le 1000 `eme"));
        assert!(joined.contains("m**e % n"));
        let code_bg = Some(paint().surface);
        for line in body_lines {
            for span in line.spans.iter().skip(2) {
                assert_ne!(span.style.bg, code_bg);
                assert!(!span.style.add_modifier.contains(Modifier::BOLD));
            }
        }
    }

    #[test]
    fn truncated_reasoning_only_renders_hint_and_survives_narrow_viewports() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let render_screen = |app: &mut App, w: u16, h: u16| -> String {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("test terminal");
            terminal.draw(|frame| draw(frame, app)).expect("draw");
            let buf = terminal.backend().buffer();
            let mut out = String::new();
            for y in 0..h {
                for x in 0..w {
                    out.push_str(buf[(x, y)].symbol());
                }
                out.push('\n');
            }
            out
        };

        let mut app = App::demo().expect("demo");
        app.input.clear();
        app.cursor = 0;
        app.show_reasoning = false;
        app.messages.push(Message {
            kind: Kind::User,
            body: "Texte avec `a et `eme".into(),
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
        });
        app.messages.push(Message {
            kind: Kind::Assistant,
            body: String::new(),
            reasoning: "SECRET_INTERNAL_CHAIN_OF_THOUGHT".into(),
            pending: false,
            partial: true,
            tokens_in: Some(120),
            tokens_out: Some(2048),
            tokens_cached: None,
            api_content: None,
            tools: Vec::new(),
            subagents: Vec::new(),
            diffs: Vec::new(),
        });

        // Guard + narrow + standard viewports must never panic.
        let guard = render_screen(&mut app, 24, 8);
        assert!(guard.contains("Enlarge"));
        let _ = render_screen(&mut app, 40, 14);
        let _ = render_screen(&mut app, 70, 20);
        let hidden = render_screen(&mut app, 104, 36);
        assert!(hidden.contains("Ctrl+T"));
        assert!(!hidden.contains("SECRET_INTERNAL_CHAIN_OF_THOUGHT"));

        // Toggling show_reasoning reveals the reasoning rail cleanly.
        app.show_reasoning = true;
        let shown = render_screen(&mut app, 104, 36);
        assert!(shown.contains("reasoning"));
        assert!(shown.contains("SECRET_INTERNAL_CHAIN_OF_THOUGHT"));

        // Scrolled-up footer advertises the real shortcut when transcript overflows viewport.
        app.messages.last_mut().unwrap().reasoning = format!(
            "SECRET_INTERNAL_CHAIN_OF_THOUGHT\n{}",
            "extra reasoning line\n".repeat(30)
        );
        app.cache_width = 0;
        app.stick = false;
        app.scroll = 0;
        let scrolled = render_screen(&mut app, 104, 20);
        assert!(scrolled.contains("Ctrl+End or Esc to return to the bottom"));
    }

    #[test]
    fn all_themes_meet_wcag_aa_contrast() {
        for &id in ThemeId::all() {
            let theme = Theme::get(id);
            let fg_bg = format::contrast_ratio(theme.fg, theme.bg);
            let fg_surf = format::contrast_ratio(theme.fg, theme.surface);
            let muted_bg = format::contrast_ratio(theme.muted, theme.bg);
            let muted_surf = format::contrast_ratio(theme.muted, theme.surface);
            assert!(fg_bg >= 7.0, "{id:?} fg/bg contrast too low: {fg_bg:.2}");
            assert!(
                fg_surf >= 7.0,
                "{id:?} fg/surface contrast too low: {fg_surf:.2}"
            );
            assert!(
                muted_bg >= 4.5,
                "{id:?} muted/bg contrast below AA (4.5): {muted_bg:.2}"
            );
            assert!(
                muted_surf >= 4.5,
                "{id:?} muted/surface contrast below AA (4.5): {muted_surf:.2}"
            );
        }
    }

    #[test]
    fn formats_integers_plurals_and_fixed_width_spinner() {
        assert_eq!(format_int(0), "0");
        assert_eq!(format_int(999), "999");
        assert_eq!(format_int(1_284), "1,284");
        assert_eq!(format_int(262_144), "262,144");
        assert_eq!(format_int(1_048_576), "1,048,576");

        assert_eq!(plural(0, "match", "matches"), "0 matches");
        assert_eq!(plural(1, "match", "matches"), "1 match");
        assert_eq!(plural(5, "match", "matches"), "5 matches");

        assert_eq!(
            format_token_usage(48_200, 12_400, 240),
            "48,200 · 12,400 cached → 240"
        );
        assert_eq!(format_token_usage(1_500, 0, 80), "1,500 → 80");

        // Every spinner frame has identical 1-column display width (zero horizontal jitter).
        for step in 0..8 {
            freeze_anim(Some((true, step)));
            assert_eq!(display_width(&pulse()), 1);
        }
        freeze_anim(None);
    }

    #[test]
    fn modals_dim_backdrop_suppress_input_cursor_and_survive_edge_viewports() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        freeze_anim(Some((true, 2)));
        let mut app = App::demo().expect("demo");
        app.seed_turn("Hello", "World from **Tender**.", "brief thought");
        app.input = "draft".to_string();
        app.cursor = 5;

        // Baseline without modal: header text is full brightness.
        let mut t_plain = Terminal::new(TestBackend::new(104, 36)).expect("terminal");
        t_plain.draw(|frame| draw(frame, &mut app)).expect("draw");
        let plain_fg = t_plain.backend().buffer()[(4, 0)].fg;

        // With Action Palette open: backdrop is dimmed and input dock loses focus cursor.
        app.palette_open = true;
        let mut t_modal = Terminal::new(TestBackend::new(104, 36)).expect("terminal");
        t_modal.draw(|frame| draw(frame, &mut app)).expect("draw");
        let dimmed_fg = t_modal.backend().buffer()[(4, 0)].fg;
        assert_ne!(
            plain_fg, dimmed_fg,
            "backdrop header should dim when a modal is open"
        );

        // No cyan cursor block should be painted in the unfocused input row while modal is open.
        let input_y = app.input_rect.y;
        let theme = app.theme();
        let has_input_cursor =
            (0..104u16).any(|x| t_modal.backend().buffer()[(x, input_y)].bg == theme.cyan);
        assert!(
            !has_input_cursor,
            "unfocused input box must not render active cursor while modal is open"
        );

        // Narrow (40x14), medium (70x20), standard (104x36), and ultrawide (148x32) all render safely.
        for (w, h) in [(24, 8), (40, 14), (70, 20), (104, 36), (148, 32)] {
            for mode in 0..6 {
                app.palette_open = mode == 0;
                app.help = mode == 1;
                app.stats_open = mode == 2;
                app.setup_open = mode == 3;
                app.search_open = mode == 4;
                app.search_query = if mode == 4 {
                    "World".into()
                } else {
                    String::new()
                };
                app.choice_menu = (mode == 5).then_some(crate::app::ChoiceMenu::Model);
                let mut term = Terminal::new(TestBackend::new(w, h)).expect("terminal");
                term.draw(|frame| draw(frame, &mut app)).expect("draw");
            }
        }
        freeze_anim(None);
    }

    #[test]
    fn wide_transcript_uses_full_width_and_search_pluralizes_matches() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut app = App::demo().expect("demo");
        app.seed_turn("Solidity question", "One unique needle here.", "");
        let mut wide_term = Terminal::new(TestBackend::new(148, 24)).expect("terminal");
        wide_term.draw(|frame| draw(frame, &mut app)).expect("draw");
        assert_eq!(app.cache_width, 144);

        app.search_open = true;
        app.search_query = "needle".to_string();
        let mut term = Terminal::new(TestBackend::new(104, 24)).expect("terminal");
        term.draw(|frame| draw(frame, &mut app)).expect("draw");
        let footer: String = (0..104u16)
            .map(|x| term.backend().buffer()[(x, 23)].symbol())
            .collect();
        assert!(
            footer.contains("1 match") && !footer.contains("1 matches"),
            "expected singular '1 match' in footer, got {footer:?}"
        );

        app.search_query = "zzz_missing_term".to_string();
        term.draw(|frame| draw(frame, &mut app)).expect("draw");
        let empty_footer: String = (0..104u16)
            .map(|x| term.backend().buffer()[(x, 23)].symbol())
            .collect();
        assert!(
            empty_footer.contains("no matches"),
            "expected 'no matches' in footer, got {empty_footer:?}"
        );
    }

    #[test]
    fn agent_mode_widgets_and_modals_draw_cleanly_across_terminal_sizes() {
        use crate::harness::types::{
            AgentMode, AgentSessionSummary, ContextGauge, FileDiff, HarnessStatus,
            PermissionRequest, QuestionItem, QuestionOption, QuestionRequest, SubagentItem,
            ToolCallItem, ToolCallStatus,
        };
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut app = App::demo().expect("demo");
        app.agent.mode = AgentMode::Build;
        app.agent.status = HarnessStatus::Ready {
            version: "1.19.5".into(),
        };
        app.agent.session_id = Some("ses_agent_1".into());
        app.agent.sessions.push(AgentSessionSummary {
            id: "ses_agent_1".into(),
            title: "Agent Refactor".into(),
            directory: ".".into(),
            parent_id: None,
            created_ms: 1,
            updated_ms: 2,
            cost: 0.01,
            tokens_in: 12_000,
            tokens_out: 800,
            tokens_cached: 0,
        });
        app.agent.gauge = ContextGauge {
            used_tokens: 42_000,
            window_tokens: 262_144,
        };
        app.seed_turn(
            "Inspect workspace",
            "Found modular Rust files.",
            "reasoning",
        );
        app.agent.subagents.push(SubagentItem {
            id: "sub_1".into(),
            agent: "explore".into(),
            description: "Scanning src/".into(),
            status: ToolCallStatus::Running,
        });
        app.agent.tools.push(ToolCallItem {
            id: "call_1".into(),
            message_id: "msg_1".into(),
            tool: "edit".into(),
            title: Some("src/lib.rs".into()),
            status: ToolCallStatus::Completed,
            input_summary: "src/lib.rs".into(),
            input_detail: "{}".into(),
            output: Some("updated".into()),
            diff: Some("@@ -1 +1 @@\n-old\n+new".into()),
            error: None,
            started_ms: Some(1),
            ended_ms: Some(2),
        });
        app.agent.diffs.push(FileDiff {
            file: "src/lib.rs".into(),
            patch: "@@ -1 +1 @@\n-old\n+new".into(),
            additions: 1,
            deletions: 1,
            status: Some("modified".into()),
        });

        let mut term = Terminal::new(TestBackend::new(104, 36)).expect("terminal");
        term.draw(|frame| draw(frame, &mut app)).expect("draw");
        let full: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(full.contains("AGENT · BUILD"));
        assert!(full.contains("@explore"));
        assert!(full.contains("src/lib.rs"));
        assert!(!app.fold_hits.is_empty());

        app.agent.active_question = Some(QuestionRequest {
            id: "que_1".into(),
            session_id: "ses_agent_1".into(),
            questions: vec![QuestionItem {
                header: "Choice".into(),
                question: "Continue?".into(),
                options: vec![QuestionOption {
                    label: "Yes".into(),
                    description: "Proceed".into(),
                }],
                multiple: false,
                custom: true,
            }],
            call_id: None,
        });
        app.agent.pending_permissions.push_back(PermissionRequest {
            id: "per_1".into(),
            session_id: "ses_agent_1".into(),
            permission: "bash".into(),
            patterns: vec!["cargo test".into()],
            always: vec![],
            filepath: None,
            command: Some("cargo test".into()),
            diff: None,
            call_id: None,
        });

        for (w, h) in [(24, 8), (40, 14), (70, 20), (104, 36)] {
            let mut t = Terminal::new(TestBackend::new(w, h)).expect("terminal");
            t.draw(|frame| draw(frame, &mut app)).expect("draw");
        }

        // Session picker in Agent mode renders [agent] rows safely.
        app.agent.active_question = None;
        app.agent.pending_permissions.clear();
        app.session_picker_open = true;
        app.session_picker_selected = 1;
        let mut t_pick = Terminal::new(TestBackend::new(104, 36)).expect("terminal");
        t_pick.draw(|frame| draw(frame, &mut app)).expect("draw");
        let picker_txt: String = t_pick
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(picker_txt.contains("Agent Sessions"));
        assert!(picker_txt.contains("[agent]"));
    }

    #[test]
    fn agent_tool_calls_stay_grouped_inside_their_own_round() {
        use crate::harness::types::AgentMode;
        use crate::harness::types::{FileDiff, ToolCallItem, ToolCallStatus};

        let mut app = App::demo().expect("demo");
        app.agent.mode = AgentMode::Build;
        app.messages.clear();

        app.messages
            .push(Message::new(Kind::User, "round one prompt"));
        let mut r1 = Message::new(Kind::Assistant, "round one answer");
        let t1 = ToolCallItem {
            id: "t1".into(),
            message_id: "m1".into(),
            tool: "bash".into(),
            title: None,
            status: ToolCallStatus::Completed,
            input_summary: "ls -la".into(),
            input_detail: "{}".into(),
            output: None,
            diff: None,
            error: None,
            started_ms: Some(1),
            ended_ms: Some(5),
        };
        r1.tools.push(t1.clone());
        app.messages.push(r1);

        app.messages
            .push(Message::new(Kind::User, "round two prompt"));
        let mut r2 = Message::new(Kind::Assistant, "round two answer");
        let t2 = ToolCallItem {
            id: "t2".into(),
            message_id: "m2".into(),
            tool: "read".into(),
            title: None,
            status: ToolCallStatus::Completed,
            input_summary: "src/lib.rs".into(),
            input_detail: "{}".into(),
            output: None,
            diff: None,
            error: None,
            started_ms: Some(10),
            ended_ms: Some(12),
        };
        let d2 = FileDiff {
            file: "src/edited.rs".into(),
            patch: "@@ -1 +1 @@\n-a\n+b".into(),
            additions: 1,
            deletions: 1,
            status: Some("modified".into()),
        };
        r2.tools.push(t2.clone());
        r2.diffs.push(d2.clone());
        app.messages.push(r2);

        app.agent.tools = vec![t1, t2];
        app.agent.diffs = vec![d2];

        sync_cache(&mut app, 80);
        let line_text = |idx: usize| -> String {
            app.cache_lines[idx]
                .spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect()
        };
        let find_line = |needle: &str| -> usize {
            (0..app.cache_lines.len())
                .find(|&i| line_text(i).contains(needle))
                .unwrap_or_else(|| panic!("missing rendered line containing {needle:?}"))
        };

        let p1 = find_line("round one prompt");
        let tool1 = find_line("ls -la");
        let a1 = find_line("round one answer");
        let p2 = find_line("round two prompt");
        let tool2 = find_line("src/lib.rs");
        let a2 = find_line("round two answer");
        let diff2 = find_line("src/edited.rs");

        assert!(p1 < tool1 && tool1 < a1, "{p1} < {tool1} < {a1}");
        assert!(a1 < p2 && p2 < tool2 && tool2 < a2 && a2 < diff2);
        assert!(app
            .cache_folds
            .iter()
            .any(|(_, k)| *k == FoldKey::Tool(1, 0)));
        assert!(app
            .cache_folds
            .iter()
            .any(|(_, k)| *k == FoldKey::Tool(3, 0)));
        assert!(app
            .cache_folds
            .iter()
            .any(|(_, k)| *k == FoldKey::Diff(3, 0)));
    }

    #[test]
    fn permissions_choice_menu_draws_across_sizes() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut app = App::demo().expect("demo");
        app.open_choice_menu(crate::app::ChoiceMenu::Permissions);

        for (w, h) in [(40, 14), (70, 20), (104, 36)] {
            let mut t = Terminal::new(TestBackend::new(w, h)).expect("terminal");
            t.draw(|frame| draw(frame, &mut app)).expect("draw");
            if w == 104 {
                let txt: String = t
                    .backend()
                    .buffer()
                    .content()
                    .iter()
                    .map(|c| c.symbol())
                    .collect();
                assert!(txt.contains("Agent Permissions"));
                assert!(txt.contains("auto"));
                assert!(txt.contains("automatically"));
                assert!(txt.contains("ask"));
                assert!(txt.contains("strict"));
            }
        }
    }

    #[test]
    fn stats_modal_displays_free_tier_in_green() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut app = App::demo().expect("demo");
        app.model = "deepseek/deepseek-v4.1-flash-1017:free".into();
        app.session_cost = 0.0;
        app.session_in = 50_000;
        app.session_out = 2_000;
        app.stats_open = true;

        let mut t = Terminal::new(TestBackend::new(104, 36)).expect("terminal");
        t.draw(|frame| draw(frame, &mut app)).expect("draw");
        let txt: String = t
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(txt.contains("Free ($0.0000 USD)"));
        assert!(txt.contains("$0 / $0 / $0"));
        assert!(txt.contains("free tier ($0 per 1M tokens)"));
        assert!(txt.contains("1,048,576 tokens"));
    }

    #[test]
    fn regression_ui_welcome_stats_header_theme_hitbox_math_and_lifetimes() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        // 1. draw_welcome fits compact 40x14 cleanly in both Agent and Chat modes.
        for mode in [
            crate::harness::types::AgentMode::Build,
            crate::harness::types::AgentMode::Chat,
        ] {
            let mut app = App::demo().expect("demo");
            app.agent.mode = mode;
            let mut t = Terminal::new(TestBackend::new(40, 14)).expect("terminal");
            t.draw(|frame| draw(frame, &mut app)).expect("draw 40x14");
        }

        // 2. draw_stats preserves $0.0000 USD for :free turns even after switching to a paid model, and fits 70x20.
        let mut stats_app = App::demo().expect("demo");
        stats_app.model = "qwen/qwen3.8-27b".into();
        stats_app.session_cost = 0.0;
        stats_app.session_cost_tracked = true;
        stats_app.session_in = 50_000;
        stats_app.session_out = 2_000;
        stats_app.stats_open = true;
        let mut t70 = Terminal::new(TestBackend::new(70, 20)).expect("terminal");
        t70.draw(|frame| draw(frame, &mut stats_app))
            .expect("draw stats 70x20");
        let stats_txt: String = t70
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(stats_txt.contains("$0.0000 USD"));

        // 3. HeaderTheme hit-box aligns with the rendered theme label on narrow 60x20 width.
        let mut narrow_app = App::demo().expect("demo");
        narrow_app.workspace =
            std::path::PathBuf::from("very-long-workspace-folder-name-for-header");
        let mut t60 = Terminal::new(TestBackend::new(60, 20)).expect("terminal");
        t60.draw(|frame| draw(frame, &mut narrow_app))
            .expect("draw 60x20");
        let theme_hit = narrow_app
            .chrome_hits
            .iter()
            .find(|h| h.kind == crate::app::ClickKind::HeaderTheme)
            .expect("theme hit");
        let row_cells: String = (theme_hit.x..theme_hit.x + theme_hit.width)
            .map(|x| t60.backend().buffer()[(x, theme_hit.row)].symbol())
            .collect();
        assert!(
            row_cells.contains(narrow_app.theme_id.display_name()),
            "expected HeaderTheme hit cells {:?} to align with {:?}",
            row_cells,
            narrow_app.theme_id.display_name()
        );

        // 4. $HOME/$USER shell variables are not parsed as inline math.
        let env_spans = inline_spans("$HOME and $USER stay literal", paint().fg);
        let env_rendered: String = env_spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(env_rendered, "$HOME and $USER stay literal");

        // 5. Rust lifetimes highlight cleanly instead of becoming unclosed strings.
        let lt_spans = highlight_code_line("fn f<'a, 'b>(x: &'a str) {}");
        assert!(lt_spans
            .iter()
            .any(|s| s.content == "'a" && s.style.fg == Some(paint().yellow)));
        assert!(lt_spans
            .iter()
            .any(|s| s.content == "'b" && s.style.fg == Some(paint().yellow)));
    }

    #[test]
    fn draw_with_color_mode_quantizes_ansi256_and_preserves_truecolor() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let make_app = |help: bool| {
            let mut app = App::demo().expect("demo");
            app.theme_id = ThemeId::Engine;
            app.help = help;
            app.messages.push(Message::new(Kind::User, "hi"));
            app.messages.push(Message::new(
                Kind::Assistant,
                "Hi! How can I help you today?",
            ));
            app.messages.push(Message::new(
                Kind::Error,
                "Unknown command. Use /help for the list.",
            ));
            app
        };

        for (width, height, help) in [(70, 20, true), (24, 8, false), (40, 14, false)] {
            let mut app = make_app(help);
            let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
            terminal
                .draw(|frame| draw_with_color_mode(frame, &mut app, ColorMode::Ansi256))
                .expect("draw ansi256");
            for cell in terminal.backend().buffer().content() {
                for color in [cell.fg, cell.bg] {
                    assert!(
                        !matches!(color, Color::Rgb(..)),
                        "unexpected Color::Rgb in Ansi256 buffer at {width}x{height}: {color:?}"
                    );
                    if let Color::Indexed(idx) = color {
                        assert!(idx >= 16, "unexpected system palette index {idx}");
                    }
                }
            }
        }

        let mut tc_app = make_app(false);
        let mut tc_terminal = Terminal::new(TestBackend::new(70, 20)).expect("terminal");
        tc_terminal
            .draw(|frame| draw_with_color_mode(frame, &mut tc_app, ColorMode::TrueColor))
            .expect("draw truecolor");
        assert!(tc_terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .any(|cell| matches!(cell.bg, Color::Rgb(..)) && matches!(cell.fg, Color::Rgb(..))));
    }

    fn line_text(line: &Line<'_>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    fn line_cols(line: &Line<'_>) -> usize {
        line.spans
            .iter()
            .map(|span| display_width(span.content.as_ref()))
            .sum()
    }

    #[test]
    fn help_keys_cover_left_arrow_and_ctrl_end() {
        assert!(HELP_KEYS.iter().any(|(key, desc)| {
            *key == "left arrow" && desc.contains("cursor is at the start of the line")
        }));
        assert!(HELP_KEYS.iter().any(|(key, desc)| {
            *key == "ctrl+end" && desc.contains("bottom of the transcript")
        }));
    }

    #[test]
    fn draw_guard_stays_inside_tiny_viewports() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        for (w, h) in [(1u16, 1), (3, 1), (8, 2), (24, 3), (30, 8)] {
            let mut app = App::demo().expect("demo");
            let mut term = Terminal::new(TestBackend::new(w, h)).expect("terminal");
            term.draw(|frame| draw(frame, &mut app))
                .unwrap_or_else(|err| panic!("draw {w}x{h}: {err}"));
        }
    }

    #[test]
    fn six_column_table_stays_within_width() {
        let md = "| alpha | bravo | charlie | delta | echo | foxtrot |\n| --- | --- | --- | --- | --- | --- |\n| 111111 | 222222 | 333333 | 444444 | 555555 | 666666 |";
        for width in [24usize, 40] {
            let mut lines = Vec::new();
            push_markdown(&mut lines, md, width, paint().fg);
            assert!(!lines.is_empty());
            let widths: Vec<usize> = lines.iter().map(line_cols).collect();
            assert!(
                widths.iter().all(|&w| w <= width),
                "table wider than {width}: {widths:?}"
            );
            assert!(
                widths.iter().all(|&w| w == widths[0]),
                "table rows diverged at {width}: {widths:?}"
            );
        }
    }

    #[test]
    fn unclosed_display_math_yields_before_a_fence() {
        for md in [
            "$$\nE = mc^2\n\nnot math\n```rust\nfn kept() {}\n```",
            "\\[\na + b\n```rust\nfn kept() {}\n```",
        ] {
            let mut lines = Vec::new();
            push_markdown(&mut lines, md, 60, paint().fg);
            let rendered: String = lines.iter().map(line_text).collect();
            assert!(
                rendered.contains("fn kept"),
                "fence was swallowed by math: {rendered}"
            );
            assert!(
                lines.iter().any(|line| line
                    .spans
                    .iter()
                    .any(|span| span.content.as_ref() == CODE_COPY_ICON)),
                "unclosed math painted the fence as math: {rendered}"
            );
        }
        let mut lines = Vec::new();
        push_markdown(
            &mut lines,
            "$$\nE = mc^2\n\nnot math\n```rust\nfn kept() {}\n```",
            60,
            paint().fg,
        );
        assert!(lines.iter().any(|line| {
            line_text(line).contains("not math")
                && line.spans.iter().any(|span| {
                    span.content.contains("not math") && span.style.fg != Some(paint().yellow)
                })
        }));
    }

    #[test]
    fn heading_and_table_links_stay_clickable_after_clip() {
        let mut lines = Vec::new();
        let (_, links) = push_markdown(
            &mut lines,
            "# Read [Guide](https://example.com/guide)\n\n| [Cell](https://example.com/cell) |\n| --- |\n| x |",
            60,
            paint().fg,
        );
        assert!(links
            .iter()
            .any(|(_, _, _, url)| url == "https://example.com/guide"));
        assert!(links
            .iter()
            .any(|(_, _, _, url)| url == "https://example.com/cell"));

        let mut clipped = Vec::new();
        let (_, clipped_links) = push_markdown(
            &mut clipped,
            "| [Documentation](https://example.com/docs) |\n| --- |\n| z |",
            16,
            paint().fg,
        );
        assert!(
            clipped_links
                .iter()
                .any(|(_, _, _, url)| url == "https://example.com/docs"),
            "clipped table cell dropped its link"
        );
        assert!(clipped.iter().all(|line| line_cols(line) <= 16));
    }

    #[test]
    fn stream_cursor_is_not_parsed_inside_markdown() {
        freeze_anim(Some((true, 0)));
        let mut app = App::demo().expect("demo");
        app.seed_streaming(
            "q",
            "| A | B |\n| --- | --- |\n| 1 | 2 |\n\n```rust\nfn main() {}\n```",
        );
        let rendered = pending_lines(&app, 60);
        freeze_anim(None);
        let texts: Vec<String> = rendered.lines.iter().map(line_text).collect();
        assert!(texts.iter().any(|text| text.contains('▍')));
        assert!(texts.iter().all(|text| {
            !(text.contains('▍')
                && (text.contains('|') || text.contains('┌') || text.contains('└')))
        }));
    }

    #[test]
    fn pending_stream_keeps_the_growing_fence_open() {
        let earlier = format!("```rust\n{}```\n\n", "let a = 1;\n".repeat(20));
        let tail = format!("```rust\n{}", "let b = 2;\n".repeat(20));
        let mut app = App::demo().expect("demo");
        app.seed_streaming("q", &format!("{earlier}{tail}"));
        let rendered = pending_lines(&app, 60);
        let text: String = rendered.lines.iter().map(line_text).collect();
        let a_count = text.matches("let a = 1").count();
        let b_count = text.matches("let b = 2").count();
        assert!(
            a_count <= FOLD_CODE_PREVIEW_LINES,
            "earlier fence should be folded, saw {a_count}"
        );
        assert!(
            b_count > FOLD_CODE_LINES,
            "growing tail should stay visible, saw {b_count}"
        );
    }

    #[test]
    fn finished_stream_fold_shifts_scroll_only_below_the_cut() {
        let body = format!("intro\n\n```rust\n{}```", "let x = 1;\n".repeat(20));

        let mut parked = App::demo().expect("demo");
        parked.seed_streaming("q", &body);
        bind_theme(parked.theme());
        refresh_cache(&mut parked, 60);
        compensate_stream_fold_scroll(&mut parked, 60);
        let idx = parked.messages.len() - 1;
        parked.messages[idx].pending = false;
        parked.stick = false;
        parked.scroll = 0;
        refresh_cache(&mut parked, 60);
        compensate_stream_fold_scroll(&mut parked, 60);
        assert_eq!(parked.scroll, 0);

        let mut reading = App::demo().expect("demo");
        reading.seed_streaming("q", &body);
        bind_theme(reading.theme());
        refresh_cache(&mut reading, 60);
        compensate_stream_fold_scroll(&mut reading, 60);
        let idx = reading.messages.len() - 1;
        reading.messages[idx].pending = false;
        refresh_cache(&mut reading, 60);
        let open = render_message_lines(&reading, idx, 60, true);
        let closed = render_message_lines(&reading, idx, 60, false);
        let delta = open.len().saturating_sub(closed.len());
        assert!(delta > 0);
        let start = CACHE_MSG_STARTS.with(|slot| slot.borrow()[idx]);
        reading.stick = false;
        reading.scroll = start + open.len() - 1;
        compensate_stream_fold_scroll(&mut reading, 60);
        assert_eq!(reading.scroll, start + open.len() - 1 - delta);
    }
}
