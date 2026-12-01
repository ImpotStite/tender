#![allow(dead_code)]

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::harness::types::{ContextGauge, FileDiff, SubagentItem, ToolCallItem};
use crate::text::clip;
use crate::theme::Theme;

pub fn render_tool_card(
    item: &ToolCallItem,
    expanded: bool,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let label = format!(
        "[{}] {} {}",
        if expanded { "-" } else { "+" },
        item.tool,
        item.input_summary
    );
    vec![Line::from(Span::styled(
        clip(&label, width.max(1)),
        Style::default().fg(theme.muted),
    ))]
}

pub fn render_diff_block(
    diff: &FileDiff,
    expanded: bool,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let label = format!(
        "[{}] {} (+{} -{})",
        if expanded { "-" } else { "+" },
        diff.file,
        diff.additions,
        diff.deletions
    );
    vec![Line::from(Span::styled(
        clip(&label, width.max(1)),
        Style::default().fg(theme.cyan),
    ))]
}

pub fn render_subagents(items: &[SubagentItem], width: usize, theme: &Theme) -> Vec<Line<'static>> {
    items
        .iter()
        .map(|sub| {
            let label = format!("@{} {}", sub.agent, sub.description);
            Line::from(Span::styled(
                clip(&label, width.max(1)),
                Style::default().fg(theme.purple),
            ))
        })
        .collect()
}

pub fn render_context_gauge(gauge: ContextGauge, compacting: bool, theme: &Theme) -> Line<'static> {
    let label = if compacting {
        format!("compacting · {}%", gauge.percent())
    } else {
        format!(
            "{} / {} ({}%)",
            gauge.used_tokens,
            gauge.window_tokens,
            gauge.percent()
        )
    };
    Line::from(Span::styled(label, Style::default().fg(theme.muted)))
}

#[cfg(test)]
mod tests {
    use ratatui::backend::TestBackend;
    use ratatui::layout::Rect;
    use ratatui::text::Text;
    use ratatui::widgets::Paragraph;
    use ratatui::Terminal;

    use super::*;
    use crate::harness::types::ToolCallStatus;
    use crate::theme::ThemeId;

    fn render_lines(lines: Vec<Line<'static>>, width: u16, height: u16) {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("terminal");
        terminal
            .draw(|frame| {
                let area = Rect::new(0, 0, width, height);
                frame.render_widget(Paragraph::new(Text::from(lines)), area);
            })
            .expect("draw");
    }

    #[test]
    fn renders_agent_widgets_across_widths_without_panic() {
        let theme = Theme::get(ThemeId::DEFAULT);
        let tool = ToolCallItem {
            id: "call_1".to_string(),
            message_id: "msg_1".to_string(),
            tool: "read".to_string(),
            title: Some("Read file".to_string()),
            status: ToolCallStatus::Completed,
            input_summary: "src/main.rs".to_string(),
            input_detail: "{}".to_string(),
            output: Some("ok".to_string()),
            diff: None,
            error: None,
            started_ms: Some(1),
            ended_ms: Some(2),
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
            let mut lines = render_tool_card(&tool, false, width as usize, &theme);
            lines.extend(render_diff_block(&diff, true, width as usize, &theme));
            lines.extend(render_subagents(&subagents, width as usize, &theme));
            lines.push(render_context_gauge(gauge, false, &theme));
            render_lines(lines, width, 10);
        }
    }
}
