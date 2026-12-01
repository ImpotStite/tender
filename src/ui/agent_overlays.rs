#![allow(dead_code)]

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use crate::harness::types::{PermissionRequest, QuestionPromptState, QuestionRequest};
use crate::theme::Theme;

fn modal_rect(area: Rect, max_w: u16, max_h: u16) -> Rect {
    if area.width == 0 || area.height == 0 {
        return Rect::default();
    }
    let width = max_w.min(area.width).max(1);
    let height = max_h.min(area.height).max(1);
    Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    )
}

pub fn draw_permission_modal(
    frame: &mut Frame,
    area: Rect,
    req: &PermissionRequest,
    queue_index: usize,
    queue_total: usize,
    theme: &Theme,
) -> Rect {
    let rect = modal_rect(area, 72, 12);
    if rect.width < 4 || rect.height < 3 {
        return rect;
    }
    let title = format!(
        " Permission ({}/{}) · {} ",
        queue_index + 1,
        queue_total.max(1),
        req.permission
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.yellow))
        .title(Line::styled(
            title,
            Style::default()
                .fg(theme.yellow)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(theme.surface).fg(theme.fg));
    let inner = block.inner(rect);
    frame.render_widget(Clear, rect);
    frame.render_widget(block, rect);
    if inner.width > 0 && inner.height > 0 {
        let target = req
            .filepath
            .as_deref()
            .or(req.command.as_deref())
            .or_else(|| req.patterns.first().map(String::as_str))
            .unwrap_or(&req.permission);
        frame.render_widget(
            Paragraph::new(format!("{target}\n[y] Once · [a] Always · [n] Deny")),
            inner,
        );
    }
    rect
}

pub fn draw_question_modal(
    frame: &mut Frame,
    area: Rect,
    req: &QuestionRequest,
    state: &QuestionPromptState,
    theme: &Theme,
) -> Rect {
    let rect = modal_rect(area, 72, 14);
    if rect.width < 4 || rect.height < 3 {
        return rect;
    }
    let header = req
        .questions
        .get(state.question_index)
        .map(|q| q.header.as_str())
        .unwrap_or("Question");
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.cyan))
        .title(Line::styled(
            format!(" {header} "),
            Style::default().fg(theme.cyan).add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(theme.surface).fg(theme.fg));
    let inner = block.inner(rect);
    frame.render_widget(Clear, rect);
    frame.render_widget(block, rect);
    if inner.width > 0 && inner.height > 0 {
        let prompt = req
            .questions
            .get(state.question_index)
            .map(|q| q.question.as_str())
            .unwrap_or("");
        frame.render_widget(Paragraph::new(prompt), inner);
    }
    rect
}

#[cfg(test)]
mod tests {
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use super::*;
    use crate::harness::types::{QuestionItem, QuestionOption};
    use crate::theme::ThemeId;

    #[test]
    fn renders_agent_modals_across_sizes_without_panic() {
        let theme = Theme::get(ThemeId::DEFAULT);
        let perm = PermissionRequest {
            id: "per_1".to_string(),
            session_id: "ses_1".to_string(),
            permission: "edit".to_string(),
            patterns: vec!["src/main.rs".to_string()],
            always: vec!["*".to_string()],
            filepath: Some("src/main.rs".to_string()),
            command: None,
            diff: None,
            call_id: Some("call_1".to_string()),
        };
        let question = QuestionRequest {
            id: "que_1".to_string(),
            session_id: "ses_1".to_string(),
            questions: vec![QuestionItem {
                header: "Target".to_string(),
                question: "Which component should run?".to_string(),
                options: vec![QuestionOption {
                    label: "Proxy".to_string(),
                    description: "Run local proxy".to_string(),
                }],
                multiple: false,
                custom: true,
            }],
            call_id: Some("call_2".to_string()),
        };
        let state = QuestionPromptState::default();

        for (w, h) in [(24u16, 8u16), (60, 20), (120, 36)] {
            let backend = TestBackend::new(w, h);
            let mut terminal = Terminal::new(backend).expect("terminal");
            terminal
                .draw(|frame| {
                    let area = frame.area();
                    let r1 = draw_permission_modal(frame, area, &perm, 0, 2, &theme);
                    let r2 = draw_question_modal(frame, area, &question, &state, &theme);
                    assert!(r1.width <= w && r1.height <= h);
                    assert!(r2.width <= w && r2.height <= h);
                })
                .expect("draw");
        }
    }
}
