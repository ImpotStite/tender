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
];

fn on_surface(color: Color) -> Style {
    Style::default().fg(color).bg(paint().surface)
}

pub(in crate::ui) fn highlight_code_line(raw: &str) -> Vec<Span<'static>> {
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
        let ch = chars[i];

        // Comments: // or #
        if (ch == '/' && chars.get(i + 1) == Some(&'/'))
            || (ch == '#' && (i == 0 || chars[i - 1] == ' '))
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
            while j < len {
                let c = chars[j];
                j += 1;
                if c == ch && !escaped {
                    break;
                }
                escaped = c == '\\' && !escaped;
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
) {
    let gutter = format!("{line_num:>3} │ ");
    let gutter_w = display_width(&gutter);
    let avail = width.saturating_sub(4 + gutter_w).max(1);
    let is_diff = lang == "diff" || lang == "patch";

    for (wrap_idx, row) in text::wrap_words(raw, avail).iter().enumerate() {
        let gutter_text = if wrap_idx == 0 {
            gutter.clone()
        } else {
            "    │ ".to_string()
        };
        let mut line_spans = vec![
            Span::raw("  "),
            Span::styled("│ ", on_surface(paint().blue)),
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
            line_spans.extend(highlight_code_line(row));
        }
        let used = 4 + gutter_w + display_width(row);
        let fill = (width + 1).saturating_sub(used);
        if fill > 0 {
            line_spans.push(Span::styled(
                " ".repeat(fill),
                Style::default().bg(paint().surface),
            ));
        }
        line_spans.push(Span::styled("│", on_surface(paint().blue)));
        lines.push(Line::from(line_spans));
    }
}
