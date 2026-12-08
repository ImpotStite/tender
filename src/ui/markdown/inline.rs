use super::*;
use crate::text::display_width;

#[cfg(test)]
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

fn can_open_delim(chars: &[char], pos: usize, mlen: usize, allow_intraword: bool) -> bool {
    let after = pos + mlen;
    if after >= chars.len() || chars[after].is_whitespace() {
        return false;
    }
    if !allow_intraword {
        return pos == 0 || !chars[pos - 1].is_alphanumeric();
    }
    // Avoid swallowing math/code operators right after an identifier like `m**e` or `m**(e)`,
    // while still allowing `**bo**ld` (space before `**`).
    !(pos > 0 && chars[pos - 1].is_alphanumeric())
}

fn can_close_delim(chars: &[char], pos: usize, mlen: usize, allow_intraword: bool) -> bool {
    if pos == 0 || chars[pos - 1].is_whitespace() {
        return false;
    }
    if !allow_intraword {
        return pos + mlen == chars.len() || !chars[pos + mlen].is_alphanumeric();
    }
    // CommonMark right-flanking guard: punctuation before the run followed by an alphanumeric
    // character (e.g. `(c + d)**2`) cannot close emphasis.
    if !chars[pos - 1].is_alphanumeric()
        && pos + mlen < chars.len()
        && chars[pos + mlen].is_alphanumeric()
    {
        return false;
    }
    true
}

fn has_closing_delim(chars: &[char], after: usize, marker: &[char], allow_intraword: bool) -> bool {
    let len = chars.len();
    let mlen = marker.len();
    let mut j = after;
    while j + mlen <= len {
        // Skip inline code spans so delimiters inside `` `...` `` do not close outer emphasis.
        if chars[j] == '`' {
            if let Some(close) = chars[j + 1..].iter().position(|&c| c == '`') {
                j += close + 2;
                continue;
            }
            j += 1;
            continue;
        }
        if mlen == 1
            && chars[j] == marker[0]
            && chars.get(j + 1) == Some(&marker[0])
            && chars.get(j + 2) != Some(&marker[0])
        {
            // Skip double runs (`**` / `__`) when scanning for a single-char closing delimiter.
            j += 2;
            continue;
        }
        if j > after
            && chars[j..].starts_with(marker)
            && can_close_delim(chars, j, mlen, allow_intraword)
        {
            return true;
        }
        j += 1;
    }
    false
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

    let mut bold: Option<char> = None;
    let mut italic: Option<char> = None;
    let mut strike = false;

    macro_rules! flush {
        () => {
            if !buf.is_empty() {
                let mut style = Style::default().fg(base_color);
                if bold.is_some() {
                    style = style.add_modifier(Modifier::BOLD);
                    if base_color == paint().fg {
                        style = style.fg(paint().cyan);
                    }
                }
                if italic.is_some() {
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

        // Inline math: $ ... $, but not prices such as "$5 and $10" or "$HOME/$USER".
        if chars[i] == '$' && i + 1 < len && chars[i + 1] != '$' && !chars[i + 1].is_whitespace() {
            let close = (i + 1..len).find(|&j| {
                chars[j] == '$'
                    && chars[j - 1] != '\\'
                    && !chars[j - 1].is_whitespace()
                    && (j + 1 == len || !(chars[j + 1].is_alphanumeric() || chars[j + 1] == '_'))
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
            if strike && can_close_delim(&chars, i, 2, true) {
                flush!();
                strike = false;
                i += 2;
                continue;
            }
            if !strike
                && can_open_delim(&chars, i, 2, true)
                && has_closing_delim(&chars, i + 2, &['~', '~'], true)
            {
                flush!();
                strike = true;
                i += 2;
                continue;
            }
            buf.push_str("~~");
            i += 2;
            continue;
        }

        // Bold + italic: ***
        if i + 2 < len && chars[i] == '*' && chars[i + 1] == '*' && chars[i + 2] == '*' {
            if bold == Some('*') && italic == Some('*') && can_close_delim(&chars, i, 3, true) {
                flush!();
                bold = None;
                italic = None;
                i += 3;
                continue;
            }
            // Close an active italic span first so `*a***` / `*a***b**` don't get swallowed as `**`.
            if italic == Some('*') && bold.is_none() && can_close_delim(&chars, i, 1, true) {
                flush!();
                italic = None;
                i += 1;
                continue;
            }
            if bold.is_none()
                && italic.is_none()
                && can_open_delim(&chars, i, 3, true)
                && has_closing_delim(&chars, i + 3, &['*', '*', '*'], true)
            {
                flush!();
                bold = Some('*');
                italic = Some('*');
                i += 3;
                continue;
            }
        }

        // Bold: ** or __
        if i + 1 < len
            && ((chars[i] == '*' && chars[i + 1] == '*')
                || (chars[i] == '_' && chars[i + 1] == '_'))
        {
            let marker = chars[i];
            let allow_intraword = marker == '*';
            if bold == Some(marker) && can_close_delim(&chars, i, 2, allow_intraword) {
                flush!();
                bold = None;
                i += 2;
                continue;
            }
            if bold.is_none()
                && can_open_delim(&chars, i, 2, allow_intraword)
                && has_closing_delim(&chars, i + 2, &[marker, marker], allow_intraword)
            {
                flush!();
                bold = Some(marker);
                i += 2;
                continue;
            }
            buf.push(marker);
            buf.push(marker);
            i += 2;
            continue;
        }

        // Italic: * or _
        if chars[i] == '*' || chars[i] == '_' {
            let marker = chars[i];
            let allow_intraword = marker == '*';
            if italic == Some(marker) && can_close_delim(&chars, i, 1, allow_intraword) {
                flush!();
                italic = None;
                i += 1;
                continue;
            }
            if italic.is_none()
                && can_open_delim(&chars, i, 1, allow_intraword)
                && has_closing_delim(&chars, i + 1, &[marker], allow_intraword)
            {
                flush!();
                italic = Some(marker);
                i += 1;
                continue;
            }
            buf.push(marker);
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
