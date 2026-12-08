use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub fn char_width(ch: char) -> usize {
    UnicodeWidthChar::width(ch).unwrap_or(0)
}

pub fn display_width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

pub fn bar_thumb(scroll: usize, total: usize, view: usize) -> usize {
    let max_scroll = total.saturating_sub(view);
    let track = view.saturating_sub(1);
    if max_scroll == 0 || track == 0 {
        return 0;
    }
    (scroll.min(max_scroll) * track + max_scroll / 2) / max_scroll
}

pub fn bar_scroll(rel: usize, total: usize, view: usize) -> usize {
    let max_scroll = total.saturating_sub(view);
    let track = view.saturating_sub(1);
    if max_scroll == 0 || track == 0 {
        return 0;
    }
    let rel = rel.min(track);
    (rel * max_scroll + track / 2) / track
}

/// Finds `needle` without matching case and returns byte indices aligned with
/// character boundaries in the original text.
pub fn find_ignore_case(haystack: &str, needle: &str) -> Option<(usize, usize)> {
    let needle_lower = needle.to_lowercase();
    if needle_lower.is_empty() {
        return None;
    }
    let hay_lower = haystack.to_lowercase();
    let start_low = hay_lower.find(&needle_lower)?;
    let end_low = start_low + needle_lower.len();
    let mut orig_i = 0usize;
    let mut low_i = 0usize;
    let mut start = None;
    let mut end = haystack.len();
    for ch in haystack.chars() {
        let folded: String = ch.to_lowercase().collect();
        let next_low = low_i + folded.len();
        let next_orig = orig_i + ch.len_utf8();
        if start.is_none() && low_i <= start_low && next_low > start_low {
            start = Some(orig_i);
        }
        if next_low >= end_low {
            end = next_orig;
            break;
        }
        orig_i = next_orig;
        low_i = next_low;
    }
    let start = start?;
    if end <= start {
        return None;
    }
    Some((start, end))
}

pub fn clip(s: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if display_width(s) <= width {
        return s.to_string();
    }
    let mut out = String::new();
    let mut col = 0;
    let limit = width.saturating_sub(1);
    for ch in s.chars() {
        let cw = char_width(ch);
        if col + cw > limit {
            break;
        }
        out.push(ch);
        col += cw;
    }
    out.push('…');
    out
}

/// Collapses whitespace and cuts after `limit` characters with an ellipsis.
pub fn one_line(text: &str, limit: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = flat.chars();
    let clipped: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        format!("{clipped}…")
    } else {
        clipped
    }
}

pub fn base64(data: &[u8]) -> String {
    const CHARSET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(CHARSET[(b0 >> 2) as usize] as char);
        out.push(CHARSET[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            CHARSET[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            CHARSET[(b2 & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn word_columns(line: &str, col: usize) -> Option<(usize, usize)> {
    let mut spans = Vec::new();
    let mut x = 0usize;
    for ch in line.chars() {
        let width = char_width(ch).max(1);
        let word = ch.is_alphanumeric() || ch == '_';
        spans.push((x, x + width - 1, word));
        x += width;
    }
    let index = spans
        .iter()
        .position(|(start, end, _)| col >= *start && col <= *end)?;
    if !spans[index].2 {
        return Some((spans[index].0, spans[index].1));
    }
    let mut lo = index;
    let mut hi = index;
    while lo > 0 && spans[lo - 1].2 {
        lo -= 1;
    }
    while hi + 1 < spans.len() && spans[hi + 1].2 {
        hi += 1;
    }
    Some((spans[lo].0, spans[hi].1))
}

pub struct InputLayout {
    pub lines: Vec<String>,
    pub starts: Vec<usize>,
    pub cursor_line: usize,
    pub cursor_col: usize,
    pub cursor_char_col: usize,
}

pub fn layout_input(text: &str, cursor: usize, width: usize) -> InputLayout {
    let width = width.max(1);
    let chars: Vec<char> = text.chars().collect();
    let mut lines = Vec::new();
    let mut starts = vec![0];
    let mut current = String::new();
    let mut col = 0usize;
    let mut cursor_line = 0usize;
    let mut cursor_col = 0usize;
    let mut cursor_char_col = 0usize;
    let mut recorded = false;

    for i in 0..=chars.len() {
        if i == chars.len() {
            if i == cursor {
                cursor_line = lines.len();
                cursor_col = col;
                cursor_char_col = current.chars().count();
                recorded = true;
            }
            break;
        }
        let ch = chars[i];
        if ch == '\n' {
            if i == cursor {
                cursor_line = lines.len();
                cursor_col = col;
                cursor_char_col = current.chars().count();
                recorded = true;
            }
            lines.push(std::mem::take(&mut current));
            col = 0;
            starts.push(i + 1);
            continue;
        }
        let cw = char_width(ch);
        let wraps = col + cw > width && col > 0;
        if i == cursor {
            if wraps {
                cursor_line = lines.len() + 1;
                cursor_col = 0;
                cursor_char_col = 0;
            } else {
                cursor_line = lines.len();
                cursor_col = col;
                cursor_char_col = current.chars().count();
            }
            recorded = true;
        }
        if wraps {
            lines.push(std::mem::take(&mut current));
            col = 0;
            starts.push(i);
        }
        current.push(ch);
        col += cw;
    }
    lines.push(current);
    if lines.is_empty() {
        lines.push(String::new());
        starts = vec![0];
    }
    if !recorded {
        cursor_line = lines.len().saturating_sub(1);
        cursor_col = 0;
        cursor_char_col = 0;
    }
    InputLayout {
        lines,
        starts,
        cursor_line,
        cursor_col,
        cursor_char_col,
    }
}

pub fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    for para in text.split('\n') {
        if para.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut line = String::new();
        let mut col = 0usize;
        let mut last_space: Option<usize> = None;
        for ch in para.chars() {
            let cw = char_width(ch);
            if col + cw > width && !line.is_empty() {
                if let Some(byte) = last_space.filter(|&b| !line[..b].trim().is_empty()) {
                    let rest = line[byte + 1..].to_string();
                    line.truncate(byte);
                    lines.push(std::mem::take(&mut line));
                    line = rest;
                    col = display_width(&line);
                    last_space = None;
                    if col + cw > width && col > 0 {
                        lines.push(std::mem::take(&mut line));
                        col = 0;
                    }
                } else {
                    lines.push(std::mem::take(&mut line));
                    col = 0;
                }
            }
            if ch == ' ' {
                last_space = Some(line.len());
            }
            line.push(ch);
            col += cw;
        }
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

pub struct ThinkFilter {
    open: bool,
    buf: String,
}

fn trailing_tag_prefix_len(text: &str, tag: &str) -> usize {
    let text = text.as_bytes();
    let tag = tag.as_bytes();
    (1..tag.len())
        .rev()
        .find(|size| {
            let suffix = *size;
            text.len() >= suffix && text[text.len() - suffix..] == tag[..suffix]
        })
        .unwrap_or(0)
}

impl ThinkFilter {
    pub fn new() -> Self {
        Self {
            open: false,
            buf: String::new(),
        }
    }

    pub fn reset(&mut self) {
        self.open = false;
        self.buf.clear();
    }

    pub fn finish(&mut self) -> (String, String) {
        let remainder = std::mem::take(&mut self.buf);
        self.reset();
        (remainder, String::new())
    }

    pub fn feed(&mut self, chunk: &str) -> (String, String) {
        self.buf.push_str(chunk);
        let mut visible = String::new();
        let mut hidden = String::new();
        loop {
            if self.open {
                if let Some(end) = self.buf.find("</think>") {
                    hidden.push_str(&self.buf[..end]);
                    self.buf.drain(..end + "</think>".len());
                    self.open = false;
                    continue;
                }
                break;
            }
            if let Some(start) = self.buf.find("<think>") {
                visible.push_str(&self.buf[..start]);
                self.buf.drain(..start + "<think>".len());
                self.open = true;
                continue;
            }
            let hold = trailing_tag_prefix_len(&self.buf, "<think>");
            let cut = self.buf.len() - hold;
            visible.push_str(&self.buf[..cut]);
            self.buf.drain(..cut);
            break;
        }
        (visible, hidden)
    }
}

impl Default for ThinkFilter {
    fn default() -> Self {
        Self::new()
    }
}

pub fn url_spans(line: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let mut from = 0usize;
    while from < line.len() {
        let rest = &line[from..];
        let rel = rest
            .find("https://")
            .into_iter()
            .chain(rest.find("http://"))
            .min();
        let Some(rel) = rel else {
            break;
        };
        let start = from + rel;
        let after = &line[start..];
        let raw_end = after
            .find(|ch: char| {
                ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'' | '\u{2500}'..='\u{259f}')
            })
            .unwrap_or(after.len());
        let mut url: String = after[..raw_end].to_string();
        while url.ends_with(['.', ',', ';', ':', '!', '?']) {
            url.pop();
        }
        if url.ends_with(')') && !url[..url.len() - 1].contains('(') {
            url.pop();
        }
        if url.ends_with(']') && !url.contains('[') {
            url.pop();
        }
        if url.starts_with("https://") || url.starts_with("http://") {
            let col0 = display_width(&line[..start]);
            let col1 = col0 + display_width(&url).saturating_sub(1);
            out.push((col0, col1, url));
        }
        from = start + raw_end.max(1);
        if from <= start {
            from = start + 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrollbar_thumb_lands_on_the_clicked_row() {
        let total = 100;
        let view = 20;
        for rel in 0..view {
            let scroll = bar_scroll(rel, total, view);
            assert_eq!(bar_thumb(scroll, total, view), rel.min(view - 1));
        }
        assert_eq!(bar_scroll(0, total, view), 0);
        assert_eq!(bar_scroll(view - 1, total, view), total - view);
    }

    #[test]
    fn wraps_on_word() {
        let lines = wrap_words("hello world", 8);
        assert_eq!(lines, vec!["hello".to_string(), "world".to_string()]);
    }

    #[test]
    fn cursor_at_end() {
        let layout = layout_input("ab", 2, 10);
        assert_eq!(layout.cursor_line, 0);
        assert_eq!(layout.cursor_col, 2);
    }

    #[test]
    fn cursor_before_wrap() {
        let layout = layout_input("ab", 1, 1);
        assert_eq!(layout.lines, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(layout.cursor_line, 1);
        assert_eq!(layout.cursor_col, 0);
    }

    #[test]
    fn strips_think_tags() {
        let mut filter = ThinkFilter::new();
        let (visible, hidden) = filter.feed("A<think>secret</think>B");
        assert_eq!(visible, "AB");
        assert_eq!(hidden, "secret");
    }

    #[test]
    fn strips_think_tags_streamed_in_chunks() {
        let mut filter = ThinkFilter::new();
        let (v1, h1) = filter.feed("Debut <thi");
        assert_eq!(v1, "Debut ");
        assert_eq!(h1, "");

        let (v2, h2) = filter.feed("nk>analyse profonde</thi");
        assert_eq!(v2, "");
        assert_eq!(h2, "");

        let (v3, h3) = filter.feed("nk> suite");
        assert_eq!(v3, " suite");
        assert_eq!(h3, "analyse profonde");
    }

    #[test]
    fn finish_returns_unclosed_think_as_visible() {
        let mut filter = ThinkFilter::new();
        let (visible, hidden) = filter.feed("<think>secret");
        assert_eq!(visible, "");
        assert_eq!(hidden, "");
        let (visible, hidden) = filter.finish();
        assert!(visible.contains("secret"));
        assert_eq!(hidden, "");
    }

    #[test]
    fn char_width_uses_unicode_width_including_zero() {
        assert_eq!(char_width('a'), 1);
        assert_eq!(char_width('你'), 2);
        assert_eq!(char_width('\u{200b}'), 0);
        assert_eq!(char_width('\n'), 0);
        assert_eq!(display_width("abc"), 3);
    }

    #[test]
    fn encodes_base64_accurately() {
        assert_eq!(base64(b"hello world"), "aGVsbG8gd29ybGQ=");
        assert_eq!(base64(b"Tender"), "VGVuZGVy");
        assert_eq!(base64(b""), "");
    }

    #[test]
    fn one_line_collapses_and_clips() {
        assert_eq!(one_line("  a \n b  ", 10), "a b");
        assert_eq!(one_line("abcdef", 3), "abc…");
    }

    #[test]
    fn clips_string_with_ellipsis() {
        assert_eq!(clip("Hello", 4), "Hel…");
        assert_eq!(clip("Court", 10), "Court");
        assert_eq!(clip("Test", 0), "");
    }

    #[test]
    fn computes_display_width() {
        assert_eq!(display_width("abc"), 3);
        assert_eq!(display_width("éàç"), 3);
    }

    #[test]
    fn finds_case_insensitive_ranges_on_char_boundaries() {
        assert_eq!(find_ignore_case("Hello ÉTÉ", "été"), Some((6, 11)));
        let dotted = find_ignore_case("AİB", "i\u{0307}").expect("match");
        let hay = "AİB";
        assert!(hay.is_char_boundary(dotted.0));
        assert!(hay.is_char_boundary(dotted.1));
        assert_eq!(&hay[dotted.0..dotted.1], "İ");
        assert_eq!(find_ignore_case("abc", ""), None);
    }

    #[test]
    fn url_spans_finds_http_links_and_trims_punctuation() {
        let spans = url_spans("see https://example.com/a, and http://x.test/y).");
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].2, "https://example.com/a");
        assert_eq!(spans[1].2, "http://x.test/y");
    }

    #[test]
    fn word_columns_selects_the_word_under_the_cursor() {
        assert_eq!(word_columns("hello world", 1), Some((0, 4)));
        assert_eq!(word_columns("hello world", 6), Some((6, 10)));
        assert_eq!(word_columns("hello world", 5), Some((5, 5)));
    }

    #[test]
    fn regression_wrap_words_indented_url_and_url_spans_box_chars() {
        let wrapped = wrap_words("  https://example.com/very/long/path", 12);
        assert!(!wrapped.is_empty());
        assert!(
            !wrapped[0].trim().is_empty(),
            "leading whitespace before oversized word must not leave an empty first line: {wrapped:?}"
        );

        let spans = url_spans("https://example.com/a┌bar");
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].2, "https://example.com/a");
    }
}
