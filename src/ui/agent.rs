use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::harness::types::{ContextGauge, FileDiff, SubagentItem, ToolCallItem, ToolCallStatus};
use crate::text::{clip, display_width, wrap_words};
use crate::theme::Theme;

const MAX_EXPANDED_OUTPUT_LINES: usize = 16;
const MAX_EXPANDED_DIFF_LINES: usize = 24;

fn sanitize_single_line(s: &str, max_w: usize) -> String {
    let flat = s.replace('\t', "    ").replace(['\r', '\n'], " ");
    let collapsed: String = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    clip(&collapsed, max_w)
}

fn clamp_line(line: Line<'static>, width: usize) -> Line<'static> {
    let mut spans = line.spans;
    loop {
        let total: usize = spans
            .iter()
            .map(|span| display_width(span.content.as_ref()))
            .sum();
        if total <= width || spans.is_empty() {
            break;
        }
        let over = total - width;
        let Some(idx) = spans
            .iter()
            .rposition(|span| display_width(span.content.as_ref()) > 0)
        else {
            break;
        };
        let w = display_width(spans[idx].content.as_ref());
        let keep = w.saturating_sub(over);
        let style = spans[idx].style;
        if keep == 0 {
            spans.remove(idx);
            continue;
        }
        let next = clip(spans[idx].content.as_ref(), keep);
        if display_width(&next) >= w {
            spans.remove(idx);
            continue;
        }
        spans[idx] = Span::styled(next, style);
    }
    Line::from(spans)
}

fn clamp_lines(lines: Vec<Line<'static>>, width: usize) -> Vec<Line<'static>> {
    lines
        .into_iter()
        .map(|line| clamp_line(line, width))
        .collect()
}

fn clip_parts_to_budget(parts: &mut [String], budget: usize) {
    let mut used: usize = parts.iter().map(|part| display_width(part)).sum();
    if used <= budget {
        return;
    }
    for part in parts.iter_mut().rev() {
        if used <= budget {
            break;
        }
        let w = display_width(part);
        let keep = w.saturating_sub(used - budget);
        let next = clip(part, keep);
        used = used - w + display_width(&next);
        *part = next;
    }
}

fn status_glyph(status: ToolCallStatus, theme: &Theme) -> (&'static str, Color) {
    match status {
        ToolCallStatus::Pending => ("○", theme.muted),
        ToolCallStatus::Running => ("◐", theme.yellow),
        ToolCallStatus::Completed => ("●", theme.green),
        ToolCallStatus::Error => ("✕", theme.red),
    }
}

fn format_duration(started: Option<u64>, ended: Option<u64>) -> Option<String> {
    let (Some(start), Some(end)) = (started, ended) else {
        return None;
    };
    let ms = end.saturating_sub(start);
    if ms < 1_000 {
        Some(format!("{ms}ms"))
    } else {
        Some(format!("{:.1}s", ms as f64 / 1_000.0))
    }
}

fn compact_tokens(tokens: u32) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{}k", tokens / 1_000)
    } else {
        tokens.to_string()
    }
}

fn diff_line_style(line: &str, theme: &Theme) -> Style {
    if line.starts_with("+++")
        || line.starts_with("---")
        || line.starts_with("Index:")
        || line.starts_with("===")
    {
        Style::default().fg(theme.muted)
    } else if line.starts_with("@@") {
        Style::default().fg(theme.cyan)
    } else if line.starts_with('+') {
        Style::default().fg(theme.green)
    } else if line.starts_with('-') {
        Style::default().fg(theme.red)
    } else {
        Style::default().fg(theme.fg)
    }
}

pub(crate) fn push_diff_lines(
    out: &mut Vec<Line<'static>>,
    patch: &str,
    width: usize,
    max_lines: usize,
    indent: &str,
    theme: &Theme,
) {
    let content_w = width.saturating_sub(display_width(indent)).max(1);
    let total = patch.lines().count();
    let truncated = total > max_lines && max_lines >= 2;
    let take_n = if truncated { max_lines - 1 } else { max_lines };
    for line in patch.lines().take(take_n) {
        let expanded = line.replace('\t', "    ");
        let style = diff_line_style(&expanded, theme);
        out.push(Line::from(vec![
            Span::styled(indent.to_string(), Style::default().fg(theme.line)),
            Span::styled(clip(&expanded, content_w), style),
        ]));
    }
    if total > take_n {
        out.push(Line::from(vec![
            Span::styled(indent.to_string(), Style::default().fg(theme.line)),
            Span::styled(
                clip(&format!("… {} more diff lines", total - take_n), content_w),
                Style::default().fg(theme.muted),
            ),
        ]));
    }
}

pub fn render_tool_card(
    item: &ToolCallItem,
    expanded: bool,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let safe_w = width.max(1);
    let (glyph, glyph_color) = status_glyph(item.status, theme);
    let fold = if expanded { "▾" } else { "▸" };
    let mut dur = format_duration(item.started_ms, item.ended_ms)
        .map(|d| format!(" ({d})"))
        .unwrap_or_default();

    let summary_src = item
        .title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&item.input_summary);

    let lead = "  ";
    let fold_s = format!("{fold} ");
    let glyph_s = format!("{glyph} ");
    let fixed = display_width(lead) + display_width(&fold_s) + display_width(&glyph_s);
    let rest = safe_w.saturating_sub(fixed);
    let tool_s = clip(&item.tool, rest);
    let after_tool = rest.saturating_sub(display_width(&tool_s));
    if display_width(&dur) > after_tool {
        dur = clip(&dur, after_tool);
    }
    let summary_budget = after_tool.saturating_sub(display_width(&dur));
    let summary = if summary_src.is_empty() || summary_budget <= 1 {
        String::new()
    } else {
        let text = sanitize_single_line(summary_src, summary_budget - 1);
        if text.is_empty() {
            String::new()
        } else {
            format!(" {text}")
        }
    };

    let header = Line::from(vec![
        Span::styled(lead.to_string(), Style::default()),
        Span::styled(fold_s, Style::default().fg(theme.muted)),
        Span::styled(glyph_s, Style::default().fg(glyph_color)),
        Span::styled(
            tool_s,
            Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
        ),
        Span::styled(summary, Style::default().fg(theme.muted)),
        Span::styled(dur, Style::default().fg(theme.muted)),
    ]);

    let mut lines = vec![header];
    if !expanded {
        return clamp_lines(lines, safe_w);
    }

    let body_w = safe_w.saturating_sub(6).max(1);
    if !item.input_detail.trim().is_empty() {
        for wrapped in wrap_words(&item.input_detail, body_w).into_iter().take(6) {
            lines.push(Line::from(vec![
                Span::styled("    │ ", Style::default().fg(theme.line)),
                Span::styled(wrapped, Style::default().fg(theme.muted)),
            ]));
        }
    }

    if let Some(diff) = item.diff.as_deref().filter(|d| !d.trim().is_empty()) {
        push_diff_lines(
            &mut lines,
            diff,
            safe_w,
            MAX_EXPANDED_DIFF_LINES,
            "    │ ",
            theme,
        );
    } else if let Some(output) = item.output.as_deref().filter(|o| !o.trim().is_empty()) {
        let total = output.lines().count();
        for line in output.lines().take(MAX_EXPANDED_OUTPUT_LINES) {
            let expanded = line.replace('\t', "    ");
            lines.push(Line::from(vec![
                Span::styled("    │ ", Style::default().fg(theme.line)),
                Span::styled(clip(&expanded, body_w), Style::default().fg(theme.fg)),
            ]));
        }
        if total > MAX_EXPANDED_OUTPUT_LINES {
            lines.push(Line::from(vec![
                Span::styled("    │ ", Style::default().fg(theme.line)),
                Span::styled(
                    clip(
                        &format!("… {} more lines", total - MAX_EXPANDED_OUTPUT_LINES),
                        body_w,
                    ),
                    Style::default().fg(theme.muted),
                ),
            ]));
        }
    }

    if let Some(err) = item.error.as_deref().filter(|e| !e.trim().is_empty()) {
        for wrapped in wrap_words(err, body_w) {
            lines.push(Line::from(vec![
                Span::styled("    │ ", Style::default().fg(theme.red)),
                Span::styled(wrapped, Style::default().fg(theme.red)),
            ]));
        }
    }

    clamp_lines(lines, safe_w)
}

pub fn render_diff_block(
    diff: &FileDiff,
    expanded: bool,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let safe_w = width.max(1);
    let fold = if expanded { "▾" } else { "▸" };
    let status_tag = diff
        .status
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|s| format!(" [{s}]"))
        .unwrap_or_default();
    let plus_s = format!(" +{}", diff.additions);
    let minus_s = format!(" -{}", diff.deletions);
    let fold_s = format!("{fold} ");
    let fixed = display_width("  ") + display_width(&fold_s);
    let rest = safe_w.saturating_sub(fixed);
    let mut tail = [status_tag, plus_s, minus_s];
    let tail_w: usize = tail.iter().map(|part| display_width(part)).sum();
    let file_label = if tail_w >= rest {
        clip_parts_to_budget(&mut tail, rest);
        String::new()
    } else {
        clip(&diff.file, rest - tail_w)
    };
    let [status_tag, plus_s, minus_s] = tail;

    let mut lines = vec![Line::from(vec![
        Span::styled("  ", Style::default()),
        Span::styled(fold_s, Style::default().fg(theme.muted)),
        Span::styled(
            file_label,
            Style::default().fg(theme.cyan).add_modifier(Modifier::BOLD),
        ),
        Span::styled(status_tag, Style::default().fg(theme.muted)),
        Span::styled(plus_s, Style::default().fg(theme.green)),
        Span::styled(minus_s, Style::default().fg(theme.red)),
    ])];

    if expanded && !diff.patch.trim().is_empty() {
        push_diff_lines(
            &mut lines,
            &diff.patch,
            safe_w,
            MAX_EXPANDED_DIFF_LINES,
            "    │ ",
            theme,
        );
    }
    clamp_lines(lines, safe_w)
}

pub fn render_subagents(items: &[SubagentItem], width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let safe_w = width.max(1);
    items
        .iter()
        .map(|sub| {
            let (glyph, glyph_color) = status_glyph(sub.status, theme);
            let glyph_s = format!("{glyph} ");
            let fixed = display_width("  ") + display_width(&glyph_s);
            let rest = safe_w.saturating_sub(fixed);
            let mut agent_s = format!("@{}", sub.agent);
            if display_width(&agent_s) > rest {
                agent_s = clip(&agent_s, rest);
            }
            let desc_budget = rest.saturating_sub(display_width(&agent_s));
            let desc = if sub.description.trim().is_empty() || desc_budget <= 1 {
                String::new()
            } else {
                let text = sanitize_single_line(&sub.description, desc_budget - 1);
                if text.is_empty() {
                    String::new()
                } else {
                    format!(" {text}")
                }
            };
            clamp_line(
                Line::from(vec![
                    Span::styled("  ", Style::default()),
                    Span::styled(glyph_s, Style::default().fg(glyph_color)),
                    Span::styled(
                        agent_s,
                        Style::default()
                            .fg(theme.purple)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(desc, Style::default().fg(theme.muted)),
                ]),
                safe_w,
            )
        })
        .collect()
}

pub fn render_context_gauge(gauge: ContextGauge, compacting: bool, theme: &Theme) -> Line<'static> {
    let pct = gauge.percent();
    let color = if pct >= 90 {
        theme.red
    } else if pct >= 75 {
        theme.yellow
    } else {
        theme.green
    };
    let mut spans = vec![
        Span::styled(
            format!(
                "{} / {} ",
                compact_tokens(gauge.used_tokens),
                compact_tokens(gauge.window_tokens)
            ),
            Style::default().fg(theme.muted),
        ),
        Span::styled(format!("({pct}%)"), Style::default().fg(color)),
    ];
    if compacting {
        spans.push(Span::styled(
            " ⟳ compacting",
            Style::default()
                .fg(theme.yellow)
                .add_modifier(Modifier::BOLD),
        ));
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use ratatui::backend::TestBackend;
    use ratatui::layout::Rect;
    use ratatui::text::Text;
    use ratatui::widgets::Paragraph;
    use ratatui::Terminal;

    use super::*;
    use crate::theme::ThemeId;

    fn render_buffer_text(lines: Vec<Line<'static>>, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| {
                let area = Rect::new(0, 0, width, height);
                frame.render_widget(Paragraph::new(Text::from(lines)), area);
            })
            .expect("draw");
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    }

    #[test]
    fn renders_tool_diff_subagent_and_gauge_across_widths() {
        let theme = Theme::get(ThemeId::DEFAULT);
        let tool = ToolCallItem {
            id: "call_1".to_string(),
            message_id: "msg_1".to_string(),
            tool: "edit".to_string(),
            title: Some("src/main.rs".to_string()),
            status: ToolCallStatus::Completed,
            input_summary: "src/main.rs".to_string(),
            input_detail: "{\"filePath\":\"src/main.rs\"}".to_string(),
            output: Some("Edit applied successfully.".to_string()),
            diff: Some("@@ -1,1 +1,1 @@\n-old\n+new".to_string()),
            error: None,
            started_ms: Some(100),
            ended_ms: Some(176),
        };
        let diff = FileDiff {
            file: "src/main.rs".to_string(),
            patch: "@@ -1 +1 @@\n-old\n+new".to_string(),
            additions: 1,
            deletions: 1,
            status: Some("modified".to_string()),
        };
        let subagents = vec![SubagentItem {
            id: "sub_1".to_string(),
            agent: "explore".to_string(),
            description: "Inspect repository".to_string(),
            status: ToolCallStatus::Running,
        }];
        let gauge = ContextGauge {
            used_tokens: 42_000,
            window_tokens: 262_144,
        };

        for width in [20u16, 60u16, 120u16] {
            let mut lines = render_tool_card(&tool, true, width as usize, &theme);
            lines.extend(render_diff_block(&diff, true, width as usize, &theme));
            lines.extend(render_subagents(&subagents, width as usize, &theme));
            lines.push(render_context_gauge(gauge, true, &theme));
            let rendered = render_buffer_text(lines, width, 24);
            assert!(rendered.contains("edit"));
            assert!(rendered.contains("42k / 262k"));
            if width >= 40 {
                assert!(rendered.contains("compacting"));
            }
        }

        let gauge_warn = render_context_gauge(
            ContextGauge {
                used_tokens: 200_000,
                window_tokens: 262_144,
            },
            false,
            &theme,
        );
        assert_eq!(gauge_warn.spans[1].style.fg, Some(theme.yellow));

        let gauge_crit = render_context_gauge(
            ContextGauge {
                used_tokens: 245_000,
                window_tokens: 262_144,
            },
            false,
            &theme,
        );
        assert_eq!(gauge_crit.spans[1].style.fg, Some(theme.red));
    }

    fn line_cols(line: &Line<'_>) -> usize {
        line.spans
            .iter()
            .map(|span| crate::text::display_width(span.content.as_ref()))
            .sum()
    }

    #[test]
    fn headers_stay_within_width_when_the_floor_would_overflow() {
        let theme = Theme::get(ThemeId::DEFAULT);
        let tool = ToolCallItem {
            id: "call_long".into(),
            message_id: "msg".into(),
            tool: "edit_a_very_long_tool_name".into(),
            title: Some("src/a/very/long/path/that/must/shrink.rs".into()),
            status: ToolCallStatus::Completed,
            input_summary: "src/a/very/long/path/that/must/shrink.rs".into(),
            input_detail: String::new(),
            output: None,
            diff: None,
            error: None,
            started_ms: Some(1),
            ended_ms: Some(4_200),
        };
        let diff = FileDiff {
            file: "src/a/very/long/path/that/must/shrink.rs".into(),
            patch: String::new(),
            additions: 120,
            deletions: 80,
            status: Some("modified".into()),
        };
        let subagents = vec![SubagentItem {
            id: "sub".into(),
            agent: "explore_repository_deeply".into(),
            description: "Walk every directory and summarize the layout".into(),
            status: ToolCallStatus::Running,
        }];
        for width in [8usize, 20, 40] {
            for line in render_tool_card(&tool, false, width, &theme) {
                assert!(
                    line_cols(&line) <= width,
                    "tool header {}",
                    line_cols(&line)
                );
            }
            for line in render_diff_block(&diff, false, width, &theme) {
                assert!(
                    line_cols(&line) <= width,
                    "diff header {}",
                    line_cols(&line)
                );
            }
            for line in render_subagents(&subagents, width, &theme) {
                assert!(line_cols(&line) <= width, "subagent {}", line_cols(&line));
            }
        }
    }
}
