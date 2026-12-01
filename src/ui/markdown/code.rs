use super::*;

const CODE_KEYWORDS: &[&str] = &[
    "fn",
    "let",
    "mut",
    "if",
    "else",
    "match",
    "struct",
    "enum",
    "impl",
    "trait",
    "pub",
    "use",
    "mod",
    "return",
    "async",
    "await",
    "for",
    "while",
    "loop",
    "in",
    "def",
    "class",
    "import",
    "from",
    "as",
    "with",
    "lambda",
    "yield",
    "try",
    "except",
    "finally",
    "function",
    "var",
    "const",
    "case",
    "switch",
    "break",
    "continue",
    "default",
    "package",
    "type",
    "interface",
    "select",
    "echo",
    "then",
    "fi",
    "elif",
    "export",
    "where",
    "insert",
    "update",
    "delete",
    "join",
    "on",
    "group",
    "by",
    "contract",
    "pragma",
    "solidity",
    "event",
    "emit",
    "require",
    "SELECT",
    "FROM",
    "WHERE",
    "INSERT",
    "UPDATE",
    "DELETE",
    "JOIN",
    "ON",
    "GROUP",
    "BY",
];

const CODE_TYPES: &[&str] = &[
    "String", "str", "bool", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64",
    "i128", "isize", "f32", "f64", "char", "Option", "Some", "None", "Result", "Ok", "Err", "Vec",
    "Self", "self", "int", "float", "list", "dict", "set", "tuple", "true", "false", "null", "nil",
    "True", "False", "uint", "uint256", "address", "mapping", "bytes", "memory", "storage",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum BlockComment {
    None,
    CStyle,
    Html,
}

fn on_surface(color: Color) -> Style {
    Style::default().fg(color).bg(paint().surface)
}

#[cfg(test)]
pub(in crate::ui) fn highlight_code_line(raw: &str) -> Vec<Span<'static>> {
    let mut state = BlockComment::None;
    highlight_code_line_with_lang(raw, "", &mut state)
}

fn is_dash_comment(chars: &[char], i: usize, lang: &str) -> bool {
    if chars[i] != '-' || chars.get(i + 1) != Some(&'-') {
        return false;
    }
    if matches!(lang, "sql" | "lua" | "hs" | "haskell" | "ada" | "vhdl") {
        return true;
    }
    chars.get(i + 2).is_some_and(|ch| ch.is_whitespace())
}

pub(in crate::ui) fn highlight_code_line_with_lang(
    raw: &str,
    lang: &str,
    comment_state: &mut BlockComment,
) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let mut i = 0;
    let mut plain = String::new();

    macro_rules! flush {
        () => {
            if !plain.is_empty() {
                spans.push(Span::styled(
                    std::mem::take(&mut plain),
                    on_surface(paint().fg),
                ));
            }
        };
    }

    while i < len {
        match *comment_state {
            BlockComment::CStyle => {
                flush!();
                if let Some(rel) = chars[i..].windows(2).position(|w| w == ['*', '/']) {
                    let end = i + rel + 2;
                    let text: String = chars[i..end].iter().collect();
                    spans.push(Span::styled(text, on_surface(paint().muted)));
                    *comment_state = BlockComment::None;
                    i = end;
                    continue;
                }
                let text: String = chars[i..].iter().collect();
                spans.push(Span::styled(text, on_surface(paint().muted)));
                return spans;
            }
            BlockComment::Html => {
                flush!();
                if let Some(rel) = chars[i..].windows(3).position(|w| w == ['-', '-', '>']) {
                    let end = i + rel + 3;
                    let text: String = chars[i..end].iter().collect();
                    spans.push(Span::styled(text, on_surface(paint().muted)));
                    *comment_state = BlockComment::None;
                    i = end;
                    continue;
                }
                let text: String = chars[i..].iter().collect();
                spans.push(Span::styled(text, on_surface(paint().muted)));
                return spans;
            }
            BlockComment::None => {}
        }

        let ch = chars[i];

        // Multi-line block comments: /* ... */ and <!-- ... -->
        if ch == '/' && chars.get(i + 1) == Some(&'*') {
            flush!();
            let start = i;
            if let Some(rel) = chars[i + 2..].windows(2).position(|w| w == ['*', '/']) {
                let end = i + 2 + rel + 2;
                let text: String = chars[start..end].iter().collect();
                spans.push(Span::styled(text, on_surface(paint().muted)));
                i = end;
                continue;
            }
            *comment_state = BlockComment::CStyle;
            let text: String = chars[start..].iter().collect();
            spans.push(Span::styled(text, on_surface(paint().muted)));
            return spans;
        }
        if chars.get(i..i + 4) == Some(&['<', '!', '-', '-'][..]) {
            flush!();
            let start = i;
            if let Some(rel) = chars[i + 4..].windows(3).position(|w| w == ['-', '-', '>']) {
                let end = i + 4 + rel + 3;
                let text: String = chars[start..end].iter().collect();
                spans.push(Span::styled(text, on_surface(paint().muted)));
                i = end;
                continue;
            }
            *comment_state = BlockComment::Html;
            let text: String = chars[start..].iter().collect();
            spans.push(Span::styled(text, on_surface(paint().muted)));
            return spans;
        }

        // Line comments: //, # (excluding Rust attributes #[ / #![), or --
        let is_hash_comment = ch == '#'
            && (i == 0 || chars[i - 1].is_whitespace())
            && chars.get(i + 1) != Some(&'[')
            && !(chars.get(i + 1) == Some(&'!') && chars.get(i + 2) == Some(&'['));
        if (ch == '/' && chars.get(i + 1) == Some(&'/'))
            || is_hash_comment
            || is_dash_comment(&chars, i, lang)
        {
            flush!();
            let comment: String = chars[i..].iter().collect();
            spans.push(Span::styled(comment, on_surface(paint().muted)));
            return spans;
        }

        if ch == '\'' {
            let is_char_escape = chars.get(i + 1) == Some(&'\\');
            let is_single_char_lit = chars.get(i + 2) == Some(&'\'');
            let next_ident = chars
                .get(i + 1)
                .is_some_and(|c| c.is_alphabetic() || *c == '_');
            if !is_char_escape && !is_single_char_lit && next_ident {
                let mut end = i + 2;
                while end < len && (chars[end].is_alphanumeric() || chars[end] == '_') {
                    end += 1;
                }
                let ident: String = chars[i..end].iter().collect();
                let is_rust_lang = matches!(lang, "rs" | "rust");
                let looks_like_lifetime = is_rust_lang
                    || (lang.is_empty()
                        && (ident == "'static"
                            || (i > 0 && matches!(chars[i - 1], '<' | '&'))
                            || chars
                                .get(end)
                                .is_some_and(|c| matches!(c, ',' | '>' | ':' | '+'))));
                if looks_like_lifetime && chars.get(end) != Some(&'\'') {
                    flush!();
                    spans.push(Span::styled(ident, on_surface(paint().yellow)));
                    i = end;
                    continue;
                }
            }
        }

        if ch == '"' || ch == '\'' {
            flush!();
            let mut j = i + 1;
            let mut escaped = false;
            let mut closed = false;
            while j < len {
                let c = chars[j];
                j += 1;
                if c == ch && !escaped {
                    closed = true;
                    break;
                }
                escaped = c == '\\' && !escaped;
            }
            if ch == '\'' && !closed {
                let mut end = i + 1;
                if end < len && (chars[end].is_alphabetic() || chars[end] == '_') {
                    while end < len && (chars[end].is_alphanumeric() || chars[end] == '_') {
                        end += 1;
                    }
                }
                let tok: String = chars[i..end].iter().collect();
                spans.push(Span::styled(tok, on_surface(paint().fg)));
                i = end;
                continue;
            }
            let literal: String = chars[i..j].iter().collect();
            spans.push(Span::styled(literal, on_surface(paint().green)));
            i = j;
            continue;
        }

        if ch.is_alphabetic() || ch == '_' {
            flush!();
            let start = i;
            while i < len && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            let style = if CODE_KEYWORDS.contains(&ident.as_str()) {
                on_surface(paint().purple).add_modifier(Modifier::BOLD)
            } else if CODE_TYPES.contains(&ident.as_str()) {
                on_surface(paint().cyan)
            } else {
                on_surface(paint().fg)
            };
            spans.push(Span::styled(ident, style));
            continue;
        }

        if ch.is_ascii_digit() {
            flush!();
            let start = i;
            while i < len && (chars[i].is_ascii_alphanumeric() || chars[i] == '.') {
                i += 1;
            }
            let number: String = chars[start..i].iter().collect();
            spans.push(Span::styled(number, on_surface(paint().yellow)));
            continue;
        }

        if "(){}[];,.:=+-*/<>&|!?~^%".contains(ch) {
            flush!();
            spans.push(Span::styled(ch.to_string(), on_surface(paint().blue)));
            i += 1;
            continue;
        }

        plain.push(ch);
        i += 1;
    }

    flush!();
    spans
}

fn merge_styled_chars(cells: &[(char, Style)]) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut cur_style: Option<Style> = None;
    for &(ch, style) in cells {
        if cur_style == Some(style) {
            buf.push(ch);
        } else {
            if !buf.is_empty() {
                if let Some(st) = cur_style {
                    out.push(Span::styled(std::mem::take(&mut buf), st));
                }
            }
            cur_style = Some(style);
            buf.push(ch);
        }
    }
    if !buf.is_empty() {
        if let Some(st) = cur_style {
            out.push(Span::styled(buf, st));
        }
    }
    out
}

fn wrap_styled_spans(spans: Vec<Span<'static>>, width: usize) -> Vec<Vec<Span<'static>>> {
    let width = width.max(1);
    let mut rows: Vec<Vec<Span<'static>>> = Vec::new();
    let mut cur: Vec<(char, Style)> = Vec::new();
    let mut col = 0usize;
    let mut last_space: Option<usize> = None;

    for span in spans {
        let style = span.style;
        for ch in span.content.chars() {
            let cw = crate::text::char_width(ch);
            if col + cw > width && !cur.is_empty() {
                if let Some(idx) = last_space.filter(|&s| cur[..s].iter().any(|(c, _)| *c != ' ')) {
                    rows.push(merge_styled_chars(&cur[..idx]));
                    cur.drain(..=idx);
                    col = cur.iter().map(|(c, _)| crate::text::char_width(*c)).sum();
                    last_space = None;
                    if col + cw > width && col > 0 {
                        rows.push(merge_styled_chars(&cur));
                        cur.clear();
                        col = 0;
                    }
                } else {
                    rows.push(merge_styled_chars(&cur));
                    cur.clear();
                    col = 0;
                    last_space = None;
                }
            }
            if ch == ' ' {
                last_space = Some(cur.len());
            }
            cur.push((ch, style));
            col += cw;
        }
    }
    if !cur.is_empty() || rows.is_empty() {
        rows.push(merge_styled_chars(&cur));
    }
    rows
}

pub(super) fn push_code_line(
    lines: &mut Vec<Line<'static>>,
    raw: &str,
    width: usize,
    lang: &str,
    line_num: usize,
    digits: usize,
    comment_state: &mut BlockComment,
) {
    let digits = digits.max(3);
    let gutter = format!("{line_num:>digits$} │ ");
    let gutter_w = display_width(&gutter);
    let blank_gutter = format!("{} │ ", " ".repeat(digits));
    let avail = width.saturating_sub(4 + gutter_w).max(1);
    let is_diff = lang == "diff" || lang == "patch";
    let expanded = raw.replace('\t', "    ");

    let styled = if is_diff {
        let marker = if expanded.starts_with('+') {
            Some(paint().green)
        } else if expanded.starts_with('-') {
            Some(paint().red)
        } else if expanded.starts_with("@@") {
            Some(paint().cyan)
        } else {
            None
        };
        let style = match marker {
            Some(color) => on_surface(color).add_modifier(Modifier::BOLD),
            None => on_surface(paint().fg),
        };
        vec![Span::styled(expanded, style)]
    } else {
        highlight_code_line_with_lang(&expanded, lang, comment_state)
    };

    for (wrap_idx, row_spans) in wrap_styled_spans(styled, avail).into_iter().enumerate() {
        let row_w: usize = row_spans
            .iter()
            .map(|s| display_width(s.content.as_ref()))
            .sum();
        let gutter_text = if wrap_idx == 0 {
            gutter.clone()
        } else {
            blank_gutter.clone()
        };
        let mut line_spans = vec![
            Span::raw("  "),
            Span::styled("│ ", on_surface(paint().line)),
            Span::styled(gutter_text, on_surface(paint().muted)),
        ];
        line_spans.extend(row_spans);
        let used = 4 + gutter_w + row_w;
        let fill = (width + 1).saturating_sub(used);
        if fill > 0 {
            line_spans.push(Span::styled(
                " ".repeat(fill),
                Style::default().bg(paint().surface),
            ));
        }
        line_spans.push(Span::styled("│", on_surface(paint().line)));
        lines.push(Line::from(line_spans));
    }
}
