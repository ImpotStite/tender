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

pub(super) fn push_code_line(
    lines: &mut Vec<Line<'static>>,
    raw: &str,
    width: usize,
    lang: &str,
    line_num: usize,
    comment_state: &mut BlockComment,
) {
    let gutter = format!("{line_num:>3} │ ");
    let gutter_w = display_width(&gutter);
    let avail = width.saturating_sub(4 + gutter_w).max(1);
    let is_diff = lang == "diff" || lang == "patch";
    let expanded = raw.replace('\t', "    ");

    for (wrap_idx, row) in text::wrap_words(&expanded, avail).iter().enumerate() {
        let gutter_text = if wrap_idx == 0 {
            gutter.clone()
        } else {
            "    │ ".to_string()
        };
        let mut line_spans = vec![
            Span::raw("  "),
            Span::styled("│ ", on_surface(paint().line)),
            Span::styled(gutter_text, on_surface(paint().muted)),
        ];
        if is_diff {
            let marker = if row.starts_with('+') {
                Some(paint().green)
            } else if row.starts_with('-') {
                Some(paint().red)
            } else if row.starts_with("@@") {
                Some(paint().cyan)
            } else {
                None
            };
            let style = match marker {
                Some(color) => on_surface(color).add_modifier(Modifier::BOLD),
                None => on_surface(paint().fg),
            };
            line_spans.push(Span::styled(row.clone(), style));
        } else {
            line_spans.extend(highlight_code_line_with_lang(row, lang, comment_state));
        }
        let used = 4 + gutter_w + display_width(row);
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
