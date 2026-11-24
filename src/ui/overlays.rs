use ratatui::layout::Margin;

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

/// Clears `rect`, draws a bordered modal over it and returns the area inside the border.
fn modal(frame: &mut Frame, rect: Rect, accent: Color, title: String, hint: &str) -> Rect {
    let accent_style = Style::default().fg(accent).add_modifier(Modifier::BOLD);
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_style(accent_style)
        .title(Span::styled(title, accent_style))
        .style(Style::default().bg(paint().surface).fg(paint().fg));
    if !hint.is_empty() {
        block = block.title_bottom(Span::styled(
            hint.to_string(),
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
    let card_w = 68.min(area.width.saturating_sub(4)).max(36);
    let card_h = 16.min(area.height.saturating_sub(1)).max(10);
    let rect = Rect::new(
        area.x + (area.width.saturating_sub(card_w)) / 2,
        area.y + (area.height.saturating_sub(card_h)) / 2,
        card_w,
        card_h,
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.line))
        .style(Style::default().bg(theme.surface).fg(theme.fg));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.width < 8 || inner.height < 4 {
        return;
    }
    let model = if app.booting {
        "connecting to model"
    } else {
        app.model.as_str()
    };
    let status = if app.booting { "waiting" } else { "ready" };
    let mut lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled("  ", Style::default().bg(theme.surface)),
            Span::styled(
                crate::APP_NAME,
                Style::default()
                    .fg(theme.cyan)
                    .bg(theme.surface)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(Span::styled(
            format!("  {}", clip(model, inner.width as usize - 2)),
            Style::default().fg(theme.fg).bg(theme.surface),
        )),
        Line::from(Span::styled(
            format!(
                "  {status} · {}",
                clip(
                    &app.workspace.display().to_string(),
                    inner.width as usize - 4
                )
            ),
            Style::default().fg(theme.muted).bg(theme.surface),
        )),
        Line::from(Span::styled(
            format!(
                "  {}",
                "─".repeat((inner.width as usize).saturating_sub(4).max(4))
            ),
            Style::default().fg(theme.line).bg(theme.surface),
        )),
    ];
    let keys = [
        ("enter", "send"),
        ("ctrl+p", "palette"),
        ("f2", "costs"),
        ("?", "help"),
        ("ctrl+o", "sessions"),
        ("ctrl+f", "search"),
    ];
    let chip_w = 10usize;
    let col_w = (inner.width as usize / 2).max(chip_w + 8);
    for pair in keys.chunks(2) {
        let mut spans = Vec::new();
        for (key, label) in pair {
            let raw = format!(" {key} ");
            let pad = chip_w.saturating_sub(display_width(&raw));
            spans.push(Span::styled(
                format!("{raw}{}", " ".repeat(pad)),
                Style::default()
                    .fg(theme.bg)
                    .bg(theme.cyan)
                    .add_modifier(Modifier::BOLD),
            ));
            let rest = col_w.saturating_sub(chip_w);
            let label_text = format!(" {label}");
            let label_pad = rest.saturating_sub(display_width(&label_text));
            spans.push(Span::styled(
                format!("{label_text}{}", " ".repeat(label_pad)),
                Style::default().fg(theme.muted).bg(theme.surface),
            ));
        }
        lines.push(Line::from(spans));
        lines.push(Line::from(""));
    }
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(theme.surface).fg(theme.fg)),
        inner,
    );
}

pub(super) fn draw_command_list(
    frame: &mut Frame,
    area: Rect,
    app: &App,
    suggestions: &[(String, String)],
) {
    let theme = app.theme();
    fill(frame, area, theme.bg);
    let width = (area.width as usize).saturating_sub(4).max(8);
    let mut lines = vec![
        Line::from(""),
        Line::from(Span::styled(
            "  Commands",
            Style::default().fg(theme.cyan).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            format!("  {}", "─".repeat(width.clamp(8, 28))),
            Style::default().fg(theme.line),
        )),
        Line::from(""),
    ];
    let label_col = suggestions
        .iter()
        .map(|(name, _)| display_width(name))
        .max()
        .unwrap_or(8)
        .max(8);
    for (index, (name, detail)) in suggestions.iter().enumerate() {
        let selected = index == app.sug_i;
        let mark = if selected { "❯ " } else { "  " };
        let pad = label_col.saturating_sub(display_width(name));
        let desc = clip(detail, width.saturating_sub(label_col + 6));
        let row_bg = if selected {
            Some(theme.surface_hi)
        } else {
            None
        };
        let mut name_style = if selected {
            Style::default().fg(theme.cyan).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.cyan)
        };
        let mut mark_style = if selected {
            Style::default().fg(theme.cyan).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.muted)
        };
        let mut desc_style = Style::default().fg(if selected { theme.fg } else { theme.muted });
        let mut gap_style = Style::default();
        if let Some(bg) = row_bg {
            name_style = name_style.bg(bg);
            mark_style = mark_style.bg(bg);
            desc_style = desc_style.bg(bg);
            gap_style = gap_style.bg(bg);
        }
        let used = display_width(mark) + display_width(name) + pad + 2 + display_width(&desc);
        let trail = width.saturating_sub(used);
        lines.push(Line::from(vec![
            Span::styled(mark, mark_style),
            Span::styled(name.clone(), name_style),
            Span::styled(" ".repeat(pad + 2), gap_style),
            Span::styled(desc, desc_style),
            Span::styled(" ".repeat(trail), gap_style),
        ]));
        lines.push(Line::from(""));
    }
    frame.render_widget(Paragraph::new(lines), area);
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

    if y < footer_y {
        frame.render_widget(
            Paragraph::new(box_edge(area.width as usize, "╭", "╮"))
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
        );
        frame.render_widget(
            Paragraph::new(rendered).style(Style::default().bg(paint().surface_hi)),
            Rect::new(area.x, y, area.width, 1),
        );
        y += 1;
        drawn += 1;
    }
    while drawn < input_rows && y < footer_y {
        let rendered = paint_input_line("", usize::MAX, input, false, area.width as usize, None);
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
            Paragraph::new(box_edge(area.width as usize, "╰", "╯"))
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

    if !app.help {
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

fn box_edge(width: usize, left: &str, right: &str) -> Line<'static> {
    let fill = "─".repeat(width.saturating_sub(display_width(left) + display_width(right)));
    Line::from(Span::styled(
        format!("{left}{fill}{right}"),
        Style::default().fg(paint().line).bg(paint().surface),
    ))
}

pub(super) fn paint_input_line(
    line: &str,
    absolute: usize,
    input: &text::InputLayout,
    placeholder: bool,
    width: usize,
    selection: Option<(usize, usize)>,
) -> Line<'static> {
    let bg = paint().surface_hi;
    let border = Style::default().fg(paint().line).bg(bg);
    let prompt_color = if absolute == 0 { paint().cyan } else { bg };
    let mut spans = vec![
        Span::styled("│ ", border),
        Span::styled("› ", Style::default().fg(prompt_color).bg(bg)),
    ];
    let line_start = input.starts.get(absolute).copied().unwrap_or(0);
    let selected = selection.filter(|(a, b)| *a < *b);
    if placeholder {
        spans.push(Span::styled(
            "Type a message, / for a command, or @ for a file",
            Style::default().fg(paint().muted).bg(bg),
        ));
    } else if selected.is_some() || (absolute == input.cursor_line && blink()) {
        let chars: Vec<char> = line.chars().collect();
        let col = input.cursor_char_col.min(chars.len());
        if chars.is_empty() && absolute == input.cursor_line && blink() && selected.is_none() {
            spans.push(Span::styled(
                " ",
                Style::default().fg(paint().bg).bg(paint().cyan),
            ));
        }
        for (i, ch) in chars.iter().enumerate() {
            let idx = line_start + i;
            let in_sel = selected.is_some_and(|(a, b)| idx >= a && idx < b);
            let is_cursor =
                selected.is_none() && absolute == input.cursor_line && i == col && blink();
            let style = if in_sel || is_cursor {
                Style::default().fg(paint().bg).bg(paint().cyan)
            } else {
                Style::default().fg(paint().fg).bg(bg)
            };
            spans.push(Span::styled(ch.to_string(), style));
        }
        if selected.is_none()
            && absolute == input.cursor_line
            && blink()
            && col >= chars.len()
            && !chars.is_empty()
        {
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

fn draw_footer_stop(frame: &mut Frame, area: Rect, app: &mut App, dots: &str) {
    let theme = app.theme();
    let mut speed_info = String::new();
    if let Some(tps) = app.stream_tok_per_sec {
        if app.stream_rate_estimated {
            speed_info.push_str(&format!("~{tps:.1} tok/s"));
        } else {
            speed_info.push_str(&format!("{tps:.1} tok/s"));
        }
    }
    if let Some(ttft) = app.stream_ttft_ms {
        if !speed_info.is_empty() {
            speed_info.push_str(" · ");
        }
        speed_info.push_str(&format!("TTFT {ttft}ms"));
    }
    let left = if speed_info.is_empty() {
        format!("  generation{dots}  ")
    } else {
        format!("  generation{dots} ({speed_info})  ")
    };
    let stop = " Stop ";
    let hint = if app.interrupt_pending {
        " Enter to confirm"
    } else {
        " Esc"
    };
    let right = if app.session_cached > 0 {
        format!(
            " {} (cached: {}) → {} ",
            app.session_in, app.session_cached, app.session_out
        )
    } else {
        format!(" {} → {} ", app.session_in, app.session_out)
    };
    let used =
        display_width(&left) + display_width(stop) + display_width(hint) + display_width(&right);
    let gap = (area.width as usize).saturating_sub(used);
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
    let stop_w = display_width(stop);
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
    push(
        &mut spans,
        &mut x,
        hint.to_string(),
        Style::default().fg(theme.muted).bg(theme.surface),
    );
    push(
        &mut spans,
        &mut x,
        " ".repeat(gap),
        Style::default().bg(theme.surface),
    );
    push(
        &mut spans,
        &mut x,
        right,
        Style::default().fg(theme.muted).bg(theme.surface),
    );
    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(theme.surface)),
        area,
    );
}

pub(super) fn draw_footer(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme();
    if app.streaming {
        let dots = pulse();
        draw_footer_stop(frame, area, app, &dots);
        return;
    }
    let left = if app.search_open {
        let match_info = if !app.search_query.trim().is_empty() {
            let n = crate::ui::search_match_lines(app, &app.search_query).len();
            app.search_matches = n;
            format!("({n} matches) ")
        } else {
            app.search_matches = 0;
            String::new()
        };
        format!(
            "  Search: {}▏  {match_info} Enter next · Shift+Enter prev · F3 · Esc",
            app.search_query
        )
    } else if !app.stick {
        "  Ctrl+End or Esc to return to the bottom".to_string()
    } else {
        String::new()
    };
    if left.is_empty() {
        draw_footer_chips(frame, area, app);
        return;
    }
    let right = if app.session_cached > 0 {
        format!(
            " {} (cached: {}) → {} ",
            app.session_in, app.session_cached, app.session_out
        )
    } else {
        format!(" {} → {} ", app.session_in, app.session_out)
    };
    let left_room = (area.width as usize).saturating_sub(display_width(&right));
    let line = line_lr(
        &clip(&left, left_room),
        Style::default().fg(if app.search_open {
            theme.cyan
        } else if app.streaming {
            theme.yellow
        } else {
            theme.muted
        }),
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
    let right = if app.session_cached > 0 {
        format!(
            " {} · cached {} → {} ",
            app.session_in, app.session_cached, app.session_out
        )
    } else if app.session_in > 0 || app.session_out > 0 {
        format!(" {} → {} ", app.session_in, app.session_out)
    } else {
        String::new()
    };
    let chips = [
        ("ctrl+p", "palette", crate::app::ClickKind::FooterPalette),
        ("f2", "costs", crate::app::ClickKind::FooterStats),
        ("ctrl+o", "sessions", crate::app::ClickKind::FooterSessions),
        ("ctrl+f", "search", crate::app::ClickKind::FooterSearch),
        ("?", "help", crate::app::ClickKind::FooterHelp),
    ];
    let mut spans = vec![Span::styled(" ", Style::default().bg(theme.surface))];
    let mut x = area.x.saturating_add(1);
    let mut used = 1 + display_width(&right);
    for (key, label, kind) in chips {
        let key_s = format!(" {key} ");
        let label_s = format!(" {label} ");
        let need = display_width(&key_s) + display_width(&label_s);
        if used + need > area.width as usize {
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
                .fg(theme.bg)
                .bg(theme.cyan)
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
        " ".repeat((area.width as usize).saturating_sub(used)),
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
    let inner_width = width.saturating_sub(2) as usize;
    let mut lines = help_lines(inner_width);
    let height = (lines.len() as u16 + 2)
        .min(area.height.saturating_sub(7))
        .max(3);
    let x = area.x + (area.width - width) / 2;
    let y = area.y + 2;
    let inner_rows = height.saturating_sub(2) as usize;
    let hint = if lines.len() > inner_rows {
        " ↑↓ scroll   esc close "
    } else {
        " esc close "
    };
    app.modal_rect = Rect::new(x, y, width, height);
    let inner = modal(
        frame,
        Rect::new(x, y, width, height),
        theme.cyan,
        " Help ".into(),
        hint,
    );

    let visible = inner.height as usize;
    let max_scroll = lines.len().saturating_sub(visible);
    if app.help_scroll > max_scroll {
        app.help_scroll = max_scroll;
    }
    let start = app.help_scroll.min(max_scroll);
    let end = (start + visible).min(lines.len());
    lines.drain(end..);
    lines.drain(..start);
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(theme.surface).fg(theme.fg)),
        inner,
    );
}

pub(super) fn draw_palette(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme();
    let p_width = (area.width * 9 / 10).clamp(48, 100).min(area.width);
    let p_height = (area.height * 6 / 10).clamp(12, 24).min(area.height);
    app.modal_rect = centered(area, p_width, p_height);
    let inner = modal(
        frame,
        centered(area, p_width, p_height),
        theme.cyan,
        " Action Palette (Ctrl+P) ".into(),
        "",
    )
    .inner(Margin::new(1, 0));
    if inner.width < 10 || inner.height < 4 {
        return;
    }

    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(2),
        Constraint::Length(1),
    ])
    .split(inner);

    let search_line = Line::from(vec![
        Span::styled(
            "> ",
            Style::default()
                .fg(theme.yellow)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            &app.palette_input,
            Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
        ),
        Span::styled("▏", Style::default().fg(theme.cyan)),
    ]);
    frame.render_widget(Paragraph::new(search_line), chunks[0]);

    let sep = Line::from(Span::styled(
        "─".repeat(chunks[1].width as usize),
        Style::default().fg(theme.line),
    ));
    frame.render_widget(Paragraph::new(sep), chunks[1]);

    let items = app.filtered_palette_items();
    let max_items = chunks[2].height as usize;
    let selected = app.palette_selected.min(items.len().saturating_sub(1));
    let start_idx = if selected >= max_items {
        selected + 1 - max_items
    } else {
        0
    };
    let mut lines = Vec::new();
    let row_w = chunks[2].width as usize;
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
        let (fg, bg, bold) = if is_sel {
            (theme.cyan, Some(theme.surface_hi), Modifier::BOLD)
        } else {
            (theme.fg, None, Modifier::empty())
        };
        let mut style = Style::default().fg(fg);
        if let Some(bg) = bg {
            style = style.bg(bg);
        }
        if bold != Modifier::empty() {
            style = style.add_modifier(bold);
        }
        let gap_style = if is_sel {
            Style::default().bg(theme.surface_hi)
        } else {
            Style::default()
        };
        lines.push(Line::from(vec![
            Span::styled(pfx, style),
            Span::styled(shown_label, style),
            Span::styled(" ".repeat(pad), gap_style),
            Span::styled(
                desc,
                Style::default()
                    .fg(theme.muted)
                    .bg(bg.unwrap_or(theme.surface)),
            ),
        ]));
        app.list_hits.push(crate::app::ClickHit {
            row: chunks[2].y + vis,
            x: chunks[2].x,
            width: chunks[2].width,
            kind: crate::app::ClickKind::Palette,
            index: i,
        });
    }
    if lines.is_empty() {
        lines.push(Line::from(Span::styled(
            "  No results.",
            Style::default().fg(theme.muted),
        )));
    }
    frame.render_widget(Paragraph::new(lines), chunks[2]);

    let hint = Line::from(Span::styled(
        "↑/↓ Navigate · Enter Confirm · Esc Close",
        Style::default().fg(theme.muted),
    ));
    frame.render_widget(Paragraph::new(hint), chunks[3]);
}

pub(super) fn session_row_line(
    width: usize,
    title: &str,
    count: usize,
    is_active: bool,
    is_selected: bool,
    theme: Theme,
) -> Line<'static> {
    let cursor_span = if is_selected {
        Span::styled(
            "> ",
            Style::default().fg(theme.cyan).add_modifier(Modifier::BOLD),
        )
    } else {
        Span::raw("  ")
    };
    let mut spans = vec![Span::raw("  "), cursor_span];

    if is_active {
        spans.push(Span::styled(
            "[active] ",
            Style::default()
                .fg(theme.green)
                .add_modifier(Modifier::BOLD),
        ));
    }

    let msg_label = format!("{count} msg");
    let msg_w = display_width(&msg_label);
    let prefix_w = 4 + if is_active {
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
                .bg(theme.surface_hi)
                .add_modifier(Modifier::BOLD),
        ));
    } else {
        spans.push(Span::styled(title_clipped, Style::default().fg(theme.fg)));
    }

    let used_w: usize = spans
        .iter()
        .map(|s| display_width(s.content.as_ref()))
        .sum();
    let remaining = width.saturating_sub(used_w + msg_w + 1);
    if remaining >= 1 {
        spans.push(Span::raw(" ".repeat(remaining)));
        spans.push(Span::styled(msg_label, Style::default().fg(theme.muted)));
    }

    Line::from(spans)
}

pub(super) fn draw_session_picker(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme();
    let p_width = (area.width * 86 / 100)
        .clamp(54, 130)
        .min(area.width.saturating_sub(4).max(1));
    let p_height = (area.height * 78 / 100)
        .clamp(16, 36)
        .min(area.height.saturating_sub(4).max(1));
    let modal_rect = centered(area, p_width, p_height);
    app.modal_rect = modal_rect;
    let inner = modal(
        frame,
        modal_rect,
        theme.cyan,
        " Recent Conversations (Left Arrow / Ctrl+O) ".into(),
        " ↑/↓ · Enter Load · n New · r Rename · e Export · d Delete · Esc ",
    )
    .inner(Margin::new(1, 0));
    if inner.width < 20 || inner.height < 4 {
        return;
    }

    let cols = Layout::horizontal([
        Constraint::Percentage(40),
        Constraint::Length(1),
        Constraint::Percentage(59),
    ])
    .split(inner);

    let sessions = app.sessions();
    let count = sessions.len() + 1;
    let selected = app.session_picker_selected.min(count.saturating_sub(1));
    enum PickerRow {
        New,
        Head(&'static str),
        Item(usize),
    }
    let mut rows = vec![PickerRow::New];
    let mut last_group = None;
    for (index, item) in sessions.iter().enumerate() {
        let group = crate::history::recency(&item.updated);
        if last_group != Some(group) {
            rows.push(PickerRow::Head(group.label()));
            last_group = Some(group);
        }
        rows.push(PickerRow::Item(index));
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
                let width = cols[0].width as usize;
                let lead = format!("── {label} ");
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
                let mut spans = vec![if is_selected {
                    Span::styled(
                        "> ",
                        Style::default().fg(theme.cyan).add_modifier(Modifier::BOLD),
                    )
                } else {
                    Span::raw("  ")
                }];
                let label = "+ New conversation";
                if is_selected {
                    spans.push(Span::styled(
                        label,
                        Style::default()
                            .fg(theme.green)
                            .bg(theme.surface_hi)
                            .add_modifier(Modifier::BOLD),
                    ));
                } else {
                    spans.push(Span::styled(
                        label,
                        Style::default()
                            .fg(theme.green)
                            .add_modifier(Modifier::BOLD),
                    ));
                }
                list_lines.push(Line::from(spans));
                app.list_hits.push(crate::app::ClickHit {
                    row: cols[0].y + vis as u16,
                    x: cols[0].x,
                    width: cols[0].width,
                    kind: crate::app::ClickKind::Session,
                    index: 0,
                });
                continue;
            }
            PickerRow::Item(index) => {
                let i = index + 1;
                let item = &sessions[index];
                list_lines.push(session_row_line(
                    cols[0].width as usize,
                    &item.title,
                    item.count,
                    item.id == app.conv.id,
                    i == selected,
                    theme,
                ));
                app.list_hits.push(crate::app::ClickHit {
                    row: cols[0].y + vis as u16,
                    x: cols[0].x,
                    width: cols[0].width,
                    kind: crate::app::ClickKind::Session,
                    index: i,
                });
            }
        }
    }
    frame.render_widget(Paragraph::new(list_lines), cols[0]);

    for y in cols[1].y..cols[1].y + cols[1].height {
        frame.render_widget(
            Paragraph::new(Span::styled("│", Style::default().fg(theme.line))),
            Rect::new(cols[1].x, y, 1, 1),
        );
    }

    let mut preview_lines = Vec::new();
    if let Some(ref conv) = app.session_picker_preview {
        preview_lines.push(Line::from(vec![
            Span::styled("Title: ", Style::default().fg(theme.muted)),
            Span::styled(
                &conv.title,
                Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
            ),
        ]));
        preview_lines.push(Line::from(vec![
            Span::styled("Model: ", Style::default().fg(theme.muted)),
            Span::styled(&conv.model, Style::default().fg(theme.cyan)),
            Span::styled("  ID: ", Style::default().fg(theme.muted)),
            Span::styled(
                conv.id.chars().take(8).collect::<String>(),
                Style::default().fg(theme.muted),
            ),
            Span::styled(
                format!("  Messages: {}", conv.messages.len()),
                Style::default().fg(theme.muted),
            ),
        ]));
        if !conv.workspace.is_empty() {
            let max_ws = (cols[2].width as usize).saturating_sub(11);
            preview_lines.push(Line::from(vec![
                Span::styled("Workspace: ", Style::default().fg(theme.muted)),
                Span::styled(clip(&conv.workspace, max_ws), Style::default().fg(theme.fg)),
            ]));
        }
        preview_lines.push(Line::from(Span::styled(
            "─".repeat(cols[2].width as usize),
            Style::default().fg(theme.line),
        )));

        let max_preview_w = (cols[2].width as usize).saturating_sub(2);
        for entry in conv.messages.iter().rev().take(6).rev() {
            let (role_label, role_color) = match entry.role {
                crate::history::Role::User => ("User", theme.yellow),
                crate::history::Role::Assistant => ("Assistant", theme.blue),
                _ => ("System", theme.muted),
            };
            preview_lines.push(Line::from(Span::styled(
                format!("[{role_label}]"),
                Style::default().fg(role_color).add_modifier(Modifier::BOLD),
            )));
            let (preview_text, preview_style) = if entry.role == crate::history::Role::Assistant
                && entry.content.trim().is_empty()
                && !entry.reasoning.trim().is_empty()
            {
                (
                    "(reasoning only)",
                    Style::default()
                        .fg(theme.muted)
                        .add_modifier(Modifier::ITALIC),
                )
            } else {
                (
                    entry.content.lines().next().unwrap_or(""),
                    Style::default().fg(theme.fg),
                )
            };
            preview_lines.push(Line::from(Span::styled(
                format!("  {}", clip(preview_text, max_preview_w)),
                preview_style,
            )));
            preview_lines.push(Line::from(""));
        }
    } else if app.session_picker_selected == 0 {
        preview_lines.push(Line::from(Span::styled(
            "New conversation",
            Style::default()
                .fg(theme.green)
                .add_modifier(Modifier::BOLD),
        )));
        preview_lines.push(Line::from(""));
        preview_lines.push(Line::from(Span::styled(
            "Start a blank chat. The current conversation stays saved in history.",
            Style::default().fg(theme.fg),
        )));
        preview_lines.push(Line::from(""));
        preview_lines.push(Line::from(Span::styled(
            "Enter or click to create it.",
            Style::default().fg(theme.muted),
        )));
    } else {
        preview_lines.push(Line::from(Span::styled(
            "Select a session to preview.",
            Style::default().fg(theme.muted),
        )));
    }
    frame.render_widget(Paragraph::new(preview_lines), cols[2]);

    if let Some(ref title) = app.session_rename {
        let prompt = format!(" Rename: {title}▏ ");
        let box_w = inner.width.clamp(20, 60);
        let rect = Rect::new(
            modal_rect.x + (modal_rect.width.saturating_sub(box_w)) / 2,
            modal_rect.y + modal_rect.height.saturating_sub(3),
            box_w,
            3,
        );
        let inner_rename = modal(
            frame,
            rect,
            theme.yellow,
            " Rename conversation ".into(),
            "",
        );
        frame.render_widget(
            Paragraph::new(clip(&prompt, inner_rename.width as usize))
                .style(Style::default().fg(theme.cyan)),
            inner_rename,
        );
    }

    if let Some(ref confirm_id) = app.session_delete_confirm {
        let title = sessions
            .iter()
            .find(|item| &item.id == confirm_id)
            .map(|item| item.title.as_str())
            .unwrap_or("conversation");
        let box_w = inner.width.clamp(24, 68);
        let rect = Rect::new(
            modal_rect.x + (modal_rect.width.saturating_sub(box_w)) / 2,
            modal_rect.y + modal_rect.height.saturating_sub(3),
            box_w,
            3,
        );
        let inner_confirm = modal(frame, rect, theme.red, " Delete conversation? ".into(), "");
        let prompt = format!(
            " Delete \"{}\"? [Enter/y] Confirm · [Esc/n] Cancel",
            clip(title, (inner_confirm.width as usize).saturating_sub(42))
        );
        frame.render_widget(
            Paragraph::new(clip(&prompt, inner_confirm.width as usize))
                .style(Style::default().fg(theme.yellow)),
            inner_confirm,
        );
    }
}

pub(super) fn draw_stats(frame: &mut Frame, area: Rect, app: &mut App) {
    let theme = app.theme();
    let s_width = (area.width * 70 / 100).clamp(46, 80).min(area.width);
    let s_height = area.height.saturating_sub(7).clamp(12, 28);
    let sx = area.x + (area.width.saturating_sub(s_width)) / 2;
    let sy = 2u16;
    app.modal_rect = Rect::new(sx, sy, s_width, s_height);
    let inner = modal(
        frame,
        Rect::new(sx, sy, s_width, s_height),
        theme.purple,
        " API Usage & Costs (F2 / /cost) ".into(),
        " Esc or Enter to close ",
    )
    .inner(Margin::new(2, 0));
    if inner.width < 20 || inner.height < 4 {
        return;
    }

    let limit = crate::app::model_context_limit(&app.model);
    let cost = if app.session_cost > 0.0 {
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
    let cache_filled = ((cache_hit_pct as usize * 10) / 100).min(10);
    let cache_gauge = format!(
        "[{}{}] {:.1}%",
        "█".repeat(cache_filled),
        "░".repeat(10 - cache_filled),
        cache_hit_pct
    );

    let mut lines = Vec::new();
    lines.push(Line::from(""));

    let stat_row = |lines: &mut Vec<Line<'static>>, label: &str, val: String, val_color: Color| {
        let label_w = 32usize.min((inner.width as usize).saturating_sub(12).max(16));
        let shown = clip(label, label_w.saturating_sub(2));
        let pad = label_w.saturating_sub(display_width(&shown));
        lines.push(Line::from(vec![
            Span::styled(shown, Style::default().fg(theme.muted)),
            Span::styled(" ".repeat(pad), Style::default()),
            Span::styled(
                val,
                Style::default().fg(val_color).add_modifier(Modifier::BOLD),
            ),
        ]));
    };

    stat_row(&mut lines, "Active model", app.model.clone(), theme.cyan);
    stat_row(
        &mut lines,
        "Reasoning effort",
        app.effort.clone(),
        theme.yellow,
    );
    stat_row(
        &mut lines,
        "Context window",
        format!("{limit} tokens"),
        theme.fg,
    );
    lines.push(Line::from(Span::styled(
        "─".repeat(inner.width as usize),
        Style::default().fg(theme.line),
    )));

    stat_row(
        &mut lines,
        "Input tokens (total)",
        format!("{} tokens", app.session_in),
        theme.blue,
    );
    stat_row(
        &mut lines,
        "Tokens cached (Prompt)",
        format!("{} tokens", app.session_cached),
        theme.green,
    );
    stat_row(&mut lines, "Cache savings rate", cache_gauge, theme.green);
    stat_row(
        &mut lines,
        "Output tokens (completion)",
        format!("{} tokens", app.session_out),
        theme.purple,
    );
    lines.push(Line::from(Span::styled(
        "─".repeat(inner.width as usize),
        Style::default().fg(theme.line),
    )));

    let tps_str = app
        .stream_tok_per_sec
        .map(|s| format!("{s:.1} tok/s"))
        .unwrap_or_else(|| "N/A".to_string());
    stat_row(&mut lines, "Average throughput", tps_str, theme.cyan);

    let ttft_str = app
        .stream_ttft_ms
        .map(|t| format!("{t} ms"))
        .unwrap_or_else(|| "N/A".to_string());
    stat_row(
        &mut lines,
        "Time to first token (TTFT)",
        ttft_str,
        theme.yellow,
    );

    let rates = crate::api::rates_for(&app.model);
    let cost_str = format!("${cost:.4} USD");
    stat_row(&mut lines, "Estimated total cost", cost_str, theme.yellow);
    if !crate::api::rates_are_known(&app.model) {
        stat_row(
            &mut lines,
            "Rate source",
            "unknown, Qwen estimate".to_string(),
            theme.muted,
        );
    }
    stat_row(
        &mut lines,
        "Input / million",
        crate::api::format_per_million(rates.input),
        theme.yellow,
    );
    stat_row(
        &mut lines,
        "Cached / million",
        crate::api::format_per_million(rates.cached),
        theme.yellow,
    );
    stat_row(
        &mut lines,
        "Output / million",
        crate::api::format_per_million(rates.output),
        theme.yellow,
    );
    if let Some(note) = crate::api::rates_note(&app.model) {
        stat_row(&mut lines, "Pricing", note, theme.muted);
    }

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
        "  every conversation is saved automatically.",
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
        ChoiceMenu::Model if app.choice_filter.is_empty() => {
            " Choose Model · type to filter ".to_string()
        }
        ChoiceMenu::Model => format!(" Choose Model · {} ", app.choice_filter),
        ChoiceMenu::Effort => " Choose Reasoning Effort ".to_string(),
        ChoiceMenu::Theme => " Choose Theme ".to_string(),
    };
    let max_height = area.height.saturating_sub(2).max(1);
    let p_height = ((items.len().min(12) as u16) + 4).min(max_height);
    let p_width = (area.width * 7 / 10).clamp(40, 90).min(area.width);
    let hint = if menu == ChoiceMenu::Model {
        " Type to filter · ↑/↓ · Enter Select · Esc Close "
    } else {
        " ↑/↓ Navigate · Enter Select · Esc Close "
    };
    app.modal_rect = centered(area, p_width, p_height);
    let inner = modal(
        frame,
        centered(area, p_width, p_height),
        theme.cyan,
        title,
        hint,
    );

    if items.is_empty() {
        let message = match menu {
            ChoiceMenu::Model if !app.choice_filter.is_empty() => "No models match that filter.",
            ChoiceMenu::Model => "No models are available yet.",
            ChoiceMenu::Effort => "No effort levels are available.",
            ChoiceMenu::Theme => "No themes are available.",
        };
        frame.render_widget(
            Paragraph::new(message).style(Style::default().fg(theme.muted)),
            inner,
        );
        return;
    }

    let visible = inner.height as usize;
    let selected = app.choice_selected.min(items.len() - 1);
    let start = if selected >= visible {
        selected + 1 - visible
    } else {
        0
    };
    let label_width = (inner.width as usize).saturating_sub(4);
    let lines = items
        .iter()
        .enumerate()
        .skip(start)
        .take(visible)
        .map(|(index, (label, _))| {
            let is_selected = index == selected;
            let marker = if is_selected { "❯ " } else { "  " };
            let style = if is_selected {
                Style::default()
                    .fg(theme.cyan)
                    .bg(theme.surface_hi)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.fg)
            };
            app.list_hits.push(crate::app::ClickHit {
                row: inner.y + (index.saturating_sub(start) as u16),
                x: inner.x,
                width: inner.width,
                kind: crate::app::ClickKind::Choice,
                index,
            });
            Line::from(vec![
                Span::styled(marker, style),
                Span::styled(clip(label, label_width), style),
            ])
        })
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(lines).style(Style::default().bg(theme.surface)),
        inner,
    );
}

pub(super) fn draw_setup(frame: &mut Frame, area: Rect, app: &App) {
    let theme = app.theme();
    let width = 68.min(area.width).max(24);
    let height = 15.min(area.height).max(8);
    let footer = if app.setup_can_cancel {
        " Tab switch · Enter save · Esc cancel "
    } else {
        " Tab switch · Enter save · Ctrl+C quit "
    };
    let inner = modal(
        frame,
        centered(area, width, height),
        theme.cyan,
        " API ".into(),
        footer,
    );
    if inner.width < 8 || inner.height < 6 {
        return;
    }
    let field_width = inner.width.saturating_sub(2) as usize;
    let mut lines = vec![
        Line::from(Span::styled(
            "API key and endpoint, saved locally.",
            Style::default().fg(theme.muted),
        )),
        Line::from(""),
        Line::from(Span::styled(
            "API key",
            Style::default()
                .fg(if app.setup_field == 0 {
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
            field_width,
            theme,
        ),
        Line::from(""),
        Line::from(Span::styled(
            "Endpoint",
            Style::default()
                .fg(if app.setup_field == 1 {
                    theme.cyan
                } else {
                    theme.muted
                })
                .add_modifier(Modifier::BOLD),
        )),
        setup_field_line(
            &app.setup_endpoint,
            app.setup_endpoint_cursor,
            app.setup_field == 1,
            field_width,
            theme,
        ),
        Line::from(""),
    ];
    if app.setup_env_override {
        lines.push(Line::from(Span::styled(
            "FORTYTWO_API_KEY overrides the saved key.",
            Style::default().fg(theme.yellow),
        )));
    }
    if !app.setup_error.is_empty() {
        lines.push(Line::from(Span::styled(
            clip(&app.setup_error, field_width),
            Style::default().fg(theme.red),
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
    width: usize,
    theme: crate::theme::Theme,
) -> Line<'static> {
    let (shown, cursor) = setup_field_window(text, cursor, width.max(1));
    let chars: Vec<char> = shown.chars().collect();
    let cursor = cursor.min(chars.len());
    let before: String = chars[..cursor].iter().collect();
    let current = chars.get(cursor).copied().unwrap_or(' ');
    let after: String = chars[cursor + usize::from(cursor < chars.len())..]
        .iter()
        .collect();
    let fill = if active { theme.surface_hi } else { theme.bg };
    let text_style = Style::default().fg(theme.fg).bg(fill);
    let cursor_style = if active && super::blink() {
        Style::default().fg(theme.bg).bg(theme.cyan)
    } else {
        text_style
    };
    Line::from(vec![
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
