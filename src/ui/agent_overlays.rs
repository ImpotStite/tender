use ratatui::layout::Margin;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use crate::harness::types::{PermissionRequest, QuestionPromptState, QuestionRequest};
use crate::text::{clip, display_width, wrap_words};
use crate::theme::Theme;
use crate::ui::agent::push_diff_lines;

fn modal_rect(area: Rect, max_w: u16, max_h: u16) -> Rect {
    if area.width == 0 || area.height == 0 {
        return Rect::default();
    }
    let width = max_w.min(area.width.saturating_sub(2).max(1)).max(1);
    let height = max_h.min(area.height.saturating_sub(2).max(1)).max(1);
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
    let want_h = if req.diff.is_some() { 18 } else { 10 };
    let rect = modal_rect(area, 76, want_h);
    if rect.width < 8 || rect.height < 4 {
        return rect;
    }

    let title = format!(
        " Permission ({}/{}) · {} ",
        queue_index + 1,
        queue_total.max(1),
        req.permission
    );
    let hint = " [y] Once · [a] Always · [n] Deny · [Esc] ";
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.yellow))
        .title(Span::styled(
            clip(&title, rect.width.saturating_sub(2) as usize),
            Style::default()
                .fg(theme.yellow)
                .add_modifier(Modifier::BOLD),
        ))
        .title_bottom(Span::styled(
            clip(hint, rect.width.saturating_sub(2) as usize),
            Style::default().fg(theme.muted),
        ))
        .style(Style::default().bg(theme.surface).fg(theme.fg));

    let inner = block.inner(rect).inner(Margin::new(1, 0));
    frame.render_widget(Clear, rect);
    frame.render_widget(block, rect);
    if inner.width < 4 || inner.height == 0 {
        return rect;
    }

    let w = inner.width as usize;
    let mut lines = Vec::new();
    let target = req
        .filepath
        .as_deref()
        .or(req.command.as_deref())
        .or_else(|| req.patterns.first().map(String::as_str))
        .unwrap_or(&req.permission);
    for wrapped in wrap_words(target, w).into_iter().take(2) {
        lines.push(Line::from(Span::styled(
            wrapped,
            Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
        )));
    }
    if !req.always.is_empty() {
        lines.push(Line::from(Span::styled(
            clip(&format!("always scope: {}", req.always.join(", ")), w),
            Style::default().fg(theme.muted),
        )));
    }
    if let Some(diff) = req.diff.as_deref().filter(|d| !d.trim().is_empty()) {
        lines.push(Line::from(""));
        let max_diff = (inner.height as usize).saturating_sub(lines.len()).max(1);
        push_diff_lines(&mut lines, diff, w, max_diff, "", theme);
    }

    frame.render_widget(Paragraph::new(Text::from(lines)), inner);
    rect
}

pub fn draw_question_modal(
    frame: &mut Frame,
    area: Rect,
    req: &QuestionRequest,
    state: &QuestionPromptState,
    theme: &Theme,
) -> Rect {
    let rect = modal_rect(area, 76, 18);
    if rect.width < 8 || rect.height < 4 {
        return rect;
    }

    let total_q = req.questions.len().max(1);
    let q_idx = state.question_index.min(total_q.saturating_sub(1));
    let current = req.questions.get(q_idx);
    let header = current.map(|q| q.header.as_str()).unwrap_or("Question");
    let title = format!(" Question ({}/{}) · {} ", q_idx + 1, total_q, header);
    let hint = if current.is_some_and(|q| q.custom) {
        " ↑/↓ Choose · Enter Submit · Tab Custom · Esc Reject "
    } else {
        " ↑/↓ Choose · Enter Submit · Esc Reject "
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.cyan))
        .title(Span::styled(
            clip(&title, rect.width.saturating_sub(2) as usize),
            Style::default().fg(theme.cyan).add_modifier(Modifier::BOLD),
        ))
        .title_bottom(Span::styled(
            clip(hint, rect.width.saturating_sub(2) as usize),
            Style::default().fg(theme.muted),
        ))
        .style(Style::default().bg(theme.surface).fg(theme.fg));

    let inner = block.inner(rect).inner(Margin::new(1, 0));
    frame.render_widget(Clear, rect);
    frame.render_widget(block, rect);
    if inner.width < 4 || inner.height == 0 {
        return rect;
    }

    let w = inner.width as usize;
    let h = inner.height as usize;
    let mut lines = Vec::new();
    if let Some(q) = current {
        for wrapped in wrap_words(&q.question, w).into_iter().take(3) {
            lines.push(Line::from(Span::styled(
                wrapped,
                Style::default().fg(theme.fg).add_modifier(Modifier::BOLD),
            )));
        }
        lines.push(Line::from(""));

        let reserve_custom = if q.custom { 2 } else { 0 };
        let opt_slots = h.saturating_sub(lines.len() + reserve_custom);
        let opt_len = q.options.len();
        let (opt_start, opt_end) = if opt_len <= opt_slots {
            (0, opt_len)
        } else if opt_slots == 0 {
            (0, 0)
        } else {
            let sel = state.selected_option.min(opt_len.saturating_sub(1));
            let half = opt_slots / 2;
            let start = sel
                .saturating_sub(half)
                .min(opt_len.saturating_sub(opt_slots));
            (start, (start + opt_slots).min(opt_len))
        };

        for (idx, opt) in q.options.iter().enumerate().take(opt_end).skip(opt_start) {
            let selected = !state.custom_mode && idx == state.selected_option;
            let row_bg = if selected {
                theme.surface_hi
            } else {
                theme.surface
            };
            let marker = if selected { "▸ " } else { "  " };
            let label = format!("{marker}{}", opt.label);
            let shown_label = clip(&label, w);
            let desc = if opt.description.trim().is_empty() {
                String::new()
            } else {
                format!(" — {}", opt.description)
            };
            lines.push(Line::from(vec![
                Span::styled(
                    shown_label.clone(),
                    Style::default()
                        .fg(if selected { theme.cyan } else { theme.fg })
                        .bg(row_bg)
                        .add_modifier(if selected {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
                Span::styled(
                    clip(&desc, w.saturating_sub(display_width(&shown_label))),
                    Style::default().fg(theme.muted).bg(row_bg),
                ),
            ]));
        }
        if q.custom {
            lines.push(Line::from(""));
            let active = state.custom_mode;
            let cursor = if active { "_" } else { "" };
            let prefix = "Custom answer: ";
            let text = if state.custom_input.is_empty() && !active {
                "Custom answer: (press Tab to type)".to_string()
            } else {
                let full = format!("{prefix}{}{cursor}", state.custom_input);
                if display_width(&full) <= w {
                    full
                } else {
                    let prefix_w = display_width(prefix);
                    let tail_budget = w.saturating_sub(prefix_w + 1);
                    let with_cursor = format!("{}{cursor}", state.custom_input);
                    let mut chars: Vec<char> = with_cursor.chars().collect();
                    chars.reverse();
                    let mut kept = String::new();
                    let mut acc = 0usize;
                    for ch in chars {
                        let cw = crate::text::char_width(ch);
                        if acc + cw > tail_budget {
                            break;
                        }
                        acc += cw;
                        kept.push(ch);
                    }
                    let tail: String = kept.chars().rev().collect();
                    format!("{prefix}…{tail}")
                }
            };
            lines.push(Line::from(Span::styled(
                clip(&text, w),
                Style::default().fg(if active { theme.yellow } else { theme.muted }),
            )));
        }
    }

    frame.render_widget(Paragraph::new(Text::from(lines)), inner);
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
    fn renders_permission_and_question_modals_across_sizes() {
        let theme = Theme::get(ThemeId::DEFAULT);
        let perm = PermissionRequest {
            id: "per_1".to_string(),
            session_id: "ses_1".to_string(),
            permission: "edit".to_string(),
            patterns: vec!["src/main.rs".to_string()],
            always: vec!["*".to_string()],
            filepath: Some("src/main.rs".to_string()),
            command: None,
            diff: Some("@@ -1 +1 @@\n-old\n+new".to_string()),
            call_id: Some("call_1".to_string()),
        };
        let question = QuestionRequest {
            id: "que_1".to_string(),
            session_id: "ses_1".to_string(),
            questions: vec![QuestionItem {
                header: "Target".to_string(),
                question: "Which component should run?".to_string(),
                options: vec![
                    QuestionOption {
                        label: "Proxy".to_string(),
                        description: "Run local proxy".to_string(),
                    },
                    QuestionOption {
                        label: "Client".to_string(),
                        description: "Run SSE client".to_string(),
                    },
                ],
                multiple: false,
                custom: true,
            }],
            call_id: Some("call_2".to_string()),
        };
        let state = QuestionPromptState {
            custom_mode: false,
            ..QuestionPromptState::default()
        };

        for (w, h) in [(24u16, 8u16), (60, 20), (120, 36)] {
            let backend = TestBackend::new(w, h);
            let mut terminal = Terminal::new(backend).expect("terminal");
            terminal
                .draw(|frame| {
                    let area = frame.area();
                    let r1 = draw_permission_modal(frame, area, &perm, 0, 2, &theme);
                    assert!(r1.width <= w && r1.height <= h);
                })
                .expect("draw perm");
            if w >= 60 {
                let text: String = terminal
                    .backend()
                    .buffer()
                    .content()
                    .iter()
                    .map(|c| c.symbol())
                    .collect();
                assert!(text.contains("Permission (1/2)"));
                assert!(text.contains("src/main.rs"));
                assert!(text.contains("+new"));
            }

            let backend2 = TestBackend::new(w, h);
            let mut terminal2 = Terminal::new(backend2).expect("terminal2");
            terminal2
                .draw(|frame| {
                    let area = frame.area();
                    let r2 = draw_question_modal(frame, area, &question, &state, &theme);
                    assert!(r2.width <= w && r2.height <= h);
                })
                .expect("draw question");
            if w >= 60 {
                let text: String = terminal2
                    .backend()
                    .buffer()
                    .content()
                    .iter()
                    .map(|c| c.symbol())
                    .collect();
                assert!(text.contains("Target"));
                assert!(text.contains("Proxy"));
                assert!(text.contains("Client"));
            }
        }
    }
}
