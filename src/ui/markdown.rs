mod code;
mod inline;
mod latex;
mod wrap;

#[cfg(test)]
pub(super) use code::highlight_code_line;
use code::{push_code_line, BlockComment};
#[cfg(test)]
pub(super) use inline::inline_spans;
use inline::inline_with_links;
pub(super) use latex::clean_latex_math;
use wrap::wrap_styled_spans;

use super::*;

pub(super) const CODE_COPY_ICON: &str = "⧉";
pub(super) const CODE_COPY_DONE: &str = "✓";

/// Header line index and source of each rendered code block.
pub(super) type CodeBlocks = Vec<(usize, String)>;
/// Line index, start column, end column and target of each rendered link.
pub(super) type LinkHits = Vec<(usize, u16, u16, String)>;

fn push_wrapped_inline(
    lines: &mut Vec<Line<'static>>,
    first_prefix: Vec<Span<'static>>,
    cont_prefix: Vec<Span<'static>>,
    text: &str,
    wrap_width: usize,
    color: Color,
    links: &mut LinkHits,
) {
    let (inline, found) = inline_with_links(text, color);
    push_prepared_inline(
        lines,
        first_prefix,
        cont_prefix,
        inline,
        found,
        wrap_width,
        links,
    );
}

fn push_prepared_inline(
    lines: &mut Vec<Line<'static>>,
    first_prefix: Vec<Span<'static>>,
    cont_prefix: Vec<Span<'static>>,
    inline: Vec<Span<'static>>,
    found: Vec<(usize, usize, String)>,
    wrap_width: usize,
    links: &mut LinkHits,
) {
    let wrapped = wrap_styled_spans(inline, &found, wrap_width.max(1));
    let first_w = first_prefix
        .iter()
        .map(|span| display_width(span.content.as_ref()))
        .sum::<usize>();
    let cont_w = cont_prefix
        .iter()
        .map(|span| display_width(span.content.as_ref()))
        .sum::<usize>();

    for (row_idx, row) in wrapped.into_iter().enumerate() {
        let (prefix, prefix_w) = if row_idx == 0 {
            (first_prefix.clone(), first_w)
        } else {
            (cont_prefix.clone(), cont_w)
        };
        let line_idx = lines.len();
        for (start, end, url) in row.links {
            links.push((
                line_idx,
                (prefix_w as u16).saturating_add(start),
                (prefix_w as u16).saturating_add(end),
                url,
            ));
        }
        let mut spans = prefix;
        spans.extend(row.spans);
        lines.push(Line::from(spans));
    }
}

fn push_math(lines: &mut Vec<Line<'static>>, formula: &str, width: usize) {
    let style = Style::default()
        .fg(paint().yellow)
        .add_modifier(Modifier::BOLD);
    let cleaned = clean_latex_math(formula.trim());
    for row in text::wrap_words(&cleaned, width.saturating_sub(6).max(10)) {
        lines.push(Line::from(vec![
            Span::raw("    "),
            Span::styled(row, style),
        ]));
    }
}

fn push_code_footer(lines: &mut Vec<Line<'static>>, width: usize) {
    let bar_len = (width + 2).saturating_sub(4).max(4);
    lines.push(Line::from(Span::styled(
        format!("  └{}┘", "─".repeat(bar_len)),
        Style::default().fg(paint().line),
    )));
}

fn parse_task(line: &str) -> Option<(bool, &str)> {
    let rest = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))?;
    if let Some(rest) = rest.strip_prefix("[ ] ") {
        return Some((false, rest));
    }
    rest.strip_prefix("[x] ")
        .or_else(|| rest.strip_prefix("[X] "))
        .map(|rest| (true, rest))
}

pub(super) const FOLD_CODE_LINES: usize = 12;
pub(super) const FOLD_CODE_PREVIEW_LINES: usize = 5;

#[derive(Clone, Copy)]
enum CodeFoldState {
    None,
    Collapsed(usize),
    Expanded,
}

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

pub(crate) fn matching_folded_fences(body: &str, query: &str) -> Vec<usize> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let mut matched = Vec::new();
    let mut in_code = false;
    let mut fence_idx = 0usize;
    let mut count = 0usize;
    let mut buf = String::new();
    for raw in body.split('\n') {
        if raw.trim_start().starts_with("```") {
            if in_code {
                if count > FOLD_CODE_LINES && text::find_ignore_case(&buf, query).is_some() {
                    matched.push(fence_idx);
                }
                fence_idx += 1;
                in_code = false;
                count = 0;
                buf.clear();
            } else {
                in_code = true;
                count = 0;
                buf.clear();
            }
            continue;
        }
        if in_code {
            count += 1;
            buf.push_str(raw);
            buf.push('\n');
        }
    }
    if in_code && count > FOLD_CODE_LINES && text::find_ignore_case(&buf, query).is_some() {
        matched.push(fence_idx);
    }
    matched
}

#[cfg(test)]
pub(super) fn push_markdown(
    lines: &mut Vec<Line<'static>>,
    body: &str,
    width: usize,
    color: Color,
) -> (CodeBlocks, LinkHits) {
    let (blocks, links, _) = push_markdown_folded(lines, body, width, color, &[], true, None);
    (blocks, links)
}

pub(super) fn push_markdown_folded(
    lines: &mut Vec<Line<'static>>,
    body: &str,
    width: usize,
    color: Color,
    folded_fences: &[usize],
    allow_fold: bool,
    live_fence: Option<usize>,
) -> (CodeBlocks, LinkHits, Vec<(usize, usize)>) {
    let mut in_code = false;
    let mut code_lang = String::new();
    let mut code_line_num = 1usize;
    let mut code_digits = 3usize;
    let mut code_header = 0usize;
    let mut code_comment_state = BlockComment::None;
    let mut code_body: Vec<String> = Vec::new();
    let mut code_blocks = Vec::new();
    let mut links = Vec::new();
    let mut fold_bars = Vec::new();
    let raw_lines: Vec<&str> = body.split('\n').collect();
    let mut i = 0;
    let mut fence_idx = 0usize;

    while i < raw_lines.len() {
        let raw = raw_lines[i];
        let trimmed = raw.trim_start();

        // Fenced code blocks (```)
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
                let foldable = allow_fold && n > FOLD_CODE_LINES && live_fence != Some(fence_idx);
                let collapse = foldable && folded_fences.contains(&fence_idx);
                let shown = FOLD_CODE_PREVIEW_LINES.min(n);
                let hidden = n.saturating_sub(shown);
                let fold_state = if collapse {
                    CodeFoldState::Collapsed(hidden)
                } else if foldable {
                    CodeFoldState::Expanded
                } else {
                    CodeFoldState::None
                };
                code_line_num = 1;
                code_digits = n.max(1).to_string().len().max(3);
                code_header = lines.len();
                code_comment_state = BlockComment::None;
                code_body.clear();
                lines.push(code_header_line(width, &code_lang, false, fold_state));
                if collapse {
                    let inner: Vec<String> = raw_lines[i + 1..j]
                        .iter()
                        .map(|line| (*line).to_string())
                        .collect();
                    for preview_raw in &inner[..shown] {
                        push_code_line(
                            lines,
                            preview_raw,
                            width,
                            &code_lang,
                            code_line_num,
                            code_digits,
                            &mut code_comment_state,
                        );
                        code_line_num += 1;
                    }
                    fold_bars.push((lines.len(), fence_idx));
                    push_code_fold_bar(lines, width, hidden, code_digits);
                    push_code_footer(lines, width);
                    code_blocks.push((code_header, inner.join("\n")));
                    fence_idx += 1;
                    i = if j < raw_lines.len() { j + 1 } else { j };
                    continue;
                }
                in_code = true;
            } else {
                push_code_footer(lines, width);
                code_blocks.push((code_header, code_body.join("\n")));
                in_code = false;
                fence_idx += 1;
            }
            i += 1;
            continue;
        }

        if in_code {
            code_body.push(raw.to_string());
            push_code_line(
                lines,
                raw,
                width,
                &code_lang,
                code_line_num,
                code_digits,
                &mut code_comment_state,
            );
            code_line_num += 1;
            i += 1;
            continue;
        }

        // Block math expressions ($$...$$ or \[...\])
        let math_open = trimmed
            .strip_prefix("$$")
            .map(|rest| (rest, "$$"))
            .or_else(|| trimmed.strip_prefix("\\[").map(|rest| (rest, "\\]")));
        if let Some((rest, end_marker)) = math_open {
            if let Some(end) = rest.find(end_marker) {
                push_math(lines, &rest[..end], width);
                i += 1;
                continue;
            }
            if !rest.trim().is_empty() {
                push_math(lines, rest, width);
            }
            i += 1;
            while i < raw_lines.len() {
                let line = raw_lines[i].trim();
                // An unclosed display-math block must not swallow the rest of the message.
                if line.is_empty() || line.starts_with("```") {
                    break;
                }
                i += 1;
                let (formula, closed) = match line.strip_suffix(end_marker) {
                    Some(formula) => (formula, true),
                    None => (line, false),
                };
                if !formula.trim().is_empty() {
                    push_math(lines, formula, width);
                }
                if closed {
                    break;
                }
            }
            continue;
        }

        // Markdown tables (| col 1 | col 2 |)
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
            render_table(lines, &table_rows, width, &mut links);
            continue;
        }

        // Headings (# H1 through ###### H6)
        let hashes = trimmed.chars().take_while(|ch| *ch == '#').count();
        if (1..=6).contains(&hashes) && trimmed.chars().nth(hashes) == Some(' ') {
            let heading_text = trimmed[hashes..].trim_start();
            let (icon, color) = match hashes {
                1 => ("  ◈ ", paint().cyan),
                2 => ("  ◆ ", paint().cyan),
                3 => ("  ▶ ", paint().blue),
                4 => ("  ▷ ", paint().yellow),
                _ => ("  · ", paint().purple),
            };
            let icon_style = Style::default().fg(color).add_modifier(Modifier::BOLD);
            let (mut inline, found) = inline_with_links(heading_text, color);
            for span in &mut inline {
                let is_link = span.style.add_modifier.contains(Modifier::UNDERLINED);
                let is_code = span.style.bg.is_some();
                let is_url = span.style.fg == Some(paint().muted) && !is_link;
                span.style = span.style.add_modifier(Modifier::BOLD);
                if !is_link && !is_code && !is_url {
                    span.style = span.style.fg(color);
                }
            }
            let icon_span = Span::styled(icon, icon_style);
            let icon_w = display_width(icon_span.content.as_ref());
            push_prepared_inline(
                lines,
                vec![icon_span],
                vec![Span::styled(" ".repeat(icon_w), icon_style)],
                inline,
                found,
                width.saturating_sub(icon_w).max(1),
                &mut links,
            );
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

        // Horizontal rules / separators (---, ***, ___)
        let trim_full = raw.trim();
        if trim_full.len() >= 3
            && ['-', '*', '_']
                .iter()
                .any(|&mark| trim_full.chars().all(|c| c == mark))
        {
            let hr_len = width.saturating_sub(4).max(8);
            lines.push(Line::from(Span::styled(
                format!("  {}", "─".repeat(hr_len)),
                Style::default().fg(paint().line),
            )));
            i += 1;
            continue;
        }

        // Block quotes (> quote)
        if let Some(quote) = trimmed.strip_prefix("> ") {
            let rail = vec![Span::styled("  ▎ ", Style::default().fg(paint().yellow))];
            push_wrapped_inline(
                lines,
                rail.clone(),
                rail,
                quote,
                width.saturating_sub(4),
                paint().muted,
                &mut links,
            );
            i += 1;
            continue;
        }

        // Checkboxes / task lists (- [ ] or - [x])
        if let Some((checked, rest)) = parse_task(trimmed) {
            let (icon, style) = if checked {
                (
                    "  ☑ ",
                    Style::default()
                        .fg(paint().green)
                        .add_modifier(Modifier::BOLD),
                )
            } else {
                ("  ☐ ", Style::default().fg(paint().muted))
            };
            push_wrapped_inline(
                lines,
                vec![Span::styled(icon, style)],
                vec![Span::styled("    ", style)],
                rest,
                width.saturating_sub(4),
                color,
                &mut links,
            );
            i += 1;
            continue;
        }

        // Ordered lists (1. , 2. )
        if let Some((num_dot, rest)) = parse_ordered_list(trimmed) {
            let pfx_str = format!("  {num_dot} ");
            let pfx_w = display_width(&pfx_str);
            push_wrapped_inline(
                lines,
                vec![Span::styled(
                    pfx_str,
                    Style::default()
                        .fg(paint().yellow)
                        .add_modifier(Modifier::BOLD),
                )],
                vec![Span::styled(" ".repeat(pfx_w), Style::default())],
                rest,
                width.saturating_sub(pfx_w),
                color,
                &mut links,
            );
            i += 1;
            continue;
        }

        // Unordered lists (- , * , + )
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            push_wrapped_inline(
                lines,
                vec![Span::styled(
                    "  • ".to_string(),
                    Style::default().fg(paint().blue),
                )],
                vec![Span::styled(
                    "    ".to_string(),
                    Style::default().fg(paint().blue),
                )],
                rest,
                width.saturating_sub(4),
                color,
                &mut links,
            );
            i += 1;
            continue;
        }

        // Standard paragraph
        if trimmed.is_empty() {
            lines.push(Line::from(""));
        } else {
            let indent = vec![Span::styled("  ".to_string(), Style::default())];
            push_wrapped_inline(lines, indent.clone(), indent, raw, width, color, &mut links);
        }
        i += 1;
    }

    if in_code {
        push_code_footer(lines, width);
        code_blocks.push((code_header, code_body.join("\n")));
    }
    (code_blocks, links, fold_bars)
}

fn push_code_fold_bar(lines: &mut Vec<Line<'static>>, width: usize, hidden: usize, digits: usize) {
    let surface = paint().surface;
    let gutter = format!("{:>digits$} │ ", "…");
    let gutter_w = display_width(&gutter);
    let avail = width.saturating_sub(4 + gutter_w).max(1);
    let label = clip(
        &format!(
            "▸ {} (click to expand)",
            plural(hidden, "more line", "more lines")
        ),
        avail,
    );
    let used = 4 + gutter_w + display_width(&label);
    let fill = (width + 1).saturating_sub(used);
    let mut spans = vec![
        Span::raw("  "),
        Span::styled("│ ", Style::default().fg(paint().line).bg(surface)),
        Span::styled(gutter, Style::default().fg(paint().muted).bg(surface)),
        Span::styled(
            label,
            Style::default()
                .fg(paint().yellow)
                .bg(surface)
                .add_modifier(Modifier::BOLD),
        ),
    ];
    if fill > 0 {
        spans.push(Span::styled(" ".repeat(fill), Style::default().bg(surface)));
    }
    spans.push(Span::styled(
        "│",
        Style::default().fg(paint().line).bg(surface),
    ));
    lines.push(Line::from(spans));
}

fn code_header_line(
    width: usize,
    lang: &str,
    copied: bool,
    fold_state: CodeFoldState,
) -> Line<'static> {
    let icon = if copied {
        CODE_COPY_DONE
    } else {
        CODE_COPY_ICON
    };
    let icon_w = display_width(icon);
    let total_target = width + 2;
    let min_fixed = 4 + 1 + icon_w + 2 + 2;
    let max_meta = total_target.saturating_sub(min_fixed);

    let raw_badge = if lang.is_empty() {
        " code ".to_string()
    } else {
        format!(" {lang} ")
    };
    let (fold_raw, fold_color) = match fold_state {
        CodeFoldState::None => (None, paint().muted),
        CodeFoldState::Collapsed(hidden) => (
            Some(format!(" ▸ +{} ", plural(hidden, "line", "lines"))),
            paint().yellow,
        ),
        CodeFoldState::Expanded => (Some(" ▾ collapse ".to_string()), paint().muted),
    };
    let mut fold_label = fold_raw.filter(|f| display_width(f) + 6 <= max_meta);
    let fold_w = fold_label.as_ref().map(|t| display_width(t)).unwrap_or(0);
    let badge_budget = max_meta.saturating_sub(fold_w).max(1);
    let badge = if display_width(&raw_badge) > badge_budget {
        clip(&raw_badge, badge_budget)
    } else {
        raw_badge
    };
    if fold_label.is_some() && display_width(&badge) + fold_w > max_meta {
        fold_label = None;
    }
    let badge_w = display_width(&badge);
    let fold_w = fold_label.as_ref().map(|t| display_width(t)).unwrap_or(0);
    let bar_len = total_target
        .saturating_sub(4 + badge_w + fold_w + 1 + icon_w + 2)
        .max(2);
    let mut spans = vec![
        Span::styled("  ┌─", Style::default().fg(paint().line)),
        Span::styled(
            badge,
            Style::default()
                .fg(paint().cyan)
                .add_modifier(Modifier::BOLD),
        ),
    ];
    if let Some(fold) = fold_label {
        spans.push(Span::styled(
            fold,
            Style::default().fg(fold_color).add_modifier(Modifier::BOLD),
        ));
    }
    spans.push(Span::styled(
        "─".repeat(bar_len),
        Style::default().fg(paint().line),
    ));
    spans.push(Span::styled(" ", Style::default().fg(paint().line)));
    spans.push(Span::styled(
        icon.to_string(),
        Style::default()
            .fg(if copied { paint().green } else { paint().muted })
            .add_modifier(Modifier::BOLD),
    ));
    spans.push(Span::styled(" ┐", Style::default().fg(paint().line)));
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
    t.len() >= 3 && t.starts_with('|') && t.ends_with('|')
}

fn table_border(widths: &[usize], left: char, join: char, right: char) -> Line<'static> {
    let segments: Vec<String> = widths.iter().map(|w| "─".repeat(w + 2)).collect();
    Line::from(Span::styled(
        format!("  {left}{}{right}", segments.join(&join.to_string())),
        Style::default().fg(paint().line),
    ))
}

pub(super) fn is_table_separator(row: &[String]) -> bool {
    !row.is_empty()
        && row.iter().all(|cell| {
            let trimmed = cell.trim();
            !trimmed.is_empty() && trimmed.chars().all(|c| c == '-' || c == ':' || c == ' ')
        })
}

fn cell_content(cell: &str, is_header: bool) -> (Vec<Span<'static>>, Vec<(usize, usize, String)>) {
    let color = if is_header { paint().cyan } else { paint().fg };
    let (mut spans, links) = inline_with_links(cell, color);
    if is_header {
        for span in &mut spans {
            span.style = span.style.add_modifier(Modifier::BOLD);
        }
    }
    (spans, links)
}

fn spans_display_width(spans: &[Span<'_>]) -> usize {
    spans
        .iter()
        .map(|span| display_width(span.content.as_ref()))
        .sum()
}

fn clip_spans(spans: Vec<Span<'static>>, width: usize) -> Vec<Span<'static>> {
    clip_spans_with_links(spans, &[], width).0
}

fn clip_spans_with_links(
    spans: Vec<Span<'static>>,
    links: &[(usize, usize, String)],
    width: usize,
) -> (Vec<Span<'static>>, Vec<(u16, u16, String)>) {
    if width == 0 {
        return (Vec::new(), Vec::new());
    }
    if spans_display_width(&spans) <= width {
        let mapped = links
            .iter()
            .map(|(start, end, url)| (*start as u16, *end as u16, url.clone()))
            .collect();
        return (spans, mapped);
    }
    let mut out = Vec::new();
    let mut col = 0usize;
    let limit = width.saturating_sub(1);
    for span in spans {
        let mut taken = String::new();
        let mut cut = false;
        for ch in span.content.chars() {
            let cw = text::char_width(ch);
            if col + cw > limit {
                cut = true;
                break;
            }
            taken.push(ch);
            col += cw;
        }
        if cut {
            taken.push('…');
            out.push(Span::styled(taken, span.style));
            break;
        }
        if !taken.is_empty() {
            out.push(Span::styled(taken, span.style));
        }
    }
    let clipped_w = spans_display_width(&out);
    let visible = if out.last().is_some_and(|span| span.content.ends_with('…')) {
        clipped_w.saturating_sub(display_width("…"))
    } else {
        clipped_w
    };
    let mapped = links
        .iter()
        .filter_map(|(start, end, url)| {
            if *start >= visible || visible == 0 {
                return None;
            }
            let end = (*end).min(visible - 1);
            if end < *start {
                return None;
            }
            Some((*start as u16, end as u16, url.clone()))
        })
        .collect();
    (out, mapped)
}

/// Column widths whose painted row (indent + borders + cells) stays within `width`.
fn fit_column_widths(natural: &[usize], width: usize) -> Vec<usize> {
    let cols = natural.len();
    if cols == 0 {
        return Vec::new();
    }
    let max_sum = width.saturating_sub(3 + 3 * cols);
    if max_sum == 0 {
        return vec![0; cols];
    }
    let floor = (max_sum / cols).min(3);
    let mut widths = natural.to_vec();
    let total: usize = widths.iter().sum();
    if total > max_sum {
        for w in &mut widths {
            *w = ((*w as u128) * (max_sum as u128) / (total as u128)) as usize;
        }
    }
    let mut total: usize = widths.iter().sum();
    if floor > 0 {
        for w in &mut widths {
            if *w >= floor {
                continue;
            }
            let add = floor - *w;
            if total + add > max_sum {
                continue;
            }
            *w = floor;
            total += add;
        }
    }
    while widths.iter().sum::<usize>() > max_sum {
        let Some(widest) = widths.iter_mut().filter(|w| **w > 0).max() else {
            break;
        };
        *widest -= 1;
    }
    widths
}

fn push_table_line(lines: &mut Vec<Line<'static>>, spans: Vec<Span<'static>>, width: usize) {
    lines.push(Line::from(clip_spans(spans, width)));
}

fn render_table(
    lines: &mut Vec<Line<'static>>,
    table_rows: &[Vec<String>],
    width: usize,
    links: &mut LinkHits,
) {
    if table_rows.is_empty() {
        return;
    }
    let has_sep = table_rows.len() > 1 && is_table_separator(&table_rows[1]);
    let col_count = table_rows.iter().map(|r| r.len()).max().unwrap_or(0);
    if col_count == 0 {
        return;
    }

    type CellLine = (Vec<Span<'static>>, Vec<(usize, usize, String)>);
    let rendered_rows: Vec<Option<Vec<CellLine>>> = table_rows
        .iter()
        .enumerate()
        .map(|(row_idx, row)| {
            if has_sep && row_idx == 1 {
                return None;
            }
            let is_header = has_sep && row_idx == 0;
            Some(
                (0..col_count)
                    .map(|col_idx| {
                        let cell = row.get(col_idx).map(|s| s.as_str()).unwrap_or("");
                        cell_content(cell, is_header)
                    })
                    .collect(),
            )
        })
        .collect();

    let mut natural = vec![0usize; col_count];
    for rendered in rendered_rows.iter().flatten() {
        for (col_idx, (spans, _)) in rendered.iter().enumerate() {
            natural[col_idx] = natural[col_idx].max(spans_display_width(spans));
        }
    }
    let col_widths = fit_column_widths(&natural, width);

    push_table_line(lines, table_border(&col_widths, '┌', '┬', '┐').spans, width);

    for (row_idx, rendered) in rendered_rows.into_iter().enumerate() {
        let Some(cells) = rendered else {
            push_table_line(lines, table_border(&col_widths, '├', '┼', '┤').spans, width);
            continue;
        };
        let is_header = has_sep && row_idx == 0;
        let cell_bg = if is_header {
            Some(paint().surface)
        } else {
            None
        };

        let mut row_spans = vec![Span::styled("  │", Style::default().fg(paint().line))];
        let mut row_links: Vec<(u16, u16, String)> = Vec::new();
        let mut col = 3u16;

        for (col_idx, w) in col_widths.iter().enumerate() {
            let (raw_spans, raw_links) = cells.get(col_idx).cloned().unwrap_or_default();
            let (clipped_spans, cell_links) = clip_spans_with_links(raw_spans, &raw_links, *w);
            let cell_w = spans_display_width(&clipped_spans);
            let padding = w.saturating_sub(cell_w);
            let pad_style = cell_bg
                .map(|bg| Style::default().bg(bg))
                .unwrap_or_default();

            row_spans.push(Span::styled(" ", pad_style));
            col = col.saturating_add(1);
            for (start, end, url) in cell_links {
                let abs_start = col.saturating_add(start);
                let abs_end = col.saturating_add(end);
                if (abs_start as usize) < width {
                    row_links.push((
                        abs_start,
                        abs_end.min((width.saturating_sub(1)) as u16),
                        url,
                    ));
                }
            }
            for span in clipped_spans {
                let style = match (cell_bg, span.style.bg) {
                    (Some(bg), None) => span.style.bg(bg),
                    _ => span.style,
                };
                row_spans.push(Span::styled(span.content, style));
            }
            row_spans.push(Span::styled(" ".repeat(padding + 1), pad_style));
            row_spans.push(Span::styled("│", Style::default().fg(paint().line)));
            col = col.saturating_add(*w as u16).saturating_add(2);
        }

        let fitted = clip_spans(row_spans, width);
        let fitted_w = spans_display_width(&fitted);
        let line_idx = lines.len();
        for (start, end, url) in row_links {
            if (start as usize) >= fitted_w || fitted_w == 0 {
                continue;
            }
            let end = end.min((fitted_w - 1) as u16);
            if end < start {
                continue;
            }
            links.push((line_idx, start, end, url));
        }
        lines.push(Line::from(fitted));
    }

    push_table_line(lines, table_border(&col_widths, '└', '┴', '┘').spans, width);
}

pub(crate) fn line_matches_search(line: &Line<'_>, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return false;
    }
    let combined: String = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    text::find_ignore_case(&combined, query).is_some()
}

pub(super) fn apply_search_highlight(spans: Vec<Span<'static>>, query: &str) -> Vec<Span<'static>> {
    let query = query.trim();
    if query.is_empty() || spans.is_empty() {
        return spans;
    }
    let combined: String = spans.iter().map(|span| span.content.as_ref()).collect();
    let mut hits = Vec::new();
    let mut cur = 0usize;
    while cur < combined.len() {
        let Some((start, end)) = text::find_ignore_case(&combined[cur..], query) else {
            break;
        };
        if end <= start {
            break;
        }
        hits.push((cur + start, cur + end));
        cur += end;
    }
    if hits.is_empty() {
        return spans;
    }
    let highlight = Style::default()
        .fg(paint().bg)
        .bg(paint().yellow)
        .add_modifier(Modifier::BOLD);
    let mut out = Vec::new();
    let mut offset = 0usize;
    for span in spans {
        let content = span.content.to_string();
        let span_start = offset;
        let span_end = offset + content.len();
        let mut local = 0usize;
        let mut split = false;
        for &(hit_start, hit_end) in &hits {
            let a = hit_start.max(span_start);
            let b = hit_end.min(span_end);
            if a >= b {
                continue;
            }
            let la = a - span_start;
            let lb = b - span_start;
            if la > local {
                out.push(Span::styled(content[local..la].to_string(), span.style));
            }
            out.push(Span::styled(content[la..lb].to_string(), highlight));
            local = lb;
            split = true;
        }
        if !split {
            out.push(span);
        } else if local < content.len() {
            out.push(Span::styled(content[local..].to_string(), span.style));
        }
        offset = span_end;
    }
    out
}
