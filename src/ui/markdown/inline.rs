use super::*;
use crate::text::display_width;

pub(in crate::ui) fn inline_spans(text: &str, base_color: Color) -> Vec<Span<'static>> {
    inline_with_links(text, base_color).0
}

fn math_span(raw: &[char]) -> Span<'static> {
    let raw: String = raw.iter().collect();
    Span::styled(
        clean_latex_math(raw.trim()),
        Style::default()
            .fg(paint().yellow)
            .add_modifier(Modifier::BOLD),
    )
}

pub(in crate::ui) fn inline_with_links(
    text: &str,
    base_color: Color,
) -> (Vec<Span<'static>>, Vec<(usize, usize, String)>) {
    let mut spans = Vec::new();
    let mut links = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut i = 0;
    let mut buf = String::new();

    let mut bold = false;
    let mut italic = false;
    let mut strike = false;

    macro_rules! flush {
        () => {
            if !buf.is_empty() {
                let mut style = Style::default().fg(base_color);
                if bold {
                    style = style.add_modifier(Modifier::BOLD);
                    if base_color == paint().fg {
                        style = style.fg(paint().cyan);
                    }
                }
                if italic {
                    style = style.add_modifier(Modifier::ITALIC);
                }
                if strike {
                    style = style.add_modifier(Modifier::CROSSED_OUT).fg(paint().muted);
                }
                spans.push(Span::styled(std::mem::take(&mut buf), style));
            }
        };
    }

    while i < len {
        // Inline code: `...`
        if chars[i] == '`' {
            flush!();
            if let Some(close) = chars[i + 1..].iter().position(|&c| c == '`') {
                let code_content: String = chars[i + 1..=i + close].iter().collect();
                spans.push(Span::styled(
                    format!(" {code_content} "),
                    Style::default().fg(paint().cyan).bg(paint().surface),
                ));
                i += close + 2;
                continue;
            } else {
                buf.push('`');
                i += 1;
                continue;
            }
        }

        // Links: [label](url), supporting balanced parentheses inside URLs
        if chars[i] == '[' {
            if let Some(close_bracket) = chars[i + 1..].iter().position(|&c| c == ']') {
                let label_end = i + 1 + close_bracket;
                if label_end + 1 < len && chars[label_end + 1] == '(' {
                    let mut depth = 0usize;
                    let mut url_end = None;
                    for (offset, &ch) in chars[label_end + 2..].iter().enumerate() {
                        match ch {
                            '(' => depth += 1,
                            ')' if depth > 0 => depth -= 1,
                            ')' => {
                                url_end = Some(label_end + 2 + offset);
                                break;
                            }
                            _ => {}
                        }
                    }
                    if let Some(url_end) = url_end {
                        flush!();
                        let label: String = chars[i + 1..label_end].iter().collect();
                        let url: String = chars[label_end + 2..url_end].iter().collect();
                        let start = spans
                            .iter()
                            .map(|span| display_width(span.content.as_ref()))
                            .sum::<usize>();
                        let label_w = display_width(&label);
                        if !url.is_empty() && label_w > 0 {
                            links.push((start, start + label_w.saturating_sub(1), url.clone()));
                        }
                        spans.push(Span::styled(
                            label,
                            Style::default()
                                .fg(paint().blue)
                                .add_modifier(Modifier::UNDERLINED),
                        ));
                        spans.push(Span::styled(
                            format!(" ({url})"),
                            Style::default().fg(paint().muted),
                        ));
                        i = url_end + 1;
                        continue;
                    }
                }
            }
        }

        // Escaped dollar: \$
        if chars[i] == '\\' && i + 1 < len && chars[i + 1] == '$' {
            buf.push('$');
            i += 2;
            continue;
        }

        // Inline math: \( ... \)
        if chars[i] == '\\' && i + 1 < len && chars[i + 1] == '(' {
            let rest = &chars[i + 2..];
            if let Some(close_rel) = rest.windows(2).position(|w| w[0] == '\\' && w[1] == ')') {
                flush!();
                spans.push(math_span(&rest[..close_rel]));
                i += 2 + close_rel + 2;
                continue;
            }
        }

        // Inline math: $$ ... $$
        if chars[i] == '$' && i + 1 < len && chars[i + 1] == '$' {
            let rest = &chars[i + 2..];
            if let Some(close_rel) = rest.windows(2).position(|w| w[0] == '$' && w[1] == '$') {
                flush!();
                spans.push(math_span(&rest[..close_rel]));
                i += 2 + close_rel + 2;
                continue;
            }
        }

        // Inline math: $ ... $, but not prices such as "$5 and $10".
        if chars[i] == '$' && i + 1 < len && chars[i + 1] != '$' && !chars[i + 1].is_whitespace() {
            let close = (i + 1..len).find(|&j| {
                chars[j] == '$'
                    && chars[j - 1] != '\\'
                    && !chars[j - 1].is_whitespace()
                    && (j + 1 == len || !chars[j + 1].is_ascii_digit())
            });
            if let Some(end) = close {
                flush!();
                spans.push(math_span(&chars[i + 1..end]));
                i = end + 1;
                continue;
            }
        }

        // Strikethrough: ~~
        if i + 1 < len && chars[i] == '~' && chars[i + 1] == '~' {
            flush!();
            strike = !strike;
            i += 2;
            continue;
        }

        // Bold + italic: ***
        if i + 2 < len && chars[i] == '*' && chars[i + 1] == '*' && chars[i + 2] == '*' {
            flush!();
            bold = !bold;
            italic = !italic;
            i += 3;
            continue;
        }

        // Bold: ** or __
        if i + 1 < len
            && ((chars[i] == '*' && chars[i + 1] == '*')
                || (chars[i] == '_' && chars[i + 1] == '_'))
        {
            flush!();
            bold = !bold;
            i += 2;
            continue;
        }

        // Italic: * or _
        if chars[i] == '*'
            || (chars[i] == '_'
                && (i == 0 || chars[i - 1] == ' ' || i + 1 == len || chars[i + 1] == ' '))
        {
            flush!();
            italic = !italic;
            i += 1;
            continue;
        }

        buf.push(chars[i]);
        i += 1;
    }

    flush!();

    if spans.is_empty() {
        spans.push(Span::styled(String::new(), Style::default().fg(base_color)));
    }
    (spans, links)
}
