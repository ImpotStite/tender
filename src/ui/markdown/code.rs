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
    "select",
    "from",
    "where",
    "insert",
    "update",
    "delete",
    "join",
    "on",
    "group",
    "by",
];

const CODE_TYPES: &[&str] = &[
    "String", "str", "bool", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64",
    "i128", "isize", "f32", "f64", "char", "Option", "Some", "None", "Result", "Ok", "Err", "Vec",
    "Self", "self", "int", "float", "list", "dict", "set", "tuple", "true", "false", "null", "nil",
];

pub(in crate::ui) fn highlight_code_line(raw: &str) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let mut i = 0;
    let mut buf = String::new();

    macro_rules! flush {
        ($color:expr, $bold:expr) => {
            if !buf.is_empty() {
                let mut style = Style::default().fg($color).bg(paint().surface);
                if $bold {
                    style = style.add_modifier(Modifier::BOLD);
                }
                spans.push(Span::styled(std::mem::take(&mut buf), style));
            }
        };
    }

    while i < len {
        let ch = chars[i];

        // Comments: // or #
        if (ch == '/' && i + 1 < len && chars[i + 1] == '/')
            || (ch == '#' && (i == 0 || chars[i - 1] == ' '))
        {
            flush!(paint().fg, false);
            let comment: String = chars[i..].iter().collect();
            spans.push(Span::styled(
                comment,
                Style::default().fg(paint().muted).bg(paint().surface),
            ));
            return spans;
        }

        // String literals: "..." or '...'
        if ch == '"' || ch == '\'' {
            flush!(paint().fg, false);
            let quote = ch;
            let mut str_val = String::new();
            str_val.push(quote);
            let mut j = i + 1;
            let mut escaped = false;
            while j < len {
                let c = chars[j];
                str_val.push(c);
                if c == '\\' && !escaped {
                    escaped = true;
                } else if c == quote && !escaped {
                    j += 1;
                    break;
                } else {
                    escaped = false;
                }
                j += 1;
            }
            spans.push(Span::styled(
                str_val,
                Style::default().fg(paint().green).bg(paint().surface),
            ));
            i = j;
            continue;
        }

        // Keywords, types, and identifiers
        if ch.is_alphabetic() || ch == '_' {
            flush!(paint().fg, false);
            let mut ident = String::new();
            while i < len && (chars[i].is_alphanumeric() || chars[i] == '_') {
                ident.push(chars[i]);
                i += 1;
            }
            if CODE_KEYWORDS.contains(&ident.as_str()) {
                spans.push(Span::styled(
                    ident,
                    Style::default()
                        .fg(paint().purple)
                        .bg(paint().surface)
                        .add_modifier(Modifier::BOLD),
                ));
            } else if CODE_TYPES.contains(&ident.as_str()) {
                spans.push(Span::styled(
                    ident,
                    Style::default().fg(paint().cyan).bg(paint().surface),
                ));
            } else {
                spans.push(Span::styled(
                    ident,
                    Style::default().fg(paint().fg).bg(paint().surface),
                ));
            }
            continue;
        }

        // Numbers
        if ch.is_ascii_digit() && (i == 0 || !chars[i - 1].is_alphabetic()) {
            flush!(paint().fg, false);
            let mut num = String::new();
            while i < len && (chars[i].is_ascii_alphanumeric() || chars[i] == '.') {
                num.push(chars[i]);
                i += 1;
            }
            spans.push(Span::styled(
                num,
                Style::default().fg(paint().yellow).bg(paint().surface),
            ));
            continue;
        }

        // Punctuation and operators
        if matches!(
            ch,
            '(' | ')'
                | '{'
                | '}'
                | '['
                | ']'
                | ';'
                | ','
                | '.'
                | ':'
                | '='
                | '+'
                | '-'
                | '*'
                | '/'
                | '<'
                | '>'
                | '&'
                | '|'
                | '!'
                | '?'
                | '~'
                | '^'
                | '%'
        ) {
            flush!(paint().fg, false);
            spans.push(Span::styled(
                ch.to_string(),
                Style::default().fg(paint().blue).bg(paint().surface),
            ));
            i += 1;
            continue;
        }

        buf.push(ch);
        i += 1;
    }

    flush!(paint().fg, false);
    spans
}

pub(super) fn push_code_line(
    lines: &mut Vec<Line<'static>>,
    raw: &str,
    width: usize,
    lang: &str,
    line_num: usize,
) {
    let gutter = format!("{line_num:>3} │ ");
    let gutter_w = display_width(&gutter);
    let avail = width.saturating_sub(4 + gutter_w).max(1);
    let is_diff = lang == "diff" || lang == "patch";

    for (wrap_idx, row) in text::wrap_words(raw, avail).iter().enumerate() {
        let gutter_span = if wrap_idx == 0 {
            Span::styled(
                gutter.clone(),
                Style::default().fg(paint().muted).bg(paint().surface),
            )
        } else {
            Span::styled(
                "    │ ".to_string(),
                Style::default().fg(paint().muted).bg(paint().surface),
            )
        };
        let mut line_spans = vec![
            Span::raw("  "),
            Span::styled("│ ", Style::default().fg(paint().blue).bg(paint().surface)),
            gutter_span,
        ];
        let row_w = display_width(row);
        if is_diff {
            if row.starts_with('+') {
                line_spans.push(Span::styled(
                    row.clone(),
                    Style::default()
                        .fg(paint().green)
                        .bg(paint().surface)
                        .add_modifier(Modifier::BOLD),
                ));
            } else if row.starts_with('-') {
                line_spans.push(Span::styled(
                    row.clone(),
                    Style::default()
                        .fg(paint().red)
                        .bg(paint().surface)
                        .add_modifier(Modifier::BOLD),
                ));
            } else if row.starts_with("@@") {
                line_spans.push(Span::styled(
                    row.clone(),
                    Style::default()
                        .fg(paint().cyan)
                        .bg(paint().surface)
                        .add_modifier(Modifier::BOLD),
                ));
            } else {
                line_spans.push(Span::styled(
                    row.clone(),
                    Style::default().fg(paint().fg).bg(paint().surface),
                ));
            }
        } else {
            line_spans.extend(highlight_code_line(row));
        }
        let target = width + 2;
        let used = 4 + gutter_w + row_w;
        if used < target.saturating_sub(1) {
            line_spans.push(Span::styled(
                " ".repeat(target.saturating_sub(1 + used)),
                Style::default().bg(paint().surface),
            ));
        }
        line_spans.push(Span::styled(
            "│",
            Style::default().fg(paint().blue).bg(paint().surface),
        ));
        lines.push(Line::from(line_spans));
    }
}
