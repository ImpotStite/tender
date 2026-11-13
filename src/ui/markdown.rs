mod code;
mod inline;
mod latex;

#[cfg(test)]
pub(super) use code::highlight_code_line;
use code::push_code_line;
pub(super) use inline::inline_spans;
use inline::inline_with_links;
pub(super) use latex::clean_latex_math;

use super::*;

pub(super) const CODE_COPY_ICON: &str = "⧉";
pub(super) const CODE_COPY_DONE: &str = "✓";

fn push_inline_line(
    lines: &mut Vec<Line<'static>>,
    prefix: Vec<Span<'static>>,
    text: &str,
    color: Color,
    links: &mut Vec<(usize, u16, u16, String)>,
) {
    let prefix_w = prefix
        .iter()
        .map(|span| display_width(span.content.as_ref()))
        .sum::<usize>();
    let (inline, found) = inline_with_links(text, color);
    let mut spans = prefix;
    spans.extend(inline);
    let idx = lines.len();
    for (start, end, url) in found {
        links.push((idx, (prefix_w + start) as u16, (prefix_w + end) as u16, url));
    }
    lines.push(Line::from(spans));
}

pub(super) const FOLD_CODE_LINES: usize = 12;

pub(super) fn fence_sizes(body: &str) -> Vec<usize> {
    let mut sizes = Vec::new();
    let mut in_code = false;
    let mut n = 0usize;
    for raw in body.split('\n') {
        if raw.trim_start().starts_with("```") {
            if in_code {
                sizes.push(n);
                in_code = false;
                n = 0;
            } else {
                in_code = true;
                n = 0;
            }
            continue;
        }
        if in_code {
            n += 1;
        }
    }
    if in_code {
        sizes.push(n);
    }
    sizes
}

#[cfg(test)]
pub(super) fn push_markdown(
    lines: &mut Vec<Line<'static>>,
    body: &str,
    width: usize,
    color: Color,
) -> (Vec<(usize, String)>, Vec<(usize, u16, u16, String)>) {
    push_markdown_folded(lines, body, width, color, &[])
}

pub(super) fn push_markdown_folded(
    lines: &mut Vec<Line<'static>>,
    body: &str,
    width: usize,
    color: Color,
    folded_fences: &[usize],
) -> (Vec<(usize, String)>, Vec<(usize, u16, u16, String)>) {
    let mut in_code = false;
    let mut code_lang = String::new();
    let mut code_line_num = 1usize;
    let mut code_header = 0usize;
    let mut code_body: Vec<String> = Vec::new();
    let mut code_blocks = Vec::new();
    let mut links = Vec::new();
    let raw_lines: Vec<&str> = body.split('\n').collect();
    let mut i = 0;
    let mut fence_idx = 0usize;

    while i < raw_lines.len() {
        let raw = raw_lines[i];
        let trimmed = raw.trim_start();

        // 1. Fenced code blocks (```)
        if trimmed.starts_with("```") {
            if !in_code {
                code_lang = trimmed
                    .strip_prefix("```")
                    .unwrap_or("")
                    .trim()
                    .to_lowercase();
                let mut n = 0usize;
                let mut j = i + 1;
                while j < raw_lines.len() && !raw_lines[j].trim_start().starts_with("```") {
                    n += 1;
                    j += 1;
                }
                let collapse = n > FOLD_CODE_LINES && folded_fences.contains(&fence_idx);
                code_line_num = 1;
                code_header = lines.len();
                code_body.clear();
                lines.push(code_header_line(
                    width,
                    &code_lang,
                    false,
                    collapse.then_some(n),
                ));
                if collapse {
                    let inner: Vec<String> = raw_lines[i + 1..j]
                        .iter()
                        .map(|line| (*line).to_string())
                        .collect();
                    code_blocks.push((code_header, inner.join("\n")));
                    fence_idx += 1;
                    i = if j < raw_lines.len() { j + 1 } else { j };
                    continue;
                }
                in_code = true;
            } else {
                let bar_len = (width + 2).saturating_sub(4).max(4);
                lines.push(Line::from(Span::styled(
                    format!("  └{}┘", "─".repeat(bar_len)),
                    Style::default().fg(paint().blue),
                )));
                code_blocks.push((code_header, code_body.join("\n")));
                in_code = false;
                code_lang.clear();
                code_body.clear();
                code_line_num = 1;
                fence_idx += 1;
            }
            i += 1;
            continue;
        }

        if in_code {
            code_body.push(raw.to_string());
            push_code_line(lines, raw, width, &code_lang, code_line_num);
            code_line_num += 1;
            i += 1;
            continue;
        }

        // 2. Block math expressions ($$...$$ or \[...\])
        if trimmed.starts_with("$$") || trimmed.starts_with("\\[") {
            if trimmed.starts_with("$$") && trimmed.len() > 2 && trimmed[2..].contains("$$") {
                let inside = trimmed[2..].trim_end();
                let formula = if let Some(stripped) = inside.strip_suffix("$$") {
                    stripped.trim()
                } else {
                    inside.trim()
                };
                let cleaned = clean_latex_math(formula);
                for row in text::wrap_words(&cleaned, width.saturating_sub(6).max(10)) {
                    lines.push(Line::from(vec![
                        Span::styled("    ", Style::default()),
                        Span::styled(
                            row,
                            Style::default()
                                .fg(paint().yellow)
                                .add_modifier(Modifier::BOLD),
                        ),
                    ]));
                }
                i += 1;
                continue;
            } else if trimmed.starts_with("\\[") && trimmed.ends_with("\\]") && trimmed.len() >= 4 {
                let inside = &trimmed[2..trimmed.len() - 2];
                let cleaned = clean_latex_math(inside.trim());
                for row in text::wrap_words(&cleaned, width.saturating_sub(6).max(10)) {
                    lines.push(Line::from(vec![
                        Span::styled("    ", Style::default()),
                        Span::styled(
                            row,
                            Style::default()
                                .fg(paint().yellow)
                                .add_modifier(Modifier::BOLD),
                        ),
                    ]));
                }
                i += 1;
                continue;
            } else {
                let end_marker = if trimmed.starts_with("$$") {
                    "$$"
                } else {
                    "\\]"
                };
                let mut math_lines = Vec::new();
                let first_content = if trimmed.starts_with("$$") {
                    trimmed[2..].trim()
                } else {
                    trimmed.strip_prefix("\\[").unwrap_or("").trim()
                };
                if !first_content.is_empty() {
                    math_lines.push(first_content.to_string());
                }
                i += 1;
                while i < raw_lines.len() {
                    let line_raw = raw_lines[i];
                    let line_trim = line_raw.trim();
                    if line_trim.ends_with(end_marker) || line_trim == end_marker {
                        let end_content = if line_trim == end_marker {
                            ""
                        } else {
                            line_trim.strip_suffix(end_marker).unwrap_or("").trim()
                        };
                        if !end_content.is_empty() {
                            math_lines.push(end_content.to_string());
                        }
                        i += 1;
                        break;
                    } else {
                        math_lines.push(line_raw.trim().to_string());
                        i += 1;
                    }
                }
                for m_line in math_lines {
                    if m_line.is_empty() {
                        continue;
                    }
                    let cleaned = clean_latex_math(&m_line);
                    for row in text::wrap_words(&cleaned, width.saturating_sub(6).max(10)) {
                        lines.push(Line::from(vec![
                            Span::styled("    ", Style::default()),
                            Span::styled(
                                row,
                                Style::default()
                                    .fg(paint().yellow)
                                    .add_modifier(Modifier::BOLD),
                            ),
                        ]));
                    }
                }
                continue;
            }
        }

        // 3. Markdown tables (| col 1 | col 2 |)
        if is_table_row(raw) {
            let mut table_rows: Vec<Vec<String>> = Vec::new();
            while i < raw_lines.len() && is_table_row(raw_lines[i]) {
                let cells: Vec<String> = raw_lines[i]
                    .trim()
                    .trim_matches('|')
                    .split('|')
                    .map(|s| s.trim().to_string())
                    .collect();
                table_rows.push(cells);
                i += 1;
            }
            render_table(lines, &table_rows, width);
            continue;
        }

        // 3. Headings (# H1 through ###### H6)
        let hashes = trimmed.chars().take_while(|ch| *ch == '#').count();
        if (1..=6).contains(&hashes) && trimmed.chars().nth(hashes) == Some(' ') {
            let heading_text = trimmed[hashes..].trim_start();
            let (icon, style) = match hashes {
                1 => (
                    "  ◈ ",
                    Style::default()
                        .fg(paint().cyan)
                        .add_modifier(Modifier::BOLD),
                ),
                2 => (
                    "  ◆ ",
                    Style::default()
                        .fg(paint().cyan)
                        .add_modifier(Modifier::BOLD),
                ),
                3 => (
                    "  ▶ ",
                    Style::default()
                        .fg(paint().blue)
                        .add_modifier(Modifier::BOLD),
                ),
                4 => (
                    "  ▷ ",
                    Style::default()
                        .fg(paint().yellow)
                        .add_modifier(Modifier::BOLD),
                ),
                _ => (
                    "  · ",
                    Style::default()
                        .fg(paint().purple)
                        .add_modifier(Modifier::BOLD),
                ),
            };
            for (idx, row) in text::wrap_words(heading_text, width.saturating_sub(4))
                .iter()
                .enumerate()
            {
                let pfx = if idx == 0 { icon } else { "    " };
                lines.push(Line::from(vec![
                    Span::styled(pfx, style),
                    Span::styled(row.clone(), style),
                ]));
            }
            if hashes == 1 {
                let hr_len = (display_width(heading_text) + 4)
                    .min(width.saturating_sub(4))
                    .max(8);
                lines.push(Line::from(Span::styled(
                    format!("  {}", "─".repeat(hr_len)),
                    Style::default().fg(paint().cyan),
                )));
            }
            i += 1;
            continue;
        }

        // 4. Horizontal rules / separators (---, ***, ___)
        let trim_full = raw.trim();
        if trim_full.len() >= 3
            && (trim_full == "---"
                || trim_full == "***"
                || trim_full == "___"
                || trim_full.chars().all(|c| c == '-'))
        {
            let hr_len = width.saturating_sub(4).max(8);
            lines.push(Line::from(Span::styled(
                format!("  {}", "─".repeat(hr_len)),
                Style::default().fg(paint().line),
            )));
            i += 1;
            continue;
        }

        // 5. Block quotes (> quote)
        if let Some(quote) = trimmed.strip_prefix("> ") {
            for row in text::wrap_words(quote, width.saturating_sub(4)) {
                push_inline_line(
                    lines,
                    vec![Span::styled("  ▎ ", Style::default().fg(paint().yellow))],
                    &row,
                    paint().muted,
                    &mut links,
                );
            }
            i += 1;
            continue;
        }

        // 6. Checkboxes / task lists (- [ ] or - [x])
        if let Some(rest) = trimmed
            .strip_prefix("- [ ] ")
            .or_else(|| trimmed.strip_prefix("* [ ] "))
        {
            for (idx, row) in text::wrap_words(rest, width.saturating_sub(4))
                .iter()
                .enumerate()
            {
                let prefix = if idx == 0 { "  ☐ " } else { "    " };
                push_inline_line(
                    lines,
                    vec![Span::styled(prefix, Style::default().fg(paint().muted))],
                    row,
                    color,
                    &mut links,
                );
            }
            i += 1;
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- [x] ")
            .or_else(|| trimmed.strip_prefix("- [X] "))
            .or_else(|| trimmed.strip_prefix("* [x] "))
            .or_else(|| trimmed.strip_prefix("* [X] "))
        {
            for (idx, row) in text::wrap_words(rest, width.saturating_sub(4))
                .iter()
                .enumerate()
            {
                let prefix = if idx == 0 { "  ☑ " } else { "    " };
                push_inline_line(
                    lines,
                    vec![Span::styled(
                        prefix,
                        Style::default()
                            .fg(paint().green)
                            .add_modifier(Modifier::BOLD),
                    )],
                    row,
                    color,
                    &mut links,
                );
            }
            i += 1;
            continue;
        }

        // 7. Ordered lists (1. , 2. )
        if let Some((num_dot, rest)) = parse_ordered_list(trimmed) {
            let pfx_str = format!("  {num_dot} ");
            let pfx_w = display_width(&pfx_str);
            for (idx, row) in text::wrap_words(rest, width.saturating_sub(pfx_w))
                .iter()
                .enumerate()
            {
                let prefix = if idx == 0 {
                    Span::styled(
                        pfx_str.clone(),
                        Style::default()
                            .fg(paint().yellow)
                            .add_modifier(Modifier::BOLD),
                    )
                } else {
                    Span::styled(" ".repeat(pfx_w), Style::default())
                };
                push_inline_line(lines, vec![prefix], row, color, &mut links);
            }
            i += 1;
            continue;
        }

        // 8. Unordered lists (- , * , + )
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            for (index, row) in text::wrap_words(rest, width.saturating_sub(4))
                .iter()
                .enumerate()
            {
                let prefix = if index == 0 { "  • " } else { "    " };
                push_inline_line(
                    lines,
                    vec![Span::styled(
                        prefix.to_string(),
                        Style::default().fg(paint().blue),
                    )],
                    row,
                    color,
                    &mut links,
                );
            }
            i += 1;
            continue;
        }

        // 9. Standard paragraph
        if trimmed.is_empty() {
            lines.push(Line::from(""));
        } else {
            for row in text::wrap_words(raw, width) {
                push_inline_line(
                    lines,
                    vec![Span::styled("  ".to_string(), Style::default())],
                    &row,
                    color,
                    &mut links,
                );
            }
        }
        i += 1;
    }

    if in_code {
        let bar_len = (width + 2).saturating_sub(4).max(4);
        lines.push(Line::from(Span::styled(
            format!("  └{}┘", "─".repeat(bar_len)),
            Style::default().fg(paint().blue),
        )));
        code_blocks.push((code_header, code_body.join("\n")));
    }
    (code_blocks, links)
}

fn code_header_line(
    width: usize,
    lang: &str,
    copied: bool,
    folded: Option<usize>,
) -> Line<'static> {
    let badge = if lang.is_empty() {
        " code ".to_string()
    } else {
        format!(" {lang} ")
    };
    let fold = folded.map(|n| format!(" +{n} "));
    let badge_w = display_width(&badge);
    let fold_w = fold.as_ref().map(|text| display_width(text)).unwrap_or(0);
    let icon = if copied {
        CODE_COPY_DONE
    } else {
        CODE_COPY_ICON
    };
    let icon_w = display_width(icon);
    let bar_len = (width + 2)
        .saturating_sub(4 + badge_w + fold_w + 1 + icon_w + 2)
        .max(2);
    let mut spans = vec![
        Span::styled("  ┌─", Style::default().fg(paint().blue)),
        Span::styled(
            badge,
            Style::default()
                .fg(paint().cyan)
                .add_modifier(Modifier::BOLD),
        ),
    ];
    if let Some(fold) = fold {
        spans.push(Span::styled(
            fold,
            Style::default()
                .fg(paint().yellow)
                .add_modifier(Modifier::BOLD),
        ));
    }
    spans.push(Span::styled(
        "─".repeat(bar_len),
        Style::default().fg(paint().blue),
    ));
    spans.push(Span::styled(" ", Style::default().fg(paint().blue)));
    spans.push(Span::styled(
        icon.to_string(),
        Style::default()
            .fg(if copied { paint().green } else { paint().cyan })
            .add_modifier(Modifier::BOLD),
    ));
    spans.push(Span::styled(" ┐", Style::default().fg(paint().blue)));
    Line::from(spans)
}

pub(super) fn parse_ordered_list(s: &str) -> Option<(&str, &str)> {
    let mut split_idx = None;
    for (i, ch) in s.char_indices() {
        if ch == '.' {
            split_idx = Some(i);
            break;
        }
        if !ch.is_ascii_digit() {
            return None;
        }
    }
    let idx = split_idx?;
    if idx == 0 {
        return None;
    }
    let rest = s[idx + 1..].strip_prefix(' ')?;
    Some((&s[..=idx], rest))
}

pub(super) fn is_table_row(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|') && t.ends_with('|') && t.contains('|') && t.len() >= 3
}

pub(super) fn is_table_separator(row: &[String]) -> bool {
    !row.is_empty()
        && row.iter().all(|cell| {
            let trimmed = cell.trim();
            !trimmed.is_empty() && trimmed.chars().all(|c| c == '-' || c == ':' || c == ' ')
        })
}

fn render_table(lines: &mut Vec<Line<'static>>, table_rows: &[Vec<String>], width: usize) {
    if table_rows.is_empty() {
        return;
    }
    let has_sep = table_rows.len() > 1 && is_table_separator(&table_rows[1]);
    let col_count = table_rows.iter().map(|r| r.len()).max().unwrap_or(0);
    if col_count == 0 {
        return;
    }

    let mut col_widths = vec![3usize; col_count];
    for (row_idx, row) in table_rows.iter().enumerate() {
        if has_sep && row_idx == 1 {
            continue;
        }
        for (col_idx, cell) in row.iter().enumerate() {
            if col_idx < col_count {
                col_widths[col_idx] = col_widths[col_idx].max(display_width(cell));
            }
        }
    }

    let border_overhead = 1 + col_count * 3 + 1;
    let avail_for_content = width.saturating_sub(border_overhead).max(col_count * 3);
    let total_content: usize = col_widths.iter().sum();
    if total_content > avail_for_content && total_content > 0 {
        for w in &mut col_widths {
            *w = ((*w * avail_for_content) / total_content).max(3);
        }
    }

    let mut top = "  ┌".to_string();
    for (i, w) in col_widths.iter().enumerate() {
        top.push_str(&"─".repeat(*w + 2));
        if i + 1 < col_count {
            top.push('┬');
        }
    }
    top.push('┐');
    lines.push(Line::from(Span::styled(
        top,
        Style::default().fg(paint().blue),
    )));

    for (row_idx, row) in table_rows.iter().enumerate() {
        if has_sep && row_idx == 1 {
            let mut mid = "  ├".to_string();
            for (i, w) in col_widths.iter().enumerate() {
                mid.push_str(&"─".repeat(*w + 2));
                if i + 1 < col_count {
                    mid.push('┼');
                }
            }
            mid.push('┤');
            lines.push(Line::from(Span::styled(
                mid,
                Style::default().fg(paint().blue),
            )));
            continue;
        }

        let is_header = has_sep && row_idx == 0;
        let mut row_spans = vec![Span::styled("  │", Style::default().fg(paint().blue))];

        for (col_idx, w) in col_widths.iter().enumerate() {
            let cell = row.get(col_idx).map(|s| s.as_str()).unwrap_or("");
            let clipped = clip(cell, *w);
            let cell_w = display_width(&clipped);
            let padding = w.saturating_sub(cell_w);

            let cell_spans = if is_header {
                vec![Span::styled(
                    clipped,
                    Style::default()
                        .fg(paint().cyan)
                        .add_modifier(Modifier::BOLD),
                )]
            } else {
                inline_spans(&clipped, paint().fg)
            };

            row_spans.push(Span::styled(" ", Style::default()));
            row_spans.extend(cell_spans);
            row_spans.push(Span::styled(" ".repeat(padding + 1), Style::default()));
            row_spans.push(Span::styled("│", Style::default().fg(paint().blue)));
        }

        lines.push(Line::from(row_spans));
    }

    let mut bot = "  └".to_string();
    for (i, w) in col_widths.iter().enumerate() {
        bot.push_str(&"─".repeat(*w + 2));
        if i + 1 < col_count {
            bot.push('┴');
        }
    }
    bot.push('┘');
    lines.push(Line::from(Span::styled(
        bot,
        Style::default().fg(paint().blue),
    )));
}

pub(super) fn apply_search_highlight(spans: Vec<Span<'static>>, query: &str) -> Vec<Span<'static>> {
    let query = query.trim();
    if query.is_empty() {
        return spans;
    }
    let mut out = Vec::new();
    for span in spans {
        let content = span.content.to_string();
        let mut cur = 0usize;
        let mut found = false;
        while cur < content.len() {
            let Some((start, end)) = text::find_ignore_case(&content[cur..], query) else {
                break;
            };
            if end <= start {
                break;
            }
            found = true;
            let match_start = cur + start;
            let match_end = cur + end;
            if match_start > cur {
                out.push(Span::styled(
                    content[cur..match_start].to_string(),
                    span.style,
                ));
            }
            out.push(Span::styled(
                content[match_start..match_end].to_string(),
                Style::default()
                    .fg(paint().bg)
                    .bg(paint().yellow)
                    .add_modifier(Modifier::BOLD),
            ));
            cur = match_end;
        }
        if !found {
            out.push(span);
        } else if cur < content.len() {
            out.push(Span::styled(content[cur..].to_string(), span.style));
        }
    }
    out
}
