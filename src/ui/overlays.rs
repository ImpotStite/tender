use ratatui::layout::Margin;
use ratatui::widgets::BorderType;

use super::*;
use crate::app::ChoiceMenu;

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    )
}

/// Clears `rect`, draws a rounded modal over it and returns the area inside the border.
fn modal(frame: &mut Frame, rect: Rect, accent: Color, title: String, hint: &str) -> Rect {
    let title_style = Style::default().fg(accent).add_modifier(Modifier::BOLD);
    let border_color = if accent == paint().red {
        paint().red
    } else {
        paint().line
    };
    let max_title_w = rect.width.saturating_sub(2) as usize;
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color))
        .title(Span::styled(clip(&title, max_title_w), title_style))
        .style(Style::default().bg(paint().surface).fg(paint().fg));
    if !hint.is_empty() {
        block = block.title_bottom(Span::styled(
            clip(hint, max_title_w),
            Style::default().fg(paint().muted),
        ));
    }
    let inner = block.inner(rect);
    frame.render_widget(Clear, rect);
    frame.render_widget(block, rect);
    inner
}

pub(super) fn draw_welcome(frame: &mut Frame, area: Rect, app: &App) {
    let theme = app.theme();
    let card_w = 68.min(area.width.saturating_sub(2)).max(36).min(area.width);
    let card_h = 13.min(area.height).max(1);
    let rect = centered(area, card_w, card_h);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.line))
        .style(Style::default().bg(theme.surface).fg(theme.fg));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.width < 8 || inner.height < 4 {
        return;
    }
    let compact = (inner.height as usize) < 11;
    let pad_w = (inner.width as usize).saturating_sub(4).max(4);
    let model = if app.booting && !app.agent.mode.is_agent() {
        "connecting to model…"
    } else {
        app.model.as_str()
    };
    let status = if app.agent.mode.is_agent() {
        match &app.agent.status {
            crate::harness::types::HarnessStatus::Starting => "agent starting…",
            crate::harness::types::HarnessStatus::Ready { .. } => "agent ready",
            crate::harness::types::HarnessStatus::Busy => "agent running…",
            crate::harness::types::HarnessStatus::Compacting => "agent compacting…",
            crate::harness::types::HarnessStatus::Error(_) => "harness error",
            crate::harness::types::HarnessStatus::Stopped => "agent stopped",
        }
    } else if app.booting {
        "connecting…"
    } else {
        "ready"
    };
    let ws = app.workspace.display().to_string();
    let meta = format!("{status} · {ws}");
    let mut lines = Vec::new();
    if !compact {
        lines.push(Line::from(""));
    }
    lines.push(Line::from(vec![
        Span::styled("  ", Style::default().bg(theme.surface)),
        Span::styled(
            crate::APP_NAME,
            Style::default()
                .fg(theme.cyan)
                .bg(theme.surface)
                .add_modifier(Modifier::BOLD),
        ),
    ]));
    lines.push(Line::from(Span::styled(
        format!("  {}", clip(model, pad_w)),
        Style::default().fg(theme.fg).bg(theme.surface),
    )));
    lines.push(Line::from(Span::styled(
        format!("  {}", clip(&meta, pad_w)),
        Style::default().fg(theme.muted).bg(theme.surface),
    )));
    if !compact {
        lines.push(Line::from(""));
    }
    lines.push(Line::from(Span::styled(
        format!("  {}", "─".repeat(pad_w)),
        Style::default().fg(theme.line).bg(theme.surface),
    )));
    if !compact {
        lines.push(Line::from(""));
    }
    let rows_hints = [
        (
            ("Enter", "Send message", true),
            ("/", "Slash commands", false),
        ),
        (
            ("Shift+Enter", "New line", false),
            ("@", "Attach files", false),
        ),
    ];
    let left_chip_w = 13usize.min(pad_w / 2);
    let right_chip_w = 4usize;
    let left_col_w = (pad_w * 54 / 100).max(left_chip_w + 4).min(pad_w);
    let right_col_w = pad_w.saturating_sub(left_col_w);
    for (left_item, right_item) in rows_hints {
        let mut spans = vec![Span::styled("  ", Style::default().bg(theme.surface))];
        for (idx, ((key, label, primary), chip_w, col_w)) in [
            (left_item, left_chip_w, left_col_w),
            (right_item, right_chip_w, right_col_w),
        ]
        .into_iter()
        .enumerate()
        {
            if col_w == 0 {
                continue;
            }
            let raw = clip(&format!(" {key} "), col_w);
            let chip_style = if primary {
                Style::default()
                    .fg(theme.bg)
                    .bg(theme.cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(theme.fg)
                    .bg(theme.surface_hi)
                    .add_modifier(Modifier::BOLD)
            };
            let raw_w = display_width(&raw);
            let trail = chip_w
                .saturating_sub(raw_w)
                .min(col_w.saturating_sub(raw_w));
            spans.push(Span::styled(raw, chip_style));
            spans.push(Span::styled(
                " ".repeat(trail),
                Style::default().bg(theme.surface),
            ));
            let avail_label = col_w.saturating_sub(raw_w + trail + 1);
            let label_shown = clip(label, avail_label);
            let label_pad = if idx == 0 {
                avail_label.saturating_sub(display_width(&label_shown)) + 1
            } else {
                0
            };
            if avail_label > 0 {
                spans.push(Span::styled(
                    format!(" {label_shown}{}", " ".repeat(label_pad)),
                    Style::default().fg(theme.muted).bg(theme.surface),
                ));
            }
        }
        lines.push(Line::from(spans));
        if !compact {
            lines.push(Line::from(""));
        }
    }
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(theme.surface).fg(theme.fg)),
        inner,
    );
}

pub(super) fn draw_command_list(
    frame: &mut Frame,
    area: Rect,
    app: &mut App,
    suggestions: &[(String, String)],
) {
    let theme = app.theme();
    fill(frame, area, theme.bg);
    let col_area = Rect {
        width: area.width.saturating_sub(1),
        ..area
    };
    if col_area.width < 12 || col_area.height < 5 {
        return;
    }
    let width = col_area.width as usize;
    let header_rows = 3u16;
    let list_area = Rect::new(
        col_area.x,
        col_area.y + header_rows,
        col_area.width,
        col_area.height.saturating_sub(header_rows),
    );
    let visible = list_area.height as usize;
    let selected = app.sug_i.min(suggestions.len().saturating_sub(1));
    let start_idx = if visible > 0 && selected >= visible {
        selected + 1 - visible
    } else {
        0
    };
    let end_idx = (start_idx + visible).min(suggestions.len());
    let range_text = if suggestions.len() > visible && visible > 0 {
        format!("{}-{} of {}", start_idx + 1, end_idx, suggestions.len())
    } else {
        plural(suggestions.len(), "command", "commands")
    };
    let head = line_lr(
        "  Commands",
        Style::default().fg(theme.cyan).add_modifier(Modifier::BOLD),
        &format!("{range_text}  "),
        Style::default().fg(theme.muted),
        width,
    );
    let header_lines = vec![
        Line::from(""),
        head,
        Line::from(Span::styled(
            format!("  {}", "─".repeat(width.saturating_sub(4).max(4))),
            Style::default().fg(theme.line),
        )),
    ];
    frame.render_widget(
        Paragraph::new(header_lines),
        Rect::new(col_area.x, col_area.y, col_area.width, header_rows),
    );

    let label_col = suggestions
        .iter()
        .map(|(name, _)| display_width(name))
        .max()
        .unwrap_or(8)
        .max(10);
    let mut lines = Vec::new();
    for (vis, (index, (name, detail))) in suggestions
        .iter()
        .enumerate()
        .skip(start_idx)
        .take(visible)
        .enumerate()
    {
        let is_sel = index == selected;
        let mark = if is_sel { "  ❯ " } else { "    " };
        let pad = label_col.saturating_sub(display_width(name));
        let desc = clip(detail, width.saturating_sub(label_col + 8));
        let row_bg = if is_sel { theme.surface_hi } else { theme.bg };
        let mark_style = if is_sel {
            Style::default()
                .fg(theme.cyan)
                .bg(row_bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.muted).bg(row_bg)
        };
        let name_style = if is_sel {
            Style::default()
                .fg(theme.cyan)
                .bg(row_bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.fg).bg(row_bg)
        };
        let desc_style = Style::default()
            .fg(if is_sel { theme.fg } else { theme.muted })
            .bg(row_bg);
        let gap_style = Style::default().bg(row_bg);
        let used = display_width(mark) + display_width(name) + pad + 2 + display_width(&desc);
        let trail = width.saturating_sub(used);
        lines.push(Line::from(vec![
            Span::styled(mark, mark_style),
            Span::styled(name.clone(), name_style),
            Span::styled(" ".repeat(pad + 2), gap_style),
            Span::styled(desc, desc_style),
            Span::styled(" ".repeat(trail), gap_style),
        ]));
        app.list_hits.push(crate::app::ClickHit {
            row: list_area.y + vis as u16,
            x: list_area.x,
            width: list_area.width,
            kind: crate::app::ClickKind::Suggestion,
            index,
        });
    }
    frame.render_widget(Paragraph::new(lines), list_area);
    if suggestions.len() > visible && visible > 0 {
        draw_bar(
            frame,
            Rect::new(area.x, list_area.y, area.width, list_area.height),
            start_idx,
            suggestions.len(),
            visible,
            true,
            theme.bg,
        );
    }
}

pub(super) struct DockState<'a> {
    pub suggestions: &'a [(String, String)],
    pub sug_n: usize,
    pub more: bool,
    pub attachments: &'a [(String, bool)],
    pub input_rows: usize,
    pub input_scroll: usize,
}

pub(super) fn draw_dock(
    frame: &mut Frame,
    area: Rect,
    app: &mut App,
    input: &text::InputLayout,
    dock: DockState<'_>,
) {
    let DockState {
        suggestions,
        sug_n,
        more,
        attachments,
        input_rows,
        input_scroll,
    } = dock;
    fill(frame, area, paint().surface);
    let mut y = area.y;
    let sug_start = if suggestions.len() > sug_n && app.sug_i + 1 > sug_n {
        app.sug_i + 1 - sug_n
    } else {
        0
    };
    let footer_y = area.y + area.height.saturating_sub(1);
    for (offset, (name, detail)) in suggestions.iter().skip(sug_start).take(sug_n).enumerate() {
        if y >= footer_y {
            break;
        }
        let index = sug_start + offset;
        let selected = index == app.sug_i;
        let bg = if selected {
            paint().surface_hi
        } else {
            paint().surface
        };
        let marker = if selected { "▌" } else { " " };
        let is_file = name.starts_with('@');
        let tag_color = if is_file { paint().blue } else { paint().cyan };
        let name_style = if selected {
            Style::default().fg(tag_color).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(paint().fg)
        };
        let width = area.width as usize;
        let detail = clip(detail, width.saturating_sub(display_width(name) + 6));
        let line = Line::from(vec![
            Span::styled(format!("  {marker} "), Style::default().fg(tag_color)),
            Span::styled(name.clone(), name_style),
            Span::styled("  ", Style::default()),
            Span::styled(detail, Style::default().fg(paint().muted)),
        ]);
        frame.render_widget(
            Paragraph::new(line).style(Style::default().bg(bg)),
            Rect::new(area.x, y, area.width, 1),
        );
        app.list_hits.push(crate::app::ClickHit {
            row: y,
            x: area.x,
            width: area.width,
            kind: crate::app::ClickKind::Suggestion,
            index,
        });
        y += 1;
    }
    if more && sug_n > 0 && y < footer_y {
        let first = sug_start + 1;
        let last = (sug_start + sug_n).min(suggestions.len());
        let text = clip(
            &format!("    {first}–{last} of {}", suggestions.len()),
            area.width as usize,
        );
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                text,
                Style::default().fg(paint().muted).bg(paint().surface),
            ))),
            Rect::new(area.x, y, area.width, 1),
        );
        y += 1;
    }

    if !attachments.is_empty() && y < footer_y {
        let mut spans = vec![Span::styled("  ", Style::default().bg(paint().surface))];
        let max_w = (area.width as usize).saturating_sub(2);
        let mut used = 2usize;
        for (idx, (label, is_image)) in attachments.iter().enumerate() {
            let tag = if *is_image { "img" } else { "file" };
            let chip = format!(" {tag}: {} ", clip(label, 28));
            let chip_w = display_width(&chip);
            if idx > 0 && used + 1 + chip_w > max_w {
                let extra = format!(" +{}", attachments.len() - idx);
                if used + display_width(&extra) <= max_w {
                    spans.push(Span::styled(
                        extra,
                        Style::default().fg(paint().muted).bg(paint().surface),
                    ));
                }
                break;
            }
            if idx > 0 {
                spans.push(Span::styled(" ", Style::default().bg(paint().surface)));
                used += 1;
            }
            let fg = if *is_image {
                paint().yellow
            } else {
                paint().cyan
            };
            spans.push(Span::styled(
                chip,
                Style::default()
                    .fg(fg)
                    .bg(paint().surface_hi)
                    .add_modifier(Modifier::BOLD),
            ));
            used += chip_w;
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(paint().surface)),
            Rect::new(area.x, y, area.width, 1),
        );
        y += 1;
    }

    let input_focused = !app.modal_open() && !app.search_open;
    let border_color = if input_focused {
        paint().muted
    } else {
        paint().line
    };
    if y < footer_y {
        frame.render_widget(
            Paragraph::new(box_edge(area.width as usize, "╭", "╮", border_color))
                .style(Style::default().bg(paint().surface)),
            Rect::new(area.x, y, area.width, 1),
        );
        y += 1;
    }
    let input_top = y;
    let shown_end = (input_scroll + input_rows).min(input.lines.len());
    let mut drawn = 0usize;
    for (offset, line) in input.lines[input_scroll..shown_end].iter().enumerate() {
        if y >= footer_y {
            break;
        }
        let absolute = input_scroll + offset;
        let rendered = paint_input_line(
            line,
            absolute,
            input,
            app.input.is_empty() && absolute == 0,
            area.width as usize,
            app.input_selection_range(),
            input_focused,
            border_color,
        );
        frame.render_widget(
            Paragraph::new(rendered).style(Style::default().bg(paint().surface_hi)),
            Rect::new(area.x, y, area.width, 1),
        );
        y += 1;
        drawn += 1;
    }
    while drawn < input_rows && y < footer_y {
        let rendered = paint_input_line(
            "",
            usize::MAX,
            input,
            false,
            area.width as usize,
            None,
            input_focused,
            border_color,
        );
        frame.render_widget(
            Paragraph::new(rendered).style(Style::default().bg(paint().surface_hi)),
            Rect::new(area.x, y, area.width, 1),
        );
        y += 1;
        drawn += 1;
    }
    app.input_rect = Rect::new(area.x, input_top, area.width, drawn.max(1) as u16);
    if input.lines.len() > input_rows && app.input_rect.height > 0 {
        app.input_scroll_bar = app.input_rect;
        super::draw_bar(
            frame,
            app.input_rect,
            input_scroll,
            input.lines.len(),
            input_rows,
            true,
            paint().surface_hi,
        );
    } else {
        app.input_scroll_bar = Rect::default();
    }
    if y < footer_y {
        frame.render_widget(
            Paragraph::new(box_edge(area.width as usize, "╰", "╯", border_color))
                .style(Style::default().bg(paint().surface)),
            Rect::new(area.x, y, area.width, 1),
        );
        y += 1;
    }
    while y + 1 < area.y + area.height {
        frame.render_widget(
            Paragraph::new("").style(Style::default().bg(paint().surface)),
            Rect::new(area.x, y, area.width, 1),
        );
        y += 1;
    }
    draw_footer(
        frame,
        Rect::new(area.x, area.y + area.height - 1, area.width, 1),
        app,
    );

    if input_focused {
        let cursor_line = input.cursor_line.saturating_sub(input_scroll);
        if cursor_line < input_rows {
            let x = area.x + 4 + input.cursor_col as u16;
            let cursor_y = input_top + cursor_line as u16;
            if x < area.x + area.width && cursor_y < area.y + area.height - 1 {
                frame.set_cursor_position((x, cursor_y));
            }
        }
    }
}

fn box_edge(width: usize, left: &str, right: &str, border: Color) -> Line<'static> {
    let fill = "─".repeat(width.saturating_sub(display_width(left) + display_width(right)));
    Line::from(Span::styled(
        format!("{left}{fill}{right}"),
        Style::default().fg(border).bg(paint().surface),
    ))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_input_line(
    line: &str,
    absolute: usize,
    input: &text::InputLayout,
    placeholder: bool,
    width: usize,
    selection: Option<(usize, usize)>,
    focused: bool,
    border_color: Color,
) -> Line<'static> {
    let bg = paint().surface_hi;
    let border = Style::default().fg(border_color).bg(bg);
    let prompt_style = if absolute == 0 {
        if focused {
            Style::default()
                .fg(paint().cyan)
                .bg(bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(paint().muted).bg(bg)
        }
    } else {
        Style::default().fg(bg).bg(bg)
    };
    let mut spans = vec![Span::styled("│ ", border), Span::styled("› ", prompt_style)];
    let line_start = input.starts.get(absolute).copied().unwrap_or(0);
    let selected = selection.filter(|(a, b)| *a < *b);
    let show_cursor = focused && absolute == input.cursor_line && blink();
    if placeholder {
        let hint = clip(
            "Type a message, / for commands, or @ for files…",
            width.saturating_sub(6),
        );
        spans.push(Span::styled(
            hint,
            Style::default().fg(paint().muted).bg(bg),
        ));
    } else if selected.is_some() || show_cursor {
        let chars: Vec<char> = line.chars().collect();
        let col = input.cursor_char_col.min(chars.len());
        if chars.is_empty() && show_cursor && selected.is_none() {
            spans.push(Span::styled(
                " ",
                Style::default().fg(paint().bg).bg(paint().cyan),
            ));
        }
        for (i, ch) in chars.iter().enumerate() {
            let idx = line_start + i;
            let in_sel = selected.is_some_and(|(a, b)| idx >= a && idx < b);
            let is_cursor = selected.is_none() && show_cursor && i == col;
            let style = if in_sel || is_cursor {
                Style::default().fg(paint().bg).bg(paint().cyan)
            } else {
                Style::default().fg(paint().fg).bg(bg)
            };
            spans.push(Span::styled(ch.to_string(), style));
        }
        if selected.is_none() && show_cursor && col >= chars.len() && !chars.is_empty() {
            spans.push(Span::styled(
                " ",
                Style::default().fg(paint().bg).bg(paint().cyan),
            ));
        }
    } else {
        spans.push(Span::styled(
            line.to_string(),
            Style::default().fg(paint().fg).bg(bg),
        ));
    }
    let used = spans
        .iter()
        .map(|span| display_width(span.content.as_ref()))
        .sum::<usize>()
        + 1;
    if used < width {
        spans.push(Span::styled(
            " ".repeat(width - used),
            Style::default().bg(bg),
        ));
    }
    spans.push(Span::styled("│", border));
    Line::from(spans)
}

fn tail_window(text: &str, max_w: usize) -> String {
    if display_width(text) <= max_w {
        return text.to_string();
    }
    if max_w == 0 {
        return String::new();
    }
    if max_w == 1 {
        return "…".to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    chars.reverse();
    let mut out = String::new();
    let mut w = 1usize; // reserve 1 col for '…'
    for ch in chars {
        let cw = crate::text::char_width(ch);
        if w + cw > max_w {
            break;
        }
        w += cw;
        out.push(ch);
    }
    let tail: String = out.chars().rev().collect();
    format!("…{tail}")
}

fn draw_footer_stop(frame: &mut Frame, area: Rect, app: &mut App, spin: &str) {
    let theme = app.theme();
    let total_w = area.width as usize;
    let mut speed_info = String::new();
    if let Some(tps) = app.stream_tok_per_sec {
        if app.stream_rate_estimated {
            speed_info.push_str(&format!("~{tps:>5.1} tok/s"));
        } else {
            speed_info.push_str(&format!("{tps:>5.1} tok/s"));
        }
    }
    if let Some(ttft) = app.stream_ttft_ms {
        if !speed_info.is_empty() {
            speed_info.push_str(" · ");
        }
        speed_info.push_str(&format!("TTFT {ttft}ms"));
    }
    let spin_prefix = format!("  {spin} ");
    let stop = " Stop ";
    let stop_w = display_width(stop);
    let hint = if app.interrupt_pending {
        " Enter to confirm"
    } else {
        " Esc"
    };
    let full_right = if app.session_in > 0 || app.session_out > 0 {
        format!(
            " {}  ",
            format_token_usage(app.session_in, app.session_cached, app.session_out)
        )
    } else {
        String::new()
    };

    let mut left = spin_prefix.clone();
    let mut budget = total_w.saturating_sub(display_width(&left) + stop_w);
    if budget >= display_width("Generating…  ") {
        left.push_str("Generating…  ");
        budget = budget.saturating_sub(display_width("Generating…  "));
    }
    if !speed_info.is_empty() && budget >= display_width(&speed_info) + 2 {
        left.push_str(&speed_info);
        left.push_str("  ");
    }

    let after_stop_budget = total_w.saturating_sub(display_width(&left) + stop_w);
    let shown_hint = if after_stop_budget >= display_width(hint) {
        hint
    } else {
        ""
    };
    let rem_for_right = after_stop_budget.saturating_sub(display_width(shown_hint));
    let right = if !full_right.is_empty() && rem_for_right >= display_width(&full_right) {
        full_right
    } else {
        String::new()
    };

    let used = display_width(&left) + stop_w + display_width(shown_hint) + display_width(&right);
    let gap = total_w.saturating_sub(used);
    let mut x = area.x;
    let mut spans = Vec::new();
    let push = |spans: &mut Vec<Span>, x: &mut u16, text: String, style: Style| {
        let w = display_width(&text);
        spans.push(Span::styled(text, style));
        *x = x.saturating_add(w as u16);
    };
    push(
        &mut spans,
        &mut x,
        left,
        Style::default().fg(theme.yellow).bg(theme.surface),
    );
    app.chrome_hits.push(crate::app::ClickHit {
        row: area.y,
        x,
        width: stop_w as u16,
        kind: crate::app::ClickKind::Stop,
        index: 0,
    });
    push(
        &mut spans,
        &mut x,
        stop.to_string(),
        Style::default()
            .fg(theme.bg)
            .bg(theme.red)
            .add_modifier(Modifier::BOLD),
    );
    if !shown_hint.is_empty() {
        push(
            &mut spans,
            &mut x,
            shown_hint.to_string(),
            Style::default().fg(theme.muted).bg(theme.surface),
        );
    }
    push(
        &mut spans,
        &mut x,
        " ".repeat(gap),
        Style::default().bg(theme.surface),
    );
    if !right.is_empty() {
        push(
            &mut spans,
            &mut x,
            right,
            Style::default().fg(theme.muted).bg(theme.surface),
        );
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(theme.surface)),
        area,
    );
}

pub(super) fn draw_footer(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme();
    if app.streaming {
        let spin = pulse();
        draw_footer_stop(frame, area, app, &spin);
        return;
    }
    if app.search_open {
        let total_w = area.width as usize;
        let full_right = if app.session_in > 0 || app.session_out > 0 {
            format!(
                " {}  ",
                format_token_usage(app.session_in, app.session_cached, app.session_out)
            )
        } else {
            String::new()
        };
        let query_trimmed = app.search_query.trim();
        let label = "  Search: ";
        let label_w = display_width(label);
        let mut spans = vec![Span::styled(
            label,
            Style::default()
                .fg(theme.cyan)
                .bg(theme.surface)
                .add_modifier(Modifier::BOLD),
        )];
        let right =
            if !full_right.is_empty() && total_w >= label_w + 18 + display_width(&full_right) {
                full_right
            } else {
                String::new()
            };
        let right_w = display_width(&right);
        if query_trimmed.is_empty() {
            app.search_matches = 0;
            spans.push(Span::styled(
                "▏",
                Style::default().fg(theme.cyan).bg(theme.surface),
            ));
            let placeholder_room = total_w.saturating_sub(label_w + 1 + right_w);
            if placeholder_room > 0 {
                spans.push(Span::styled(
                    clip("Type to search…", placeholder_room),
                    Style::default().fg(theme.muted).bg(theme.surface),
                ));
            }
        } else {
            let match_lines = crate::ui::search_match_lines(app, &app.search_query);
            let n = match_lines.len();
            app.search_matches = n;
            let status_text = if n == 0 {
                "no matches".to_string()
            } else if let Some(pos) = app
                .search_hit
                .and_then(|line| match_lines.iter().position(|&m| m == line))
            {
                format!(
                    "{}/{} {}",
                    pos + 1,
                    n,
                    if n == 1 { "match" } else { "matches" }
                )
            } else {
                plural(n, "match", "matches")
            };
            let status_color = if n == 0 { theme.red } else { theme.cyan };
            let query_room = total_w
                .saturating_sub(label_w + 3 + display_width(&status_text) + right_w)
                .max(4);
            let shown_q = tail_window(&app.search_query, query_room);
            spans.push(Span::styled(
                shown_q,
                Style::default()
                    .fg(theme.fg)
                    .bg(theme.surface)
                    .add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::styled(
                "▏  ",
                Style::default().fg(theme.cyan).bg(theme.surface),
            ));
            spans.push(Span::styled(
                status_text,
                Style::default()
                    .fg(status_color)
                    .bg(theme.surface)
                    .add_modifier(if n == 0 {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            ));
        }
        let hint = "  Enter next · Shift+Enter prev · Esc close";
        let used_left: usize = spans
            .iter()
            .map(|s| display_width(s.content.as_ref()))
            .sum();
        let avail = total_w.saturating_sub(used_left + right_w);
        if avail > 6 {
            spans.push(Span::styled(
                clip(hint, avail),
                Style::default().fg(theme.muted).bg(theme.surface),
            ));
        }
        let total_left: usize = spans
            .iter()
            .map(|s| display_width(s.content.as_ref()))
            .sum();
        let gap = total_w.saturating_sub(total_left + right_w);
        spans.push(Span::styled(
            " ".repeat(gap),
            Style::default().bg(theme.surface),
        ));
        if !right.is_empty() {
            spans.push(Span::styled(
                right,
                Style::default().fg(theme.muted).bg(theme.surface),
            ));
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(Style::default().bg(theme.surface)),
            area,
        );
        return;
    }
    let left = if !app.stick {
        "  Ctrl+End or Esc to return to the bottom".to_string()
    } else {
        String::new()
    };
    if left.is_empty() {
        draw_footer_chips(frame, area, app);
        return;
    }
    let right = if app.session_in > 0 || app.session_out > 0 {
        format!(
            " {}  ",
            format_token_usage(app.session_in, app.session_cached, app.session_out)
        )
    } else {
        String::new()
    };
    let left_room = (area.width as usize).saturating_sub(display_width(&right));
    let line = line_lr(
        &clip(&left, left_room),
        Style::default().fg(theme.muted),
        &right,
        Style::default().fg(theme.muted),
        area.width as usize,
    );
    frame.render_widget(
        Paragraph::new(line).style(Style::default().bg(theme.surface)),
        area,
    );
}

pub(super) fn draw_footer_chips(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme();
    let total_w = area.width as usize;
    let chips = [
        ("ctrl+p", "palette", crate::app::ClickKind::FooterPalette),
        ("f2", "costs", crate::app::ClickKind::FooterStats),
        ("ctrl+o", "sessions", crate::app::ClickKind::FooterSessions),
        ("ctrl+f", "search", crate::app::ClickKind::FooterSearch),
        ("?", "help", crate::app::ClickKind::FooterHelp),
    ];
    let total_chips_w: usize = chips
        .iter()
        .map(|(k, l, _)| display_width(&format!(" {k} ")) + display_width(&format!(" {l}  ")))
        .sum();
    let right = if app.session_in > 0 || app.session_out > 0 {
        let full = format!(
            " {}  ",
            format_token_usage(app.session_in, app.session_cached, app.session_out)
        );
        let short = format!(
            " {} → {}  ",
            crate::app::format_tokens(app.session_in),
            crate::app::format_tokens(app.session_out)
        );
        if 2 + total_chips_w + display_width(&full) <= total_w {
            full
        } else if 2 + total_chips_w + display_width(&short) <= total_w {
            short
        } else if 2 + total_chips_w <= total_w {
            String::new()
        } else if total_w >= display_width(&short) + 28 {
            short
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    let mut spans = vec![Span::styled("  ", Style::default().bg(theme.surface))];
    let mut x = area.x.saturating_add(2);
    let mut used = 2 + display_width(&right);
    for (key, label, kind) in chips {
        let key_s = format!(" {key} ");
        let label_s = format!(" {label}  ");
        let need = display_width(&key_s) + display_width(&label_s);
        if used + need > total_w {
            break;
        }
        app.chrome_hits.push(crate::app::ClickHit {
            row: area.y,
            x,
            width: need as u16,
            kind,
            index: 0,
        });
        spans.push(Span::styled(
            key_s,
            Style::default()
                .fg(theme.fg)
                .bg(theme.surface_hi)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            label_s,
            Style::default().fg(theme.muted).bg(theme.surface),
        ));
        x = x.saturating_add(need as u16);
        used += need;
    }
    spans.push(Span::styled(
        " ".repeat(total_w.saturating_sub(used)),
        Style::default().bg(theme.surface),
    ));
    if !right.is_empty() {
        spans.push(Span::styled(
            right,
            Style::default().fg(theme.muted).bg(theme.surface),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(theme.surface)),
        area,
    );
}

pub(super) fn draw_help(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme();
    let width = 84.min(area.width.saturating_sub(4));
    let inner_width = width.saturating_sub(3) as usize;
    let mut lines = help_lines(inner_width);
    let total = lines.len();
    let height = (total as u16 + 2).min(area.height.saturating_sub(4)).max(5);
    let rect = centered(area, width, height);
    let inner_rows = height.saturating_sub(2) as usize;
    let hint = if total > inner_rows {
        " ↑↓ Scroll · PgUp/PgDn · Esc Close "
    } else {
        " Esc Close "
    };
    app.modal_rect = rect;
    let inner = modal(frame, rect, theme.cyan, " Help ".into(), hint);

    let visible = inner.height as usize;
    let max_scroll = total.saturating_sub(visible);
    if app.help_scroll > max_scroll {
        app.help_scroll = max_scroll;
    }
    let start = app.help_scroll.min(max_scroll);
    let end = (start + visible).min(total);
    lines.drain(end..);
    lines.drain(..start);
    let text_rect = Rect {
        width: inner.width.saturating_sub(u16::from(total > visible)),
        ..inner
    };
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(theme.surface).fg(theme.fg)),
        text_rect,
    );
    if total > visible {
        draw_bar(frame, inner, start, total, visible, true, theme.surface);
    }
}

pub(super) fn draw_palette(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme();
    let p_width = (area.width * 9 / 10).clamp(48, 96).min(area.width);
    let p_height = (area.height * 6 / 10).clamp(12, 24).min(area.height);
    let rect = centered(area, p_width, p_height);
    app.modal_rect = rect;
    let inner = modal(
        frame,
        rect,
        theme.cyan,
        " Action Palette ".into(),
        " ↑/↓ Navigate · Enter Run · Esc Close ",
    )
    .inner(Margin::new(1, 0));
    if inner.width < 10 || inner.height < 4 {
        return;
    }

    let items = app.filtered_palette_items();
    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(2),
    ])
    .split(inner);

    let count_label = if app.palette_input.trim().is_empty() {
        plural(items.len(), "action", "actions")
    } else {
        plural(items.len(), "match", "matches")
    };
    let mut search_spans = vec![Span::styled(
        "❯ ",
        Style::default().fg(theme.cyan).add_modifier(Modifier::BOLD),
    )];
    if app.palette_input.is_empty() {
        search_spans.push(Span::styled("▏", Style::default().fg(theme.cyan)));
        search_spans.push(Span::styled(
            "Filter actions, models, themes…",
            Style::default().fg(theme.muted),
        ));
    } else {
        search_spans.push(Span::styled(
            app.palette_input.clone(),
            Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
        ));
        search_spans.push(Span::styled("▏", Style::default().fg(theme.cyan)));
    }
    let used_search: usize = search_spans
        .iter()
        .map(|s| display_width(s.content.as_ref()))
        .sum();
    let count_w = display_width(&count_label);
    if (chunks[0].width as usize) > used_search + count_w + 1 {
        let gap = (chunks[0].width as usize).saturating_sub(used_search + count_w);
        search_spans.push(Span::raw(" ".repeat(gap)));
        search_spans.push(Span::styled(count_label, Style::default().fg(theme.muted)));
    }
    frame.render_widget(Paragraph::new(Line::from(search_spans)), chunks[0]);

    let sep = Line::from(Span::styled(
        "─".repeat(chunks[1].width as usize),
        Style::default().fg(theme.line),
    ));
    frame.render_widget(Paragraph::new(sep), chunks[1]);

    let max_items = chunks[2].height as usize;
    let has_scroll = items.len() > max_items;
    let list_area = Rect {
        width: chunks[2].width.saturating_sub(u16::from(has_scroll)),
        ..chunks[2]
    };
    let selected = app.palette_selected.min(items.len().saturating_sub(1));
    let start_idx = if selected >= max_items {
        selected + 1 - max_items
    } else {
        0
    };
    let mut lines = Vec::new();
    let row_w = list_area.width as usize;
    let longest = items
        .iter()
        .map(|item| display_width(&item.label))
        .max()
        .unwrap_or(12);
    for (vis, (i, item)) in items
        .iter()
        .enumerate()
        .skip(start_idx)
        .take(max_items)
        .enumerate()
    {
        let vis = vis as u16;
        let is_sel = i == selected;
        let pfx = if is_sel { "❯ " } else { "  " };
        let label_col = (display_width(pfx) + longest + 2).min(row_w.saturating_sub(18).max(12));
        let shown_label = clip(&item.label, label_col.saturating_sub(display_width(pfx)));
        let pad = label_col.saturating_sub(display_width(pfx) + display_width(&shown_label));
        let desc = clip(
            &item.description,
            row_w.saturating_sub(label_col).saturating_sub(1),
        );
        let row_bg = if is_sel {
            theme.surface_hi
        } else {
            theme.surface
        };
        let style = if is_sel {
            Style::default()
                .fg(theme.cyan)
                .bg(row_bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.fg).bg(row_bg)
        };
        let gap_style = Style::default().bg(row_bg);
        let desc_style = Style::default()
            .fg(if is_sel { theme.fg } else { theme.muted })
            .bg(row_bg);
        let used = display_width(pfx) + display_width(&shown_label) + pad + display_width(&desc);
        let trail = row_w.saturating_sub(used);
        lines.push(Line::from(vec![
            Span::styled(pfx, style),
            Span::styled(shown_label, style),
            Span::styled(" ".repeat(pad), gap_style),
            Span::styled(desc, desc_style),
            Span::styled(" ".repeat(trail), gap_style),
        ]));
        app.list_hits.push(crate::app::ClickHit {
            row: list_area.y + vis,
            x: list_area.x,
            width: list_area.width,
            kind: crate::app::ClickKind::Palette,
            index: i,
        });
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            "  No matching actions — press Backspace to clear.",
            Style::default().fg(theme.muted),
        )));
    }
    frame.render_widget(Paragraph::new(lines), list_area);
    if has_scroll {
        draw_bar(
            frame,
            chunks[2],
            start_idx,
            items.len(),
            max_items,
            true,
            theme.surface,
        );
    }
}

#[cfg(test)]
pub(super) fn session_row_line(
    width: usize,
    title: &str,
    count: usize,
    is_active: bool,
    is_selected: bool,
    theme: Theme,
) -> Line<'static> {
    let label = format!("{count} msg");
    session_row_line_with_badge(width, title, &label, is_active, is_selected, None, theme)
}

pub(super) fn session_row_line_with_badge(
    width: usize,
    title: &str,
    right_label: &str,
    is_active: bool,
    is_selected: bool,
    badge: Option<(&str, Color)>,
    theme: Theme,
) -> Line<'static> {
    let row_bg = if is_selected {
        theme.surface_hi
    } else {
        theme.surface
    };
    let cursor_span = if is_selected {
        Span::styled(
            "❯ ",
            Style::default()
                .fg(theme.cyan)
                .bg(row_bg)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled("  ", Style::default().bg(row_bg))
    };
    let mut spans = vec![Span::styled(" ", Style::default().bg(row_bg)), cursor_span];

    if let Some((badge_text, badge_color)) = badge {
        spans.push(Span::styled(
            badge_text.to_string(),
            Style::default().fg(badge_color).bg(row_bg),
        ));
    }

    if is_active {
        spans.push(Span::styled(
            "[active] ",
            Style::default()
                .fg(theme.green)
                .bg(row_bg)
                .add_modifier(Modifier::BOLD),
        ));
    }

    let msg_w = display_width(right_label);
    let prefix_w = 3
        + badge.map_or(0, |(b, _)| display_width(b))
        + if is_active {
            display_width("[active] ")
        } else {
            0
        };
    let max_title_w = width.saturating_sub(prefix_w + msg_w + 2).max(4);
    let title_clipped = clip(title, max_title_w);

    if is_selected {
        spans.push(Span::styled(
            title_clipped,
            Style::default()
                .fg(theme.cyan)
                .bg(row_bg)
                .add_modifier(Modifier::BOLD),
        ));
    } else {
        spans.push(Span::styled(
            title_clipped,
            Style::default().fg(theme.fg).bg(row_bg),
        ));
    }

    let used_w: usize = spans
        .iter()
        .map(|s| display_width(s.content.as_ref()))
        .sum();
    let remaining = width.saturating_sub(used_w + msg_w + 1);
    if remaining >= 1 {
        spans.push(Span::styled(
            " ".repeat(remaining),
            Style::default().bg(row_bg),
        ));
        spans.push(Span::styled(
            right_label.to_string(),
            Style::default().fg(theme.muted).bg(row_bg),
        ));
        let final_used = used_w + remaining + msg_w;
        if final_used < width {
            spans.push(Span::styled(
                " ".repeat(width - final_used),
                Style::default().bg(row_bg),
            ));
        }
    } else if used_w < width {
        spans.push(Span::styled(
            " ".repeat(width - used_w),
            Style::default().bg(row_bg),
        ));
    }

    Line::from(spans)
}

pub(super) fn draw_session_picker(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme();
    let p_width = (area.width * 86 / 100)
        .clamp(54, 120)
        .min(area.width.saturating_sub(4).max(1));
    let p_height = (area.height * 78 / 100)
        .clamp(16, 34)
        .min(area.height.saturating_sub(4).max(1));
    let modal_rect = centered(area, p_width, p_height);
    app.modal_rect = modal_rect;
    let agent_mode = app.agent.mode.is_agent();
    let picker_title = if agent_mode {
        " Agent Sessions "
    } else {
        " Recent Conversations "
    };
    let picker_hint = if agent_mode {
        " ↑/↓ · Enter Load · n New · d Delete · Esc "
    } else {
        " ↑/↓ · Enter Load · n New · r Rename · e Export · d Delete · Esc "
    };
    let inner = modal(
        frame,
        modal_rect,
        theme.cyan,
        picker_title.into(),
        picker_hint,
    )
    .inner(Margin::new(1, 0));
    if inner.width < 20 || inner.height < 4 {
        return;
    }

    let cols = Layout::horizontal([
        Constraint::Percentage(42),
        Constraint::Length(1),
        Constraint::Percentage(57),
    ])
    .split(inner);

    let agent_sessions = if agent_mode {
        app.agent.sessions.clone()
    } else {
        Vec::new()
    };
    let sessions = if agent_mode {
        Vec::new()
    } else {
        app.sessions()
    };
    let count = if agent_mode {
        agent_sessions.len() + 1
    } else {
        sessions.len() + 1
    };
    let selected = app.session_picker_selected.min(count.saturating_sub(1));
    enum PickerRow {
        New,
        Head(&'static str),
        Item(usize),
    }
    let mut rows = vec![PickerRow::New];
    if agent_mode {
        for index in 0..agent_sessions.len() {
            rows.push(PickerRow::Item(index));
        }
    } else {
        let mut last_group = None;
        for (index, item) in sessions.iter().enumerate() {
            let group = crate::history::recency(&item.updated);
            if last_group != Some(group) {
                rows.push(PickerRow::Head(group.label()));
                last_group = Some(group);
            }
            rows.push(PickerRow::Item(index));
        }
    }
    let selected_vis = rows
        .iter()
        .position(|row| match row {
            PickerRow::New => selected == 0,
            PickerRow::Item(index) => selected == index + 1,
            PickerRow::Head(_) => false,
        })
        .unwrap_or(0);
    let visible_rows = cols[0].height as usize;
    let has_scroll = rows.len() > visible_rows;
    let list_col = Rect {
        width: cols[0].width.saturating_sub(u16::from(has_scroll)),
        ..cols[0]
    };
    let start_idx = if selected_vis >= visible_rows {
        selected_vis + 1 - visible_rows
    } else {
        0
    };

    let mut list_lines = Vec::new();
    for vis in 0..visible_rows {
        let i = start_idx + vis;
        if i >= rows.len() {
            break;
        }
        match rows[i] {
            PickerRow::Head(label) => {
                let width = list_col.width as usize;
                let lead = format!(" ── {label} ");
                let fill = width.saturating_sub(display_width(&lead));
                list_lines.push(Line::from(vec![
                    Span::styled(
                        lead,
                        Style::default()
                            .fg(theme.muted)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("─".repeat(fill), Style::default().fg(theme.line)),
                ]));
                continue;
            }
            PickerRow::New => {
                let is_selected = selected == 0;
                let row_bg = if is_selected {
                    theme.surface_hi
                } else {
                    theme.surface
                };
                let marker = if is_selected { "❯ " } else { "  " };
                let label = if agent_mode {
                    "+ New agent session"
                } else {
                    "+ New conversation"
                };
                let used = 1 + display_width(marker) + display_width(label);
                let trail = (list_col.width as usize).saturating_sub(used);
                list_lines.push(Line::from(vec![
                    Span::styled(" ", Style::default().bg(row_bg)),
                    Span::styled(
                        marker,
                        Style::default()
                            .fg(theme.cyan)
                            .bg(row_bg)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        label,
                        Style::default()
                            .fg(theme.green)
                            .bg(row_bg)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(" ".repeat(trail), Style::default().bg(row_bg)),
                ]));
                app.list_hits.push(crate::app::ClickHit {
                    row: list_col.y + vis as u16,
                    x: list_col.x,
                    width: list_col.width,
                    kind: crate::app::ClickKind::Session,
                    index: 0,
                });
                continue;
            }
            PickerRow::Item(index) => {
                let i = index + 1;
                if agent_mode {
                    let s = &agent_sessions[index];
                    let right = if s.tokens_in > 0 || s.tokens_out > 0 {
                        format!(
                            "{} tok",
                            crate::app::format_tokens(s.tokens_in + s.tokens_out)
                        )
                    } else {
                        s.id.chars().take(8).collect()
                    };
                    list_lines.push(session_row_line_with_badge(
                        list_col.width as usize,
                        if s.title.trim().is_empty() {
                            &s.id
                        } else {
                            &s.title
                        },
                        &right,
                        app.agent.session_id.as_deref() == Some(s.id.as_str()),
                        i == selected,
                        Some(("[agent] ", theme.green)),
                        theme,
                    ));
                } else {
                    let item = &sessions[index];
                    let right = format!("{} msg", item.count);
                    list_lines.push(session_row_line_with_badge(
                        list_col.width as usize,
                        &item.title,
                        &right,
                        item.id == app.conv.id,
                        i == selected,
                        Some(("[chat] ", theme.muted)),
                        theme,
                    ));
                }
                app.list_hits.push(crate::app::ClickHit {
                    row: list_col.y + vis as u16,
                    x: list_col.x,
                    width: list_col.width,
                    kind: crate::app::ClickKind::Session,
                    index: i,
                });
            }
        }
    }
    frame.render_widget(Paragraph::new(list_lines), list_col);
    if has_scroll {
        draw_bar(
            frame,
            cols[0],
            start_idx,
            rows.len(),
            visible_rows,
            true,
            theme.surface,
        );
    }

    for y in cols[1].y..cols[1].y + cols[1].height {
        frame.render_widget(
            Paragraph::new(Span::styled("│", Style::default().fg(theme.line))),
            Rect::new(cols[1].x, y, 1, 1),
        );
    }

    let preview_area = cols[2].inner(Margin::new(1, 0));
    let mut preview_lines = Vec::new();
    if let Some(ref conv) = app.session_picker_preview {
        let msg_count = conv
            .messages
            .iter()
            .filter(|e| e.role != crate::history::Role::System)
            .count();
        preview_lines.push(Line::from(vec![Span::styled(
            clip(&conv.title, preview_area.width as usize),
            Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
        )]));
        preview_lines.push(Line::from(vec![
            Span::styled(&conv.model, Style::default().fg(theme.cyan)),
            Span::styled("  ·  ", Style::default().fg(theme.line)),
            Span::styled(
                plural(msg_count, "message", "messages"),
                Style::default().fg(theme.muted),
            ),
            Span::styled("  ·  ", Style::default().fg(theme.line)),
            Span::styled(
                conv.id.chars().take(8).collect::<String>(),
                Style::default().fg(theme.muted),
            ),
        ]));
        if !conv.workspace.is_empty() {
            let max_ws = (preview_area.width as usize).saturating_sub(11);
            preview_lines.push(Line::from(vec![
                Span::styled("Workspace  ", Style::default().fg(theme.muted)),
                Span::styled(clip(&conv.workspace, max_ws), Style::default().fg(theme.fg)),
            ]));
        }
        preview_lines.push(Line::from(Span::styled(
            "─".repeat(preview_area.width as usize),
            Style::default().fg(theme.line),
        )));

        let max_preview_w = (preview_area.width as usize).saturating_sub(3).max(8);
        let recent_entries: Vec<_> = conv
            .messages
            .iter()
            .rev()
            .filter(|e| e.role != crate::history::Role::System)
            .take(6)
            .collect();
        for entry in recent_entries.into_iter().rev() {
            let (role_label, role_color) = match entry.role {
                crate::history::Role::User => ("You", theme.purple),
                crate::history::Role::Assistant => (crate::APP_NAME, theme.cyan),
                _ => ("System", theme.muted),
            };
            preview_lines.push(Line::from(vec![
                Span::styled("▎ ", Style::default().fg(role_color)),
                Span::styled(
                    role_label,
                    Style::default()
                        .fg(if entry.role == crate::history::Role::User {
                            theme.fg
                        } else {
                            role_color
                        })
                        .add_modifier(Modifier::BOLD),
                ),
            ]));
            if entry.role == crate::history::Role::Assistant
                && entry.content.trim().is_empty()
                && !entry.reasoning.trim().is_empty()
            {
                preview_lines.push(Line::from(vec![
                    Span::styled("▎ ", Style::default().fg(role_color)),
                    Span::styled(
                        "(reasoning only)",
                        Style::default()
                            .fg(theme.muted)
                            .add_modifier(Modifier::ITALIC),
                    ),
                ]));
            } else {
                let first_para = entry.content.trim();
                let wrapped = text::wrap_words(first_para, max_preview_w);
                for (w_idx, row) in wrapped.iter().take(2).enumerate() {
                    let shown = if w_idx == 1 && wrapped.len() > 2 {
                        clip(&format!("{row}…"), max_preview_w)
                    } else {
                        row.clone()
                    };
                    preview_lines.push(Line::from(vec![
                        Span::styled("▎ ", Style::default().fg(role_color)),
                        Span::styled(shown, Style::default().fg(theme.fg)),
                    ]));
                }
            }
            preview_lines.push(Line::from(""));
        }
    } else if agent_mode && selected == 0 {
        preview_lines.push(Line::from(Span::styled(
            "New agent session",
            Style::default()
                .fg(theme.green)
                .add_modifier(Modifier::BOLD),
        )));
        preview_lines.push(Line::from(""));
        for row in text::wrap_words(
            "Start a fresh isolated OpenCode session in the current workspace.",
            preview_area.width.max(8) as usize,
        ) {
            preview_lines.push(Line::from(Span::styled(row, Style::default().fg(theme.fg))));
        }
    } else if agent_mode {
        if let Some(s) = selected
            .checked_sub(1)
            .and_then(|idx| agent_sessions.get(idx))
        {
            preview_lines.push(Line::from(Span::styled(
                clip(
                    if s.title.trim().is_empty() {
                        &s.id
                    } else {
                        &s.title
                    },
                    preview_area.width as usize,
                ),
                Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
            )));
            preview_lines.push(Line::from(vec![
                Span::styled(s.id.clone(), Style::default().fg(theme.cyan)),
                Span::styled("  ·  ", Style::default().fg(theme.line)),
                Span::styled(format!("${:.4}", s.cost), Style::default().fg(theme.muted)),
            ]));
            if !s.directory.is_empty() {
                let max_ws = (preview_area.width as usize).saturating_sub(11);
                preview_lines.push(Line::from(vec![
                    Span::styled("Workspace  ", Style::default().fg(theme.muted)),
                    Span::styled(clip(&s.directory, max_ws), Style::default().fg(theme.fg)),
                ]));
            }
        } else {
            preview_lines.push(Line::from(Span::styled(
                "Select an Agent session to resume.",
                Style::default().fg(theme.muted),
            )));
        }
    } else if app.session_picker_selected == 0 {
        preview_lines.push(Line::from(Span::styled(
            "New conversation",
            Style::default()
                .fg(theme.green)
                .add_modifier(Modifier::BOLD),
        )));
        preview_lines.push(Line::from(""));
        for row in text::wrap_words(
            "Start a blank chat. Your current conversation stays saved in history.",
            preview_area.width.max(8) as usize,
        ) {
            preview_lines.push(Line::from(Span::styled(row, Style::default().fg(theme.fg))));
        }
        preview_lines.push(Line::from(""));
        preview_lines.push(Line::from(Span::styled(
            "Press Enter or click to create it.",
            Style::default().fg(theme.muted),
        )));
    } else {
        preview_lines.push(Line::from(Span::styled(
            "Select a conversation to preview.",
            Style::default().fg(theme.muted),
        )));
    }
    frame.render_widget(Paragraph::new(preview_lines), preview_area);

    if let Some(ref title) = app.session_rename {
        let prompt = format!(" {title}▏");
        let box_w = inner.width.clamp(24, 60);
        let rect = Rect::new(
            modal_rect.x + (modal_rect.width.saturating_sub(box_w)) / 2,
            modal_rect.y + modal_rect.height.saturating_sub(4),
            box_w,
            3,
        );
        let inner_rename = modal(
            frame,
            rect,
            theme.yellow,
            " Rename Conversation ".into(),
            " Enter Save · Esc Cancel ",
        );
        frame.render_widget(
            Paragraph::new(clip(&prompt, inner_rename.width as usize))
                .style(Style::default().fg(theme.fg)),
            inner_rename,
        );
    }

    if let Some(ref confirm_id) = app.session_delete_confirm {
        let title = if agent_mode {
            agent_sessions
                .iter()
                .find(|item| &item.id == confirm_id)
                .map(|item| item.title.as_str())
                .unwrap_or("agent session")
        } else {
            sessions
                .iter()
                .find(|item| &item.id == confirm_id)
                .map(|item| item.title.as_str())
                .unwrap_or("conversation")
        };
        let box_w = inner.width.clamp(32, 68);
        let rect = Rect::new(
            modal_rect.x + (modal_rect.width.saturating_sub(box_w)) / 2,
            modal_rect.y + modal_rect.height.saturating_sub(4),
            box_w,
            3,
        );
        let inner_confirm = modal(
            frame,
            rect,
            theme.red,
            " Delete Conversation? ".into(),
            " Enter/Y Delete · Esc/N Cancel ",
        );
        let prompt = format!(
            " Permanently delete “{}”?",
            clip(title, (inner_confirm.width as usize).saturating_sub(26))
        );
        frame.render_widget(
            Paragraph::new(clip(&prompt, inner_confirm.width as usize))
                .style(Style::default().fg(theme.fg)),
            inner_confirm,
        );
    }
}

pub(super) fn draw_stats(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme();
    let s_width = (area.width * 70 / 100).clamp(46, 74).min(area.width);
    let s_height = 20
        .min(area.height.saturating_sub(2))
        .max(10)
        .min(area.height);
    let rect = centered(area, s_width, s_height);
    app.modal_rect = rect;
    let inner = modal(
        frame,
        rect,
        theme.cyan,
        " API Usage & Costs ".into(),
        " Esc or Enter Close ",
    )
    .inner(Margin::new(2, 0));
    if inner.width < 20 || inner.height < 4 {
        return;
    }

    let overrides = app.agent_rt.as_ref().map(|rt| &rt.model_overrides);
    let limit = match overrides {
        Some(ov) => crate::api::context_window_for_with_overrides(&app.model, ov),
        None => crate::app::model_context_limit(&app.model),
    };
    let rates = match overrides {
        Some(ov) => crate::api::rates_for_with_overrides(&app.model, ov),
        None => crate::api::rates_for(&app.model),
    };
    let cost = if app.session_cost > 0.0 || app.session_cost_tracked {
        app.session_cost
    } else {
        crate::app::estimate_cost(
            &app.model,
            app.session_in,
            app.session_out,
            app.session_cached,
        )
    };

    let cache_hit_pct = if app.session_in > 0 {
        ((app.session_cached as f32 / app.session_in as f32) * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    let (gauge_fg, gauge_bg, _) = meter_parts(cache_hit_pct.round() as u32, 10, theme);
    let row_w = inner.width as usize;

    let make_row = |label: &str, val: String, val_color: Color| -> Line<'static> {
        let val_w = display_width(&val);
        let max_label = row_w.saturating_sub(val_w + 2).max(8);
        let shown_label = clip(label, max_label);
        let shown_val = clip(&val, row_w.saturating_sub(display_width(&shown_label) + 1));
        let gap = row_w.saturating_sub(display_width(&shown_label) + display_width(&shown_val));
        Line::from(vec![
            Span::styled(shown_label, Style::default().fg(theme.muted)),
            Span::styled(" ".repeat(gap), Style::default()),
            Span::styled(
                shown_val,
                Style::default().fg(val_color).add_modifier(Modifier::BOLD),
            ),
        ])
    };

    let mut items: Vec<(u8, Line<'static>)> = Vec::new();
    // Priority: 0 = essential, 1 = standard detail, 2 = divider/spacer
    items.push((2, Line::from("")));
    items.push((0, make_row("Active model", app.model.clone(), theme.cyan)));
    items.push((
        1,
        make_row("Reasoning effort", app.effort.clone(), theme.yellow),
    ));
    items.push((
        0,
        make_row(
            "Context window",
            format!("{} tokens", format_int(limit)),
            theme.fg,
        ),
    ));
    items.push((
        2,
        Line::from(Span::styled(
            "─".repeat(row_w),
            Style::default().fg(theme.line),
        )),
    ));
    items.push((
        0,
        make_row(
            "Input tokens",
            format!("{} tokens", format_int(app.session_in)),
            theme.fg,
        ),
    ));
    items.push((
        0,
        make_row(
            "Cached prompt tokens",
            format!("{} tokens", format_int(app.session_cached)),
            theme.green,
        ),
    ));
    let pct_str = format!("  {cache_hit_pct:>5.1}%");
    let gauge_total = display_width(&gauge_fg) + display_width(&gauge_bg) + display_width(&pct_str);
    let gauge_label = clip(
        "Cache hit rate",
        row_w.saturating_sub(gauge_total + 2).max(8),
    );
    let gauge_gap = row_w.saturating_sub(display_width(&gauge_label) + gauge_total);
    items.push((
        1,
        Line::from(vec![
            Span::styled(gauge_label, Style::default().fg(theme.muted)),
            Span::styled(" ".repeat(gauge_gap), Style::default()),
            Span::styled(gauge_fg, Style::default().fg(theme.green)),
            Span::styled(gauge_bg, Style::default().fg(theme.line)),
            Span::styled(
                pct_str,
                Style::default()
                    .fg(theme.green)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
    ));
    items.push((
        0,
        make_row(
            "Output tokens",
            format!("{} tokens", format_int(app.session_out)),
            theme.fg,
        ),
    ));
    items.push((
        2,
        Line::from(Span::styled(
            "─".repeat(row_w),
            Style::default().fg(theme.line),
        )),
    ));

    let tps_str = app
        .stream_tok_per_sec
        .map(|s| format!("{s:.1} tok/s"))
        .unwrap_or_else(|| "—".to_string());
    items.push((1, make_row("Average throughput", tps_str, theme.cyan)));

    let ttft_str = app
        .stream_ttft_ms
        .map(|t| format!("{t} ms"))
        .unwrap_or_else(|| "—".to_string());
    items.push((
        1,
        make_row(
            "Time to first token",
            ttft_str,
            if app.stream_ttft_ms.is_some() {
                theme.fg
            } else {
                theme.muted
            },
        ),
    ));

    let (cost_str, cost_color) = if crate::api::is_free_model(&app.model) && cost == 0.0 {
        ("Free ($0.0000 USD)".to_string(), theme.green)
    } else {
        (format!("${cost:.4} USD"), theme.yellow)
    };
    items.push((0, make_row("Estimated session cost", cost_str, cost_color)));
    if !crate::api::rates_are_known(&app.model) {
        items.push((
            1,
            make_row(
                "Rate source",
                "Unlisted (Qwen estimate)".to_string(),
                theme.muted,
            ),
        ));
    }
    items.push((
        0,
        make_row(
            "Rates (in / cache / out per 1M)",
            format!(
                "{} / {} / {}",
                crate::api::format_per_million(rates.input),
                crate::api::format_per_million(rates.cached),
                crate::api::format_per_million(rates.output),
            ),
            theme.muted,
        ),
    ));
    if let Some(note) = crate::api::rates_note(&app.model) {
        items.push((1, make_row("Pricing note", note, theme.muted)));
    }

    let max_h = inner.height as usize;
    let lines: Vec<Line<'static>> = if items.len() <= max_h {
        items.into_iter().map(|(_, l)| l).collect()
    } else {
        let no_dividers: Vec<(u8, Line<'static>)> =
            items.into_iter().filter(|(p, _)| *p < 2).collect();
        if no_dividers.len() <= max_h {
            no_dividers.into_iter().map(|(_, l)| l).collect()
        } else {
            let mut drop_n = no_dividers.len().saturating_sub(max_h);
            let mut kept = Vec::new();
            for (p, l) in no_dividers {
                if p == 1 && drop_n > 0 {
                    drop_n -= 1;
                    continue;
                }
                kept.push(l);
            }
            kept
        }
    };

    frame.render_widget(Paragraph::new(lines), inner);
}

fn help_lines(width: usize) -> Vec<Line<'static>> {
    let key_w = 16usize.min(width.saturating_sub(10));
    let mut lines = Vec::new();
    let section = |lines: &mut Vec<Line<'static>>, title: &str| {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            format!("  {title}"),
            Style::default()
                .fg(paint().muted)
                .add_modifier(Modifier::BOLD),
        )));
    };
    section(&mut lines, "Keyboard shortcuts");
    for (key, desc) in HELP_KEYS {
        push_help_entry(&mut lines, width, key_w, key, desc, paint().cyan);
    }
    section(&mut lines, "Commands");
    for (name, desc) in COMMANDS {
        push_help_entry(&mut lines, width, key_w, name, desc, paint().cyan);
    }
    push_help_entry(&mut lines, width, key_w, "/quit", "quit", paint().cyan);
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "  Every conversation is saved automatically.",
        Style::default().fg(paint().muted),
    )));
    lines
}

fn push_help_entry(
    lines: &mut Vec<Line<'static>>,
    width: usize,
    key_w: usize,
    key: &str,
    desc: &str,
    color: Color,
) {
    let left = format!("  {key:<key_w$}");
    let left_width = display_width(&left);
    let desc_width = width.saturating_sub(left_width).max(1);
    for (index, row) in text::wrap_words(desc, desc_width).into_iter().enumerate() {
        if index == 0 {
            lines.push(Line::from(vec![
                Span::styled(left.clone(), Style::default().fg(color)),
                Span::styled(row, Style::default().fg(paint().fg)),
            ]));
        } else {
            lines.push(Line::from(vec![
                Span::styled(" ".repeat(left_width), Style::default()),
                Span::styled(row, Style::default().fg(paint().fg)),
            ]));
        }
    }
}

pub(super) fn draw_choice_menu(frame: &mut Frame, area: Rect, app: &mut App) {
    let Some(menu) = app.choice_menu else {
        return;
    };
    let theme = app.theme();
    let items = app.choice_options(menu);
    let title = match menu {
        ChoiceMenu::Model => " Choose Model ".to_string(),
        ChoiceMenu::Effort => " Choose Reasoning Effort ".to_string(),
        ChoiceMenu::Theme => " Choose Theme ".to_string(),
        ChoiceMenu::Permissions => " Choose Agent Permissions ".to_string(),
    };
    let has_filter = menu == ChoiceMenu::Model;
    let extra_rows = if has_filter { 6 } else { 4 };
    let max_height = area.height.saturating_sub(2).max(1);
    let p_height = ((items.len().clamp(3, 12) as u16) + extra_rows).min(max_height);
    let p_width = (area.width * 7 / 10).clamp(44, 84).min(area.width);
    let hint = if has_filter {
        " Type to filter · ↑/↓ · Enter Select · Esc Close "
    } else {
        " ↑/↓ Navigate · Enter Select · Esc Close "
    };
    let rect = centered(area, p_width, p_height);
    app.modal_rect = rect;
    let inner = modal(frame, rect, theme.cyan, title, hint).inner(Margin::new(1, 0));
    if inner.width < 8 || inner.height < 2 {
        return;
    }

    let list_outer = if has_filter && inner.height >= 4 {
        let chunks = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
        ])
        .split(inner);
        let count_text = plural(items.len(), "model", "models");
        let mut filter_spans = vec![Span::styled(
            "❯ ",
            Style::default().fg(theme.cyan).add_modifier(Modifier::BOLD),
        )];
        if app.choice_filter.is_empty() {
            filter_spans.push(Span::styled("▏", Style::default().fg(theme.cyan)));
            filter_spans.push(Span::styled(
                "Filter models…",
                Style::default().fg(theme.muted),
            ));
        } else {
            filter_spans.push(Span::styled(
                app.choice_filter.clone(),
                Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
            ));
            filter_spans.push(Span::styled("▏", Style::default().fg(theme.cyan)));
        }
        let used: usize = filter_spans
            .iter()
            .map(|s| display_width(s.content.as_ref()))
            .sum();
        let count_w = display_width(&count_text);
        if (chunks[0].width as usize) > used + count_w + 1 {
            let gap = (chunks[0].width as usize).saturating_sub(used + count_w);
            filter_spans.push(Span::raw(" ".repeat(gap)));
            filter_spans.push(Span::styled(count_text, Style::default().fg(theme.muted)));
        }
        frame.render_widget(Paragraph::new(Line::from(filter_spans)), chunks[0]);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "─".repeat(chunks[1].width as usize),
                Style::default().fg(theme.line),
            ))),
            chunks[1],
        );
        chunks[2]
    } else {
        inner
    };

    if items.is_empty() {
        let message = match menu {
            ChoiceMenu::Model if !app.choice_filter.is_empty() => {
                "  No models match that filter — press Backspace to clear."
            }
            ChoiceMenu::Model => "  No models are available yet.",
            ChoiceMenu::Effort => "  No effort levels are available.",
            ChoiceMenu::Theme => "  No themes are available.",
            ChoiceMenu::Permissions => "  No permission policies are available.",
        };
        frame.render_widget(
            Paragraph::new(message).style(Style::default().fg(theme.muted)),
            list_outer,
        );
        return;
    }

    let visible = list_outer.height as usize;
    let has_scroll = items.len() > visible;
    let list_area = Rect {
        width: list_outer.width.saturating_sub(u16::from(has_scroll)),
        ..list_outer
    };
    let selected = app.choice_selected.min(items.len() - 1);
    let start = if selected >= visible {
        selected + 1 - visible
    } else {
        0
    };
    let row_w = list_area.width as usize;
    let lines = items
        .iter()
        .enumerate()
        .skip(start)
        .take(visible)
        .map(|(index, (label, _))| {
            let is_selected = index == selected;
            let row_bg = if is_selected {
                theme.surface_hi
            } else {
                theme.surface
            };
            let (base, is_active) = match label.strip_suffix(" (active)") {
                Some(stripped) => (stripped, true),
                None => (label.as_str(), false),
            };
            let marker = if is_selected { "❯ " } else { "  " };
            let badge = if is_active { "✓ active" } else { "" };
            let badge_w = display_width(badge);
            let avail = row_w.saturating_sub(display_width(marker) + badge_w + 2);
            let style = if is_selected {
                Style::default()
                    .fg(theme.cyan)
                    .bg(row_bg)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.fg).bg(row_bg)
            };
            let mut spans = vec![Span::styled(marker, style)];
            let content_w = if let Some((name, desc)) = base.split_once(" — ") {
                let name_clipped = clip(name, avail);
                let name_w = display_width(&name_clipped);
                spans.push(Span::styled(
                    name_clipped,
                    style.add_modifier(Modifier::BOLD),
                ));
                let desc_avail = avail.saturating_sub(name_w);
                let mut total_name_desc = name_w;
                if desc_avail > 4 {
                    let desc_full = clip(&format!(" — {desc}"), desc_avail);
                    total_name_desc += display_width(&desc_full);
                    spans.push(Span::styled(
                        desc_full,
                        Style::default().fg(theme.muted).bg(row_bg),
                    ));
                }
                total_name_desc
            } else {
                let shown = clip(base, avail);
                let w = display_width(&shown);
                spans.push(Span::styled(shown, style));
                w
            };
            let used = display_width(marker) + content_w + badge_w;
            let gap = row_w.saturating_sub(used);
            app.list_hits.push(crate::app::ClickHit {
                row: list_area.y + (index.saturating_sub(start) as u16),
                x: list_area.x,
                width: list_area.width,
                kind: crate::app::ClickKind::Choice,
                index,
            });
            spans.push(Span::styled(" ".repeat(gap), Style::default().bg(row_bg)));
            if is_active {
                spans.push(Span::styled(
                    badge,
                    Style::default()
                        .fg(theme.green)
                        .bg(row_bg)
                        .add_modifier(Modifier::BOLD),
                ));
            }
            Line::from(spans)
        })
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(theme.surface)),
        list_area,
    );
    if has_scroll {
        draw_bar(
            frame,
            list_outer,
            start,
            items.len(),
            visible,
            true,
            theme.surface,
        );
    }
}

pub(super) fn draw_setup(frame: &mut Frame, area: Rect, app: &App) {
    let theme = app.theme();
    let width = 68.min(area.width).max(28);
    let height = 16.min(area.height).max(9);
    let footer = if app.setup_can_cancel {
        " Tab Switch · Enter Save · Esc Cancel "
    } else {
        " Tab Switch · Enter Save · Ctrl+C Quit "
    };
    let inner = modal(
        frame,
        centered(area, width, height),
        theme.cyan,
        " API Configuration ".into(),
        footer,
    )
    .inner(Margin::new(2, 0));
    if inner.width < 8 || inner.height < 6 {
        return;
    }
    let field_width = inner.width.saturating_sub(3) as usize;
    let key_error = !app.setup_error.is_empty() && app.setup_field == 0;
    let endpoint_error = !app.setup_error.is_empty() && app.setup_field == 1;
    let mut lines = vec![
        Line::from(""),
        Line::from(Span::styled(
            "Saved locally in config.json. You can paste into any field.",
            Style::default().fg(theme.muted),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "API key",
            Style::default()
                .fg(if key_error {
                    theme.red
                } else if app.setup_field == 0 {
                    theme.cyan
                } else {
                    theme.muted
                })
                .add_modifier(Modifier::BOLD),
        )),
        setup_field_line(
            &app.setup_key,
            app.setup_key_cursor,
            app.setup_field == 0,
            key_error,
            "Paste your FortyTwo API key…",
            field_width,
            theme,
        ),
    ];
    if key_error {
        lines.push(Line::from(Span::styled(
            format!("  {}", clip(&app.setup_error, field_width)),
            Style::default().fg(theme.red),
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Endpoint",
        Style::default()
            .fg(if endpoint_error {
                theme.red
            } else if app.setup_field == 1 {
                theme.cyan
            } else {
                theme.muted
            })
            .add_modifier(Modifier::BOLD),
    )));
    lines.push(setup_field_line(
        &app.setup_endpoint,
        app.setup_endpoint_cursor,
        app.setup_field == 1,
        endpoint_error,
        "https://api.fortytwo.network/v1…",
        field_width,
        theme,
    ));
    if endpoint_error {
        lines.push(Line::from(Span::styled(
            format!("  {}", clip(&app.setup_error, field_width)),
            Style::default().fg(theme.red),
        )));
    }
    lines.push(Line::from(""));
    if app.setup_env_override {
        lines.push(Line::from(Span::styled(
            "FORTYTWO_API_KEY overrides the saved key.",
            Style::default().fg(theme.yellow),
        )));
    }
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(theme.surface).fg(theme.fg)),
        inner,
    );
}

fn setup_field_line(
    text: &str,
    cursor: usize,
    active: bool,
    has_error: bool,
    placeholder: &str,
    width: usize,
    theme: crate::theme::Theme,
) -> Line<'static> {
    let fill = if active { theme.surface_hi } else { theme.bg };
    let rail_color = if has_error {
        theme.red
    } else if active {
        theme.cyan
    } else {
        theme.line
    };
    let rail_char = if active || has_error { "▎" } else { "│" };
    let rail = Span::styled(rail_char, Style::default().fg(rail_color).bg(fill));
    if text.is_empty() {
        let hint = clip(placeholder, width.saturating_sub(2));
        let pad = width.saturating_sub(display_width(&hint) + 1);
        let cursor_style = if active && super::blink() {
            Style::default().fg(theme.bg).bg(theme.cyan)
        } else {
            Style::default().fg(theme.muted).bg(fill)
        };
        return Line::from(vec![
            rail,
            Span::styled(" ", Style::default().bg(fill)),
            Span::styled(" ", cursor_style),
            Span::styled(hint, Style::default().fg(theme.muted).bg(fill)),
            Span::styled(" ".repeat(pad), Style::default().bg(fill)),
        ]);
    }
    let (shown, cursor) = setup_field_window(text, cursor, width.max(1));
    let chars: Vec<char> = shown.chars().collect();
    let cursor = cursor.min(chars.len());
    let before: String = chars[..cursor].iter().collect();
    let current = chars.get(cursor).copied().unwrap_or(' ');
    let after: String = chars[cursor + usize::from(cursor < chars.len())..]
        .iter()
        .collect();
    let text_style = Style::default().fg(theme.fg).bg(fill);
    let cursor_style = if active && super::blink() {
        Style::default().fg(theme.bg).bg(theme.cyan)
    } else {
        text_style
    };
    Line::from(vec![
        rail,
        Span::styled(" ", text_style),
        Span::styled(before, text_style),
        Span::styled(current.to_string(), cursor_style),
        Span::styled(after, text_style),
    ])
}

fn setup_field_window(text: &str, cursor: usize, width: usize) -> (String, usize) {
    let chars: Vec<char> = text.chars().collect();
    let cursor = cursor.min(chars.len());
    if width == 0 {
        return (String::new(), 0);
    }
    if chars.len() < width {
        let mut shown: String = chars.into_iter().collect();
        shown.push_str(&" ".repeat(width - shown.chars().count()));
        return (shown, cursor);
    }
    let mut start = cursor.saturating_sub(width.saturating_sub(1));
    if start + width > chars.len() + 1 {
        start = (chars.len() + 1).saturating_sub(width);
    }
    let mut shown = String::new();
    let mut local = 0;
    for index in 0..width {
        let source = start + index;
        if source == cursor {
            local = index;
        }
        if source < chars.len() {
            shown.push(chars[source]);
        } else {
            shown.push(' ');
        }
    }
    (shown, local)
}
