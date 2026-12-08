use super::*;
use std::time::Instant;

const INPUT_GUTTER: u16 = 4;
const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(450);

fn shortcut_mods(key: KeyEvent) -> (bool, bool, bool) {
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    (control && !alt, alt && !control, shift)
}

impl App {
    pub fn handle(&mut self, event: Event) {
        let previous_input = self.input.clone();
        match event {
            Event::Paste(text) => self.paste_text(&text),
            Event::Key(key)
                if key.kind == KeyEventKind::Press || key.kind == KeyEventKind::Repeat =>
            {
                self.on_key(key);
            }
            Event::Mouse(mouse) => {
                self.on_mouse(mouse);
            }
            _ => {}
        }
        if self.input != previous_input {
            self.draft_dirty = true;
            self.draft_changed_at = Some(std::time::Instant::now());
        }
    }

    pub(super) fn on_mouse(&mut self, mouse: MouseEvent) {
        let pos = (mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::ScrollUp => {
                if self.help {
                    self.help_scroll = self.help_scroll.saturating_sub(1);
                    return;
                }
                if self.modal_open() {
                    return;
                }
                if self.scroll_input_at(pos, -1) {
                    return;
                }
                self.clear_selection();
                self.scroll_lines(-1);
            }
            MouseEventKind::ScrollDown => {
                if self.help {
                    self.help_scroll = self.help_scroll.saturating_add(1);
                    return;
                }
                if self.modal_open() {
                    return;
                }
                if self.scroll_input_at(pos, 1) {
                    return;
                }
                self.clear_selection();
                self.scroll_lines(1);
            }
            MouseEventKind::Down(MouseButton::Middle) => {
                self.paste_clipboard();
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if self.click_outside_modal(pos) && self.close_top_modal() {
                    return;
                }
                if self.try_list_click(pos) {
                    return;
                }
                if self.try_chrome_click(pos) {
                    return;
                }
                if self.try_jump_bottom(pos) {
                    return;
                }
                if self.try_queue_click(pos) {
                    return;
                }
                if self.try_edit_click(pos) {
                    return;
                }
                if !self.in_input(pos) && self.try_open_link_at(pos) {
                    return;
                }
                if self.try_copy_code_at(pos) {
                    return;
                }
                if self.try_fold_click(pos) {
                    return;
                }
                if self.try_scroll_bar(pos) {
                    return;
                }
                if self.try_input_scroll_bar(pos) {
                    return;
                }
                if self.modal_open() {
                    return;
                }
                let clicks = self.register_click(pos);
                if self.in_input(pos) {
                    if clicks == 2 {
                        self.select_input_word_at(pos);
                        return;
                    }
                    if clicks >= 3 {
                        self.select_all_input();
                        return;
                    }
                    self.place_cursor_at(pos);
                    self.input_anchor = Some(self.cursor);
                    self.input_sel_end = Some(self.cursor);
                    self.selecting_input = true;
                    self.clear_selection();
                    return;
                }
                self.clear_input_selection();
                if clicks == 2 {
                    self.select_word_at(pos);
                    return;
                }
                if clicks >= 3 {
                    self.select_line_at(pos.1);
                    return;
                }
                self.place_cursor_at(pos);
                self.select_anchor = Some(pos);
                self.select_end = Some(pos);
                self.selecting = true;
                self.selection_dragged = false;
                self.selection_copy = false;
            }
            MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Moved => {
                if self.dragging_input_scroll {
                    self.jump_input_scroll_to(pos.1);
                    return;
                }
                if self.dragging_scroll {
                    self.jump_scroll_to(pos.1);
                    return;
                }
                if self.selecting_input {
                    self.place_cursor_at(pos);
                    self.input_sel_end = Some(self.cursor);
                    return;
                }
                if self.selecting {
                    self.extend_selection(pos);
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if self.dragging_input_scroll {
                    self.jump_input_scroll_to(pos.1);
                    self.dragging_input_scroll = false;
                    return;
                }
                if self.dragging_scroll {
                    self.jump_scroll_to(pos.1);
                    self.dragging_scroll = false;
                    return;
                }
                if self.selecting_input {
                    self.place_cursor_at(pos);
                    self.input_sel_end = Some(self.cursor);
                    self.selecting_input = false;
                    if self.input_anchor == self.input_sel_end {
                        self.clear_input_selection();
                    }
                    return;
                }
                if !self.selecting {
                    return;
                }
                self.extend_selection(pos);
                self.selecting = false;
                if !self.selection_dragged {
                    self.place_cursor_at(pos);
                    self.clear_selection();
                }
            }
            _ => {}
        }
    }

    fn try_copy_code_at(&mut self, pos: (u16, u16)) -> bool {
        if self.modal_open() {
            return false;
        }
        let Some(content) = self
            .code_hits
            .iter()
            .find(|hit| pos.1 == hit.row && pos.0 >= hit.col_start && pos.0 <= hit.col_end)
            .map(|hit| hit.content.clone())
        else {
            return false;
        };
        if copy_to_clipboard(&content) {
            self.copied_code = Some(content);
        } else {
            self.toast("Could not copy to the clipboard.");
            return true;
        }
        self.copied_code_at = Some(Instant::now());
        self.clear_selection();
        true
    }

    fn try_fold_click(&mut self, pos: (u16, u16)) -> bool {
        if self.modal_open() {
            return false;
        }
        let Some(index) = self
            .fold_hits
            .iter()
            .find(|hit| hit.contains(pos))
            .map(|hit| hit.index)
        else {
            return false;
        };
        let Some(key) = self.fold_keys.get(index).copied() else {
            return false;
        };
        match key {
            crate::app::FoldKey::Code(msg, fence) => {
                let pair = (msg, fence);
                if !self.expanded_code.remove(&pair) {
                    self.expanded_code.insert(pair);
                }
            }
            crate::app::FoldKey::Tool(msg, idx) => {
                let pair = (msg, idx);
                if !self.expanded_tools.remove(&pair) {
                    self.expanded_tools.insert(pair);
                }
            }
            crate::app::FoldKey::Diff(msg, idx) => {
                let pair = (msg, idx);
                if !self.expanded_diffs.remove(&pair) {
                    self.expanded_diffs.insert(pair);
                }
            }
            crate::app::FoldKey::Reasoning(msg) => {
                if !self.expanded_reasoning.remove(&msg) {
                    self.expanded_reasoning.insert(msg);
                }
            }
        }
        self.cache_width = 0;
        true
    }

    fn try_jump_bottom(&mut self, pos: (u16, u16)) -> bool {
        if self.modal_open() {
            return false;
        }
        let hit = self.jump_bottom;
        if hit.width == 0
            || hit.height == 0
            || pos.0 < hit.x
            || pos.0 >= hit.x.saturating_add(hit.width)
            || pos.1 < hit.y
            || pos.1 >= hit.y.saturating_add(hit.height)
        {
            return false;
        }
        self.stick = true;
        self.notify_ready = false;
        self.clear_selection();
        self.clear_input_selection();
        true
    }

    fn try_chrome_click(&mut self, pos: (u16, u16)) -> bool {
        if self.modal_open() {
            return false;
        }
        let Some(hit) = self
            .chrome_hits
            .iter()
            .copied()
            .find(|hit| hit.contains(pos))
        else {
            return false;
        };
        match hit.kind {
            ClickKind::HeaderModel => self.open_model_menu(),
            ClickKind::HeaderEffort => self.open_choice_menu(ChoiceMenu::Effort),
            ClickKind::HeaderTheme => self.open_choice_menu(ChoiceMenu::Theme),
            ClickKind::HeaderWorkspace => {
                self.toast(format!("Workspace: {}", self.workspace.display()));
            }
            ClickKind::Stop => {
                if self.streaming {
                    self.stop();
                    self.toast("Generation stopped.");
                }
            }
            ClickKind::FooterPalette => self.open_palette(),
            ClickKind::FooterStats => self.open_stats(),
            ClickKind::FooterSessions => self.open_session_picker(),
            ClickKind::FooterSearch => self.open_search(""),
            ClickKind::FooterHelp => self.open_help(),
            ClickKind::Toast => {
                if hit.index < self.toasts.len() {
                    self.toasts.remove(hit.index);
                }
            }
            _ => return false,
        }
        true
    }

    fn try_queue_click(&mut self, pos: (u16, u16)) -> bool {
        if self.modal_open() {
            return false;
        }
        let Some(index) = self
            .queue_hits
            .iter()
            .find(|hit| hit.contains(pos))
            .map(|hit| hit.index)
        else {
            return false;
        };
        self.dismiss_queued(index);
        true
    }

    fn try_edit_click(&mut self, pos: (u16, u16)) -> bool {
        if self.modal_open() {
            return false;
        }
        let Some(msg_index) = self
            .edit_hits
            .iter()
            .find(|hit| hit.contains(pos))
            .map(|hit| hit.index)
        else {
            return false;
        };
        self.edit_message_at(msg_index);
        true
    }

    pub(crate) fn edit_message_at(&mut self, msg_index: usize) {
        if msg_index >= self.messages.len() || self.messages[msg_index].kind != Kind::User {
            return;
        }
        self.history_pos = None;
        if self.agent.mode.is_agent() {
            let last_user_idx = self.messages.iter().rposition(|m| m.kind == Kind::User);
            if last_user_idx == Some(msg_index) {
                self.discard_queue();
                self.revert_agent_turn();
            } else {
                self.toast("In Agent mode, use /undo to rewind the latest turn.");
            }
            return;
        }
        self.stop();
        self.discard_queue();
        self.pending_user = None;
        let user_text = self.messages[msg_index].body.clone();
        let user_ordinal = self.messages[..msg_index]
            .iter()
            .filter(|m| m.kind == Kind::User)
            .count();
        self.messages.truncate(msg_index);
        self.agent_synced_msg_count = self.agent_synced_msg_count.min(self.messages.len());
        if let Some(conv_pos) = self
            .conv
            .messages
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.role == crate::history::Role::User)
            .nth(user_ordinal)
            .map(|(i, _)| i)
        {
            self.conv.messages.truncate(conv_pos);
            let _ = self.save_conv();
        }
        self.input = user_text;
        self.cursor = self.input.chars().count();
        self.input_view_scroll = 0;
        self.clear_input_selection();
        self.clear_selection();
        if self.search_open {
            self.close_search();
        }
        self.cache_width = 0;
        self.stick = true;
        self.expanded_code.clear();
        self.expanded_tools.clear();
        self.expanded_diffs.clear();
        self.expanded_reasoning.clear();
        self.toast("Message restored to input. Edit and press Enter to resend.");
    }

    fn dismiss_queued(&mut self, index: usize) {
        if index >= self.messages.len() || self.messages[index].kind != Kind::Queued {
            return;
        }
        let body = self.messages.remove(index).body;
        if let Some(pos) = self.message_queue.iter().position(|text| text == &body) {
            self.message_queue.remove(pos);
        }
        self.cache_width = 0;
        self.push(Message::note(format!(
            "Queued message cancelled: {}",
            clip_note(&body)
        )));
    }

    fn try_list_click(&mut self, pos: (u16, u16)) -> bool {
        if self.help
            || self.setup_open
            || self.stats_open
            || self.search_open
            || !self.agent.pending_permissions.is_empty()
            || self.agent.active_question.is_some()
            || self.session_rename.is_some()
            || self.session_delete_confirm.is_some()
        {
            return false;
        }
        let wanted = if self.palette_open {
            ClickKind::Palette
        } else if self.session_picker_open {
            ClickKind::Session
        } else if self.choice_menu.is_some() {
            ClickKind::Choice
        } else {
            ClickKind::Suggestion
        };
        let Some(hit) = self
            .list_hits
            .iter()
            .copied()
            .find(|hit| hit.kind == wanted && hit.contains(pos))
        else {
            return false;
        };
        match hit.kind {
            ClickKind::Palette => {
                self.palette_selected = hit.index;
                self.confirm_palette();
            }
            ClickKind::Session => {
                self.session_picker_selected = hit.index;
                self.confirm_session();
            }
            ClickKind::Choice => {
                self.choice_selected = hit.index;
                self.confirm_choice();
            }
            ClickKind::Suggestion => {
                self.sug_i = hit.index;
                self.complete();
            }
            _ => {}
        }
        true
    }

    fn try_open_link_at(&mut self, pos: (u16, u16)) -> bool {
        if self.modal_open() {
            return false;
        }
        let Some(url) = self
            .url_hits
            .iter()
            .find(|hit| pos.1 == hit.row && pos.0 >= hit.col_start && pos.0 <= hit.col_end)
            .map(|hit| hit.url.clone())
        else {
            return false;
        };
        open_url(&url);
        self.clear_selection();
        true
    }

    fn in_input(&self, pos: (u16, u16)) -> bool {
        let rect = self.input_rect;
        rect.width > 0
            && pos.1 >= rect.y
            && pos.1 < rect.y.saturating_add(rect.height)
            && pos.0 >= rect.x
            && pos.0 < rect.x.saturating_add(rect.width)
    }

    fn scroll_input_at(&mut self, pos: (u16, u16), direction: isize) -> bool {
        if !self.in_input(pos) {
            return false;
        }
        let visible = (self.input_rect.height as usize).max(1);
        let layout = crate::text::layout_input(&self.input, self.cursor, self.input_width.max(1));
        if layout.lines.len() <= visible {
            return false;
        }
        let max_scroll = layout.lines.len().saturating_sub(visible);
        if direction < 0 {
            if self.input_view_scroll == 0 {
                return true;
            }
            self.input_view_scroll -= 1;
        } else if self.input_view_scroll >= max_scroll {
            return true;
        } else {
            self.input_view_scroll += 1;
        }
        true
    }

    fn confirm_palette(&mut self) {
        let items = self.filtered_palette_items();
        if let Some(item) = items.get(self.palette_selected) {
            let action = item.action.clone();
            self.execute_palette_action(action);
        }
        self.palette_open = false;
        self.palette_input.clear();
    }

    fn confirm_session(&mut self) {
        self.session_rename = None;
        self.session_delete_confirm = None;
        if self.agent.mode.is_agent() {
            if self.session_picker_selected == 0 {
                self.new_agent_session();
            } else {
                let idx = self.session_picker_selected - 1;
                if let Some(session) = self.agent.sessions.get(idx) {
                    self.open_agent_session(session.id.clone());
                }
            }
            self.session_picker_open = false;
            self.session_picker_preview = None;
            return;
        }
        if self.session_picker_selected == 0 {
            self.execute_palette_action(PaletteAction::NewConversation);
        } else {
            let idx = self.session_picker_selected - 1;
            if idx < self.sessions().len() {
                self.execute_palette_action(PaletteAction::OpenConversation(idx));
            }
        }
        self.session_picker_open = false;
        self.session_picker_preview = None;
    }

    fn confirm_choice(&mut self) {
        let Some(menu) = self.choice_menu else {
            return;
        };
        let action = self
            .choice_options(menu)
            .get(self.choice_selected)
            .map(|(_, action)| action.clone());
        self.choice_menu = None;
        self.choice_filter.clear();
        if let Some(action) = action {
            self.execute_palette_action(action);
        }
    }

    pub(crate) fn input_selection_range(&self) -> Option<(usize, usize)> {
        let a = self.input_anchor?;
        let b = self.input_sel_end?;
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let n = self.input.chars().count();
        let a = a.min(n);
        let b = b.min(n);
        if a < b {
            Some((a, b))
        } else {
            None
        }
    }

    pub(super) fn clear_input_selection(&mut self) {
        self.input_anchor = None;
        self.input_sel_end = None;
        self.selecting_input = false;
    }

    fn extend_input_selection(&mut self, delta: isize) {
        if self.input_anchor.is_none() {
            self.input_anchor = Some(self.cursor);
        }
        self.move_by(delta);
        self.input_sel_end = Some(self.cursor);
        self.clear_selection();
    }

    fn extend_input_selection_vertical(&mut self, direction: isize) {
        if self.input_anchor.is_none() {
            self.input_anchor = Some(self.cursor);
        }
        self.move_input_vertical(direction, false);
        self.input_sel_end = Some(self.cursor);
        self.clear_selection();
    }

    fn try_scroll_bar(&mut self, pos: (u16, u16)) -> bool {
        if self.modal_open() {
            return false;
        }
        if !self.in_scroll_bar(pos) {
            return false;
        }
        self.dragging_scroll = true;
        self.jump_scroll_to(pos.1);
        self.clear_selection();
        self.clear_input_selection();
        true
    }

    fn in_scroll_bar(&self, pos: (u16, u16)) -> bool {
        let bar = self.scroll_bar;
        bar.width > 0
            && bar.height > 0
            && self.scroll_total > self.view_rows
            && pos.0 == bar.x
            && pos.1 >= bar.y
            && pos.1 < bar.y.saturating_add(bar.height)
    }

    fn jump_scroll_to(&mut self, row: u16) {
        let bar = self.scroll_bar;
        let view = self.view_rows.max(bar.height as usize);
        if bar.height <= 1 || self.scroll_total <= view {
            return;
        }
        let rel = (row.saturating_sub(bar.y) as usize).min(view.saturating_sub(1));
        let max_scroll = self.scroll_total.saturating_sub(view);
        self.scroll = crate::text::bar_scroll(rel, self.scroll_total, view);
        self.stick = self.scroll >= max_scroll;
    }

    fn try_input_scroll_bar(&mut self, pos: (u16, u16)) -> bool {
        if self.modal_open() {
            return false;
        }
        if !self.in_input_scroll_bar(pos) {
            return false;
        }
        self.dragging_input_scroll = true;
        self.jump_input_scroll_to(pos.1);
        self.clear_selection();
        true
    }

    fn in_input_scroll_bar(&self, pos: (u16, u16)) -> bool {
        let bar = self.input_scroll_bar;
        bar.width > 0
            && bar.height > 0
            && pos.0 + 1 == bar.x + bar.width
            && pos.1 >= bar.y
            && pos.1 < bar.y.saturating_add(bar.height)
    }

    fn jump_input_scroll_to(&mut self, row: u16) {
        let bar = self.input_scroll_bar;
        let layout = crate::text::layout_input(&self.input, self.cursor, self.input_width.max(1));
        let view = (bar.height as usize).max(1);
        if bar.height <= 1 || layout.lines.len() <= view {
            return;
        }
        let rel = (row.saturating_sub(bar.y) as usize).min(view.saturating_sub(1));
        self.input_view_scroll = crate::text::bar_scroll(rel, layout.lines.len(), view);
    }

    fn ensure_input_cursor_visible(&mut self) {
        let layout = crate::text::layout_input(&self.input, self.cursor, self.input_width.max(1));
        let visible = self.input_view_rows.max(1);
        if layout.lines.len() <= visible {
            self.input_view_scroll = 0;
            return;
        }
        if layout.cursor_line < self.input_view_scroll {
            self.input_view_scroll = layout.cursor_line;
        } else if layout.cursor_line >= self.input_view_scroll.saturating_add(visible) {
            self.input_view_scroll = layout.cursor_line + 1 - visible;
        }
    }

    fn select_all_input(&mut self) {
        let n = self.input.chars().count();
        self.input_anchor = Some(0);
        self.input_sel_end = Some(n);
        self.cursor = n;
        self.selecting_input = false;
        self.clear_selection();
        self.ensure_input_cursor_visible();
    }

    fn select_input_word_at(&mut self, pos: (u16, u16)) {
        self.place_cursor_at(pos);
        let chars: Vec<char> = self.input.chars().collect();
        if chars.is_empty() {
            return;
        }
        let at = self.cursor.min(chars.len().saturating_sub(1));
        let word = |ch: char| ch.is_alphanumeric() || ch == '_';
        if !word(chars[at]) {
            self.input_anchor = Some(at);
            self.input_sel_end = Some(at + 1);
            return;
        }
        let mut start = at;
        while start > 0 && word(chars[start - 1]) {
            start -= 1;
        }
        let mut end = at + 1;
        while end < chars.len() && word(chars[end]) {
            end += 1;
        }
        self.input_anchor = Some(start);
        self.input_sel_end = Some(end);
        self.cursor = end;
        self.selecting_input = false;
        self.clear_selection();
    }

    fn delete_input_selection(&mut self) -> bool {
        let Some((a, b)) = self.input_selection_range() else {
            return false;
        };
        self.push_input_undo();
        let mut chars: Vec<char> = self.input.chars().collect();
        chars.drain(a..b);
        self.input = chars.into_iter().collect();
        self.cursor = a;
        self.clear_input_selection();
        self.history_pos = None;
        self.ensure_input_cursor_visible();
        true
    }

    fn copy_input_selection(&mut self) -> bool {
        let Some((a, b)) = self.input_selection_range() else {
            return false;
        };
        let text: String = self.input.chars().skip(a).take(b - a).collect();
        if !copy_to_clipboard(&text) {
            self.toast("Could not copy to the clipboard.");
            return false;
        }
        true
    }

    fn register_click(&mut self, pos: (u16, u16)) -> u8 {
        let now = Instant::now();
        let near = self.last_click_pos.0.abs_diff(pos.0) <= 1
            && self.last_click_pos.1.abs_diff(pos.1) <= 1;
        let fast = self
            .last_click_at
            .is_some_and(|at| now.duration_since(at) <= DOUBLE_CLICK);
        self.click_count = if fast && near {
            self.click_count.saturating_add(1).min(3)
        } else {
            1
        };
        self.last_click_at = Some(now);
        self.last_click_pos = pos;
        self.click_count
    }

    fn select_word_at(&mut self, pos: (u16, u16)) {
        let Some(line) = self.screen_text.get(pos.1 as usize) else {
            return;
        };
        let Some((start, end)) = crate::text::word_columns(line, pos.0 as usize) else {
            return;
        };
        self.select_anchor = Some((start as u16, pos.1));
        self.select_end = Some((end as u16, pos.1));
        self.selecting = true;
        self.selection_dragged = true;
        self.selection_copy = false;
    }

    fn select_line_at(&mut self, row: u16) {
        let width = self
            .screen_text
            .get(row as usize)
            .map(|line| crate::text::display_width(line).saturating_sub(1))
            .unwrap_or(0) as u16;
        self.select_anchor = Some((0, row));
        self.select_end = Some((width, row));
        self.selecting = true;
        self.selection_dragged = true;
        self.selection_copy = false;
    }

    fn place_cursor_at(&mut self, pos: (u16, u16)) {
        if self.modal_open() {
            return;
        }
        let rect = self.input_rect;
        if rect.width == 0
            || pos.1 < rect.y
            || pos.1 >= rect.y.saturating_add(rect.height)
            || pos.0 < rect.x
            || pos.0 >= rect.x.saturating_add(rect.width)
        {
            return;
        }
        let line = (pos.1 - rect.y) as usize + self.input_view_scroll;
        let layout = crate::text::layout_input(&self.input, self.cursor, self.input_width.max(1));
        if line >= layout.lines.len() || line >= layout.starts.len() {
            self.cursor = self.input.chars().count();
            return;
        }
        let text_col = pos.0.saturating_sub(rect.x).saturating_sub(INPUT_GUTTER) as usize;
        let mut col = 0usize;
        let mut chars = 0usize;
        for ch in layout.lines[line].chars() {
            let width = crate::text::char_width(ch);
            if col + width.saturating_div(2) >= text_col {
                break;
            }
            col += width;
            chars += 1;
        }
        self.cursor = layout.starts[line] + chars;
        self.history_pos = None;
    }

    fn paste_clipboard(&mut self) {
        if let Some(text) = paste_from_clipboard() {
            self.paste_text(&text);
        }
    }

    /// Routes pasted text to whichever field has focus instead of always the chat input.
    fn paste_text(&mut self, text: &str) {
        let text = text.replace('\r', "");
        let line = text.replace('\n', " ");
        if !self.agent.pending_permissions.is_empty() {
            return;
        }
        if self.agent.active_question.is_some() {
            if self.agent.question_state.custom_mode {
                self.agent.question_state.custom_input.push_str(&line);
            }
            return;
        }
        if self.setup_open {
            self.setup_insert(&text.replace('\n', ""));
        } else if let Some(title) = self.session_rename.as_mut() {
            title.push_str(&line);
        } else if self.palette_open {
            self.palette_input.push_str(&line);
            self.palette_selected = 0;
        } else if self.choice_menu == Some(ChoiceMenu::Model) {
            self.choice_filter.push_str(&line);
            self.choice_selected = 0;
        } else if self.search_open {
            self.search_query.push_str(&line);
            self.search_hit = None;
            self.cache_width = 0;
            let query = self.search_query.clone();
            self.expand_matching_search_folds(&query);
        } else if !self.modal_open() {
            self.insert(&text);
        }
    }

    fn push_input_undo(&mut self) {
        let state = (self.input.clone(), self.cursor);
        if self.input_undo.last() == Some(&state) {
            return;
        }
        self.input_undo.push(state);
        if self.input_undo.len() > 100 {
            self.input_undo.remove(0);
        }
    }

    pub(super) fn undo_input(&mut self) {
        let Some((text, cursor)) = self.input_undo.pop() else {
            return;
        };
        self.input = text;
        self.cursor = cursor.min(self.input.chars().count());
        self.history_pos = None;
        self.clear_input_selection();
    }

    fn extend_selection(&mut self, pos: (u16, u16)) {
        if self.select_anchor.is_none() {
            self.select_anchor = Some(pos);
        }
        if self.select_anchor.is_some_and(|anchor| anchor != pos) {
            self.selection_dragged = true;
        }
        self.select_end = Some(pos);
    }

    fn request_selection_copy(&mut self) {
        if self.selection_dragged && self.select_anchor.is_some() && self.select_end.is_some() {
            self.selection_copy = true;
        }
    }

    pub(super) fn clear_selection(&mut self) {
        self.select_anchor = None;
        self.select_end = None;
        self.selecting = false;
        self.selection_dragged = false;
        self.selection_copy = false;
    }

    pub(super) fn on_key(&mut self, key: KeyEvent) {
        let (ctrl, alt, shift) = shortcut_mods(key);

        if ctrl && shift && matches!(key.code, KeyCode::Char('c' | 'C')) {
            if !self.copy_input_selection() {
                self.request_selection_copy();
            }
            return;
        }
        if ctrl && matches!(key.code, KeyCode::Char('v' | 'V')) {
            self.paste_clipboard();
            return;
        }
        if ctrl && !shift && matches!(key.code, KeyCode::Char('c' | 'C')) {
            if self.copy_input_selection() {
                return;
            }
            if self.selection_dragged {
                self.request_selection_copy();
                return;
            }
        }
        if matches!(key.code, KeyCode::Esc)
            && (self.selecting
                || self.selection_dragged
                || self.select_anchor.is_some()
                || self.input_selection_range().is_some())
        {
            self.clear_selection();
            self.clear_input_selection();
            return;
        }
        if !self.agent.pending_permissions.is_empty() {
            self.handle_permission_key(key, ctrl, alt);
            return;
        }
        if self.agent.active_question.is_some() {
            self.handle_question_key(key, ctrl);
            return;
        }

        if self.setup_open {
            self.on_setup_key(key);
            return;
        }

        if let Some(menu) = self.choice_menu {
            let count = self.choice_options(menu).len();
            match key.code {
                KeyCode::Esc => {
                    self.choice_menu = None;
                    self.choice_filter.clear();
                }
                KeyCode::Char('c') if ctrl => {
                    self.choice_menu = None;
                    self.choice_filter.clear();
                }
                KeyCode::Up => {
                    if count > 0 {
                        self.choice_selected = if self.choice_selected == 0 {
                            count - 1
                        } else {
                            self.choice_selected - 1
                        };
                    }
                }
                KeyCode::Down => {
                    if count > 0 {
                        self.choice_selected = (self.choice_selected + 1) % count;
                    }
                }
                KeyCode::Enter => self.confirm_choice(),
                KeyCode::Backspace if menu == ChoiceMenu::Model => {
                    self.choice_filter.pop();
                    self.choice_selected = 0;
                }
                KeyCode::Char(ch) if menu == ChoiceMenu::Model && !ctrl => {
                    self.choice_filter.push(ch);
                    self.choice_selected = 0;
                }
                _ => {}
            }
            return;
        }

        if self.session_picker_open {
            if !self.agent.mode.is_agent() {
                if let Some(title) = self.session_rename.as_mut() {
                    match key.code {
                        KeyCode::Esc => self.session_rename = None,
                        KeyCode::Enter => self.apply_session_rename(),
                        KeyCode::Backspace => {
                            title.pop();
                        }
                        KeyCode::Char(ch) if !ctrl => title.push(ch),
                        _ => {}
                    }
                    return;
                }
            }
            let agent_mode = self.agent.mode.is_agent();
            let items = if agent_mode {
                Vec::new()
            } else {
                self.sessions()
            };
            if let Some(ref confirm_id) = self.session_delete_confirm.clone() {
                match key.code {
                    KeyCode::Enter
                    | KeyCode::Char('y')
                    | KeyCode::Char('Y')
                    | KeyCode::Char('d')
                    | KeyCode::Char('D')
                    | KeyCode::Delete => {
                        self.session_delete_confirm = None;
                        if agent_mode {
                            self.delete_agent_session(confirm_id.clone());
                            let new_count = self.agent.sessions.len() + 1;
                            if self.session_picker_selected >= new_count {
                                self.session_picker_selected = new_count.saturating_sub(1);
                            }
                        } else if let Some(item) = items.iter().find(|item| &item.id == confirm_id)
                        {
                            if self.delete_session(item) {
                                self.push(Message::note(format!(
                                    "Session deleted: {}.",
                                    item.title
                                )));
                            } else {
                                self.push(Message::error("Could not delete the conversation."));
                            }
                            let new_count = self.sessions().len() + 1;
                            if self.session_picker_selected >= new_count {
                                self.session_picker_selected = new_count.saturating_sub(1);
                            }
                            self.update_session_preview();
                        }
                    }
                    _ => self.session_delete_confirm = None,
                }
                return;
            }
            let count = if agent_mode {
                self.agent.sessions.len() + 1
            } else {
                items.len() + 1
            };
            match key.code {
                KeyCode::Esc | KeyCode::Right => {
                    self.session_picker_open = false;
                    self.session_picker_preview = None;
                    self.session_rename = None;
                    self.session_delete_confirm = None;
                }
                KeyCode::Up => {
                    if self.session_picker_selected > 0 {
                        self.session_picker_selected -= 1;
                        if !agent_mode {
                            self.update_session_preview();
                        }
                    }
                }
                KeyCode::Down => {
                    if self.session_picker_selected + 1 < count {
                        self.session_picker_selected += 1;
                        if !agent_mode {
                            self.update_session_preview();
                        }
                    }
                }
                KeyCode::Enter => self.confirm_session(),
                KeyCode::Char('n') | KeyCode::Char('N') => {
                    self.session_picker_selected = 0;
                    self.confirm_session();
                }
                KeyCode::Char('r') | KeyCode::Char('R') if !agent_mode => {
                    if self.session_picker_selected == 0 {
                        return;
                    }
                    if let Some(item) = items.get(self.session_picker_selected - 1) {
                        self.session_rename = Some(item.title.clone());
                    }
                }
                KeyCode::Char('e') | KeyCode::Char('E') if !agent_mode => {
                    self.export_selected_session();
                }
                KeyCode::Char('d') | KeyCode::Delete => {
                    if self.session_picker_selected == 0 {
                        return;
                    }
                    if agent_mode {
                        if let Some(s) = self.agent.sessions.get(self.session_picker_selected - 1) {
                            self.session_delete_confirm = Some(s.id.clone());
                        }
                    } else if let Some(item) = items.get(self.session_picker_selected - 1) {
                        self.session_delete_confirm = Some(item.id.clone());
                    }
                }
                _ => {}
            }
            return;
        }

        if self.stats_open {
            if matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q')) {
                self.stats_open = false;
            }
            return;
        }

        if self.palette_open {
            match key.code {
                KeyCode::Esc => {
                    self.palette_open = false;
                    self.palette_input.clear();
                }
                KeyCode::Up => {
                    let items = self.filtered_palette_items();
                    if !items.is_empty() {
                        self.palette_selected = if self.palette_selected == 0 {
                            items.len().saturating_sub(1)
                        } else {
                            self.palette_selected - 1
                        };
                    }
                }
                KeyCode::Down => {
                    let items = self.filtered_palette_items();
                    if !items.is_empty() {
                        self.palette_selected = (self.palette_selected + 1) % items.len();
                    }
                }
                KeyCode::Enter => self.confirm_palette(),
                KeyCode::Backspace => {
                    self.palette_input.pop();
                    self.palette_selected = 0;
                }
                KeyCode::Char('c') if ctrl => {
                    self.palette_open = false;
                    self.palette_input.clear();
                }
                KeyCode::Char(ch) if !ctrl => {
                    self.palette_input.push(ch);
                    self.palette_selected = 0;
                }
                _ => {}
            }
            return;
        }

        if self.search_open {
            match key.code {
                KeyCode::Esc => self.close_search(),
                KeyCode::Enter if shift => self.scroll_to_search_match(-1),
                KeyCode::Enter => self.scroll_to_search_match(1),
                KeyCode::F(3) if shift => self.scroll_to_search_match(-1),
                KeyCode::F(3) => self.scroll_to_search_match(1),
                KeyCode::Backspace => {
                    self.search_query.pop();
                    self.search_hit = None;
                    let query = self.search_query.clone();
                    self.expand_matching_search_folds(&query);
                }
                KeyCode::Char('c') if ctrl => self.close_search(),
                KeyCode::Char(ch) if !ctrl => {
                    self.search_query.push(ch);
                    self.search_hit = None;
                    let query = self.search_query.clone();
                    self.expand_matching_search_folds(&query);
                }
                _ => {}
            }
            return;
        }

        if self.help {
            let page = 6;
            match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?') | KeyCode::F(1) => {
                    self.help = false;
                    self.help_scroll = 0;
                }
                KeyCode::Up => self.help_scroll = self.help_scroll.saturating_sub(1),
                KeyCode::Down => self.help_scroll = self.help_scroll.saturating_add(1),
                KeyCode::PageUp => self.help_scroll = self.help_scroll.saturating_sub(page),
                KeyCode::PageDown => self.help_scroll = self.help_scroll.saturating_add(page),
                KeyCode::Char('c') if ctrl && !shift => self.request_quit(),
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Char('c') if ctrl && !shift => self.request_quit(),
            KeyCode::Char('z' | 'Z') if ctrl && !shift => self.undo_input(),
            KeyCode::Char('r') if ctrl && !shift => self.regenerate(),
            KeyCode::Char('o') if ctrl => self.open_session_picker(),
            KeyCode::F(3) if shift => self.scroll_to_search_match(-1),
            KeyCode::F(3) => self.scroll_to_search_match(1),
            KeyCode::F(2) => self.open_stats(),
            KeyCode::Char('g') if ctrl => self.open_stats(),
            KeyCode::Char('p') if ctrl => self.open_palette(),
            KeyCode::Char('f') if ctrl => self.open_search(""),
            KeyCode::Char('y') if ctrl => self.copy_last_response(false),
            KeyCode::Char('t') if ctrl => self.toggle_reasoning(),
            KeyCode::Esc => {
                if self.streaming {
                    self.stop();
                } else if !self.input.is_empty() {
                    self.push_input_undo();
                    self.clear_input();
                } else if !self.stick {
                    self.stick = true;
                    self.notify_ready = false;
                }
            }
            KeyCode::Enter if shift || alt || ctrl => self.insert("\n"),
            KeyCode::Enter => self.submit(),
            KeyCode::Backspace if ctrl || alt => self.delete_word(),
            KeyCode::Char('h') if ctrl => self.backspace(),
            KeyCode::Char('\u{7f}') | KeyCode::Char('\u{8}') => self.backspace(),
            KeyCode::Backspace => self.backspace(),
            KeyCode::Delete => self.delete_forward(),
            KeyCode::Left if shift => self.extend_input_selection(-1),
            KeyCode::Right if shift => self.extend_input_selection(1),
            KeyCode::Up if shift => self.extend_input_selection_vertical(-1),
            KeyCode::Down if shift => self.extend_input_selection_vertical(1),
            KeyCode::Left => {
                self.clear_input_selection();
                if self.input.is_empty() || self.cursor == 0 {
                    self.open_session_picker();
                } else {
                    self.move_by(-1);
                }
            }
            KeyCode::Right => {
                self.clear_input_selection();
                self.move_by(1);
            }
            KeyCode::Home if ctrl => {
                self.stick = false;
                self.scroll = 0;
            }
            KeyCode::End if ctrl => {
                self.stick = true;
                self.notify_ready = false;
            }
            KeyCode::Home => {
                self.clear_input_selection();
                self.cursor = 0;
                self.ensure_input_cursor_visible();
            }
            KeyCode::End => {
                self.clear_input_selection();
                self.cursor = self.input.chars().count();
                self.ensure_input_cursor_visible();
            }
            KeyCode::PageUp => self.page(-1),
            KeyCode::PageDown => self.page(1),
            KeyCode::Up => {
                self.clear_input_selection();
                self.vertical(-1);
            }
            KeyCode::Down => {
                self.clear_input_selection();
                self.vertical(1);
            }
            KeyCode::Tab => self.complete(),
            KeyCode::Char('u') if ctrl => {
                if !self.input.is_empty() {
                    self.push_input_undo();
                    self.clear_input();
                }
            }
            KeyCode::Char('w') if ctrl => self.delete_word(),
            KeyCode::Char('k') if ctrl => self.kill_to_end(),
            KeyCode::Char('a') if ctrl => self.select_all_input(),
            KeyCode::Char('x') if ctrl && !shift => {
                if self.copy_input_selection() {
                    let _ = self.delete_input_selection();
                }
            }
            KeyCode::Char('e') if ctrl => {
                self.clear_input_selection();
                self.cursor = self.input.chars().count();
                self.ensure_input_cursor_visible();
            }
            KeyCode::F(1) => self.open_help(),
            KeyCode::Char('?') if self.input.is_empty() => self.open_help(),
            KeyCode::Char(ch) if !ctrl => {
                self.interrupt_pending = false;
                self.insert(&ch.to_string());
            }
            _ => {}
        }
    }

    pub(super) fn submit(&mut self) {
        let text = self.input.trim().to_string();
        if text.is_empty() {
            if self.streaming {
                if self.interrupt_pending {
                    self.stop();
                    self.interrupt_pending = false;
                    self.push(Message::note("Generation stopped."));
                } else {
                    self.interrupt_pending = true;
                }
            }
            return;
        }

        let multiline = self.input.contains('\n');
        let raw = if multiline {
            self.input.trim().to_string()
        } else {
            text.clone()
        };
        self.clear_input();
        self.interrupt_pending = false;

        if !multiline && raw.starts_with('/') {
            self.command(&raw);
            return;
        }

        if self.streaming {
            self.queue_outgoing(raw);
            return;
        }

        self.send(raw);
    }

    pub(super) fn clear_input(&mut self) {
        self.input.clear();
        self.cursor = 0;
        self.history_pos = None;
        self.stash.clear();
        self.sug_i = 0;
        self.clear_input_selection();
        self.input_view_scroll = 0;
    }

    pub(super) fn insert(&mut self, text: &str) {
        let extra: Vec<char> = text
            .chars()
            .filter(|ch| *ch == '\n' || !ch.is_control())
            .collect();
        if extra.is_empty() {
            return;
        }
        if !self.delete_input_selection() {
            self.push_input_undo();
        }
        let mut chars: Vec<char> = self.input.chars().collect();
        let at = self.cursor.min(chars.len());
        chars.splice(at..at, extra.iter().copied());
        self.cursor = at + extra.len();
        self.input = chars.into_iter().collect();
        self.history_pos = None;
        self.ensure_input_cursor_visible();
    }

    pub(super) fn backspace(&mut self) {
        if self.delete_input_selection() {
            return;
        }
        if self.cursor == 0 {
            return;
        }
        self.push_input_undo();
        let mut chars: Vec<char> = self.input.chars().collect();
        let at = self.cursor.min(chars.len());
        if at == 0 {
            return;
        }
        chars.remove(at - 1);
        self.cursor = at - 1;
        self.input = chars.into_iter().collect();
        self.history_pos = None;
        self.ensure_input_cursor_visible();
    }

    pub(super) fn delete_forward(&mut self) {
        if self.delete_input_selection() {
            return;
        }
        let mut chars: Vec<char> = self.input.chars().collect();
        if self.cursor >= chars.len() {
            return;
        }
        self.push_input_undo();
        chars.remove(self.cursor);
        self.input = chars.into_iter().collect();
        self.history_pos = None;
        self.ensure_input_cursor_visible();
    }

    pub(super) fn delete_word(&mut self) {
        if self.delete_input_selection() {
            return;
        }
        let chars: Vec<char> = self.input.chars().collect();
        if self.cursor == 0 || chars.is_empty() {
            return;
        }
        self.push_input_undo();
        let mut chars = chars;
        let end = self.cursor.min(chars.len());
        let mut start = end;
        while start > 0 && chars[start - 1].is_whitespace() {
            start -= 1;
        }
        while start > 0 && !chars[start - 1].is_whitespace() {
            start -= 1;
        }
        chars.drain(start..end);
        self.input = chars.into_iter().collect();
        self.cursor = start;
        self.history_pos = None;
        self.ensure_input_cursor_visible();
    }

    pub(super) fn kill_to_end(&mut self) {
        if self.delete_input_selection() {
            return;
        }
        if self.cursor >= self.input.chars().count() {
            return;
        }
        self.push_input_undo();
        let chars: Vec<char> = self.input.chars().take(self.cursor).collect();
        self.cursor = chars.len();
        self.input = chars.into_iter().collect();
        self.ensure_input_cursor_visible();
    }

    pub(super) fn move_by(&mut self, delta: isize) {
        let len = self.input.chars().count() as isize;
        self.cursor = (self.cursor as isize + delta).clamp(0, len) as usize;
        self.ensure_input_cursor_visible();
    }

    pub(super) fn page(&mut self, direction: isize) {
        let step = self.view_rows.saturating_sub(1).max(1) as isize;
        self.scroll_lines(direction.signum() * step);
    }

    pub(super) fn scroll_lines(&mut self, delta: isize) {
        if delta == 0 {
            return;
        }
        if delta < 0 {
            self.stick = false;
            self.scroll = self.scroll.saturating_sub(delta.unsigned_abs());
        } else {
            self.scroll = self.scroll.saturating_add(delta as usize);
        }
    }

    pub(super) fn vertical(&mut self, direction: isize) {
        let suggestions = self.suggestions();
        if !suggestions.is_empty() {
            let len = suggestions.len();
            if direction < 0 {
                self.sug_i = if self.sug_i == 0 {
                    len - 1
                } else {
                    self.sug_i - 1
                };
            } else {
                self.sug_i = (self.sug_i + 1) % len;
            }
            return;
        }
        self.move_input_vertical(direction, true);
    }

    fn move_input_vertical(&mut self, direction: isize, recall: bool) {
        let width = self.input_width.max(1);
        let layout = crate::text::layout_input(&self.input, self.cursor, width);
        if direction < 0 && layout.cursor_line == 0 {
            if recall {
                self.history_older();
            }
            return;
        }
        if direction > 0 && layout.cursor_line + 1 >= layout.lines.len() {
            if recall {
                self.history_newer();
            }
            return;
        }
        let line = (layout.cursor_line as isize + direction) as usize;
        if line >= layout.lines.len() || line >= layout.starts.len() {
            return;
        }
        let mut display_col = 0usize;
        let mut char_col = 0usize;
        for ch in layout.lines[line].chars() {
            let next_col = display_col + crate::text::char_width(ch);
            if next_col > layout.cursor_col {
                break;
            }
            display_col = next_col;
            char_col += 1;
        }
        self.cursor = layout.starts[line] + char_col;
        self.ensure_input_cursor_visible();
    }

    fn recall_prompts(&self) -> Vec<String> {
        let from_conv: Vec<String> = self
            .messages
            .iter()
            .filter(|message| message.kind == Kind::User)
            .map(|message| message.body.clone())
            .collect();
        if from_conv.is_empty() {
            self.history.clone()
        } else {
            from_conv
        }
    }

    pub(super) fn history_older(&mut self) {
        let prompts = self.recall_prompts();
        if prompts.is_empty() {
            return;
        }
        self.push_input_undo();
        if self.history_pos.is_none() {
            self.stash = self.input.clone();
            self.history_pos = Some(prompts.len() - 1);
        } else if let Some(mut pos) = self.history_pos {
            if pos >= prompts.len() {
                pos = prompts.len() - 1;
            }
            if pos > 0 {
                self.history_pos = Some(pos - 1);
            } else {
                self.history_pos = Some(0);
            }
        }
        if let Some(pos) = self.history_pos {
            let pos = pos.min(prompts.len() - 1);
            self.history_pos = Some(pos);
            self.input = prompts[pos].clone();
            self.cursor = self.input.chars().count();
            self.ensure_input_cursor_visible();
        }
    }

    pub(super) fn history_newer(&mut self) {
        let Some(pos) = self.history_pos else {
            return;
        };
        let prompts = self.recall_prompts();
        self.push_input_undo();
        if pos + 1 >= prompts.len() {
            self.history_pos = None;
            self.input = self.stash.clone();
        } else {
            self.history_pos = Some(pos + 1);
            self.input = prompts[pos + 1].clone();
        }
        self.cursor = self.input.chars().count();
        self.ensure_input_cursor_visible();
    }

    pub(super) fn complete(&mut self) {
        let suggestions = self.suggestions();
        if suggestions.is_empty() {
            return;
        }
        self.push_input_undo();
        let index = self.sug_i.min(suggestions.len() - 1);
        let selected = suggestions[index].0.clone();
        if let Some((start, end)) = crate::files::mention_replace_range(&self.input, self.cursor) {
            let chars: Vec<char> = self.input.chars().collect();
            let mut next: String = chars[..start].iter().collect();
            next.push_str(&selected);
            next.push(' ');
            next.extend(chars[end.min(chars.len())..].iter());
            self.cursor = start + selected.chars().count() + 1;
            self.input = next;
        } else {
            self.input = format!("{selected} ");
            self.cursor = self.input.chars().count();
        }
        self.sug_i = 0;
        self.ensure_input_cursor_visible();
    }

    fn apply_session_rename(&mut self) {
        let Some(title) = self.session_rename.take() else {
            return;
        };
        let title = title.trim().to_string();
        if title.is_empty() || self.session_picker_selected == 0 {
            return;
        }
        let items = self.sessions();
        let Some(item) = items.get(self.session_picker_selected - 1) else {
            return;
        };
        if item.id == self.conv.id {
            self.conv.title = title.clone();
            self.conv.title_custom = true;
            let _ = self.save_conv();
        } else if let Some(mut conv) = history::load(&item.path) {
            conv.title = title.clone();
            conv.title_custom = true;
            self.invalidate_sessions();
            let _ = history::save(&mut conv);
        }
        self.update_session_preview();
        self.push(Message::note(format!("Title updated: {title}.")));
    }

    fn export_selected_session(&mut self) {
        if self.session_picker_selected == 0 {
            match history::export(&self.conv) {
                Ok(path) => self.push(Message::note(format!("Exported: {}.", path.display()))),
                Err(err) => self.push(Message::error(err)),
            }
            return;
        }
        let items = self.sessions();
        let Some(item) = items.get(self.session_picker_selected - 1) else {
            return;
        };
        let conv = if item.id == self.conv.id {
            self.conv.clone()
        } else {
            let Some(conv) = history::load(&item.path) else {
                self.push(Message::error("Could not read the conversation."));
                return;
            };
            conv
        };
        match history::export(&conv) {
            Ok(path) => self.push(Message::note(format!("Exported: {}.", path.display()))),
            Err(err) => self.push(Message::error(err)),
        }
    }

    fn on_setup_key(&mut self, key: KeyEvent) {
        let (ctrl, _, _) = shortcut_mods(key);
        match key.code {
            KeyCode::Char('c') if ctrl && !key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.request_quit();
            }
            KeyCode::Esc if self.setup_can_cancel => {
                self.setup_open = false;
                self.setup_error.clear();
            }
            KeyCode::Tab | KeyCode::Down => {
                self.setup_field = (self.setup_field + 1) % 2;
            }
            KeyCode::BackTab | KeyCode::Up => {
                self.setup_field = if self.setup_field == 0 { 1 } else { 0 };
            }
            KeyCode::Enter => self.submit_setup(),
            KeyCode::Backspace => self.setup_backspace(),
            KeyCode::Delete => self.setup_delete(),
            KeyCode::Left => self.setup_move(-1),
            KeyCode::Right => self.setup_move(1),
            KeyCode::Home => self.setup_set_cursor(0),
            KeyCode::End => self.setup_set_cursor(usize::MAX),
            KeyCode::Char('u') if ctrl => {
                self.setup_replace(String::new());
            }
            KeyCode::Char(ch) if !ctrl && !ch.is_control() => self.setup_insert(&ch.to_string()),
            _ => {}
        }
    }

    fn setup_parts(&mut self) -> (&mut String, &mut usize) {
        if self.setup_field == 0 {
            (&mut self.setup_key, &mut self.setup_key_cursor)
        } else {
            (&mut self.setup_endpoint, &mut self.setup_endpoint_cursor)
        }
    }

    fn setup_insert(&mut self, text: &str) {
        let extra: String = text.chars().filter(|ch| !ch.is_control()).collect();
        if extra.is_empty() {
            return;
        }
        let (value, cursor) = self.setup_parts();
        let at: usize = value.chars().take(*cursor).map(|ch| ch.len_utf8()).sum();
        value.insert_str(at, &extra);
        *cursor += extra.chars().count();
        self.setup_error.clear();
    }

    fn setup_backspace(&mut self) {
        let (value, cursor) = self.setup_parts();
        if *cursor == 0 {
            return;
        }
        let end: usize = value.chars().take(*cursor).map(|ch| ch.len_utf8()).sum();
        let start: usize = value
            .chars()
            .take(*cursor - 1)
            .map(|ch| ch.len_utf8())
            .sum();
        value.replace_range(start..end, "");
        *cursor -= 1;
        self.setup_error.clear();
    }

    fn setup_delete(&mut self) {
        let (value, cursor) = self.setup_parts();
        let count = value.chars().count();
        if *cursor >= count {
            return;
        }
        let start: usize = value.chars().take(*cursor).map(|ch| ch.len_utf8()).sum();
        let end: usize = value
            .chars()
            .take(*cursor + 1)
            .map(|ch| ch.len_utf8())
            .sum();
        value.replace_range(start..end, "");
        self.setup_error.clear();
    }

    fn setup_move(&mut self, delta: isize) {
        let (value, cursor) = self.setup_parts();
        let count = value.chars().count() as isize;
        *cursor = (*cursor as isize + delta).clamp(0, count) as usize;
    }

    fn setup_set_cursor(&mut self, at: usize) {
        let (value, cursor) = self.setup_parts();
        *cursor = at.min(value.chars().count());
    }

    fn setup_replace(&mut self, text: String) {
        let (value, cursor) = self.setup_parts();
        *cursor = text.chars().count();
        *value = text;
        self.setup_error.clear();
    }

    fn handle_permission_key(&mut self, key: KeyEvent, ctrl: bool, alt: bool) {
        use crate::harness::types::PermissionDecision;
        if ctrl || alt {
            return;
        }
        match key.code {
            KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                self.reply_agent_permission(PermissionDecision::Once);
            }
            KeyCode::Char('a' | 'A') => {
                self.reply_agent_permission(PermissionDecision::Always);
            }
            KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                self.reply_agent_permission(PermissionDecision::Reject);
            }
            _ => {}
        }
    }

    fn handle_question_key(&mut self, key: KeyEvent, ctrl: bool) {
        let (opt_count, allow_custom) = {
            let Some(ref req) = self.agent.active_question else {
                return;
            };
            let q = req.questions.get(self.agent.question_state.question_index);
            (
                q.map(|q| q.options.len()).unwrap_or(0),
                q.is_some_and(|q| q.custom),
            )
        };
        match key.code {
            KeyCode::Esc => self.reject_agent_question(),
            KeyCode::Tab if allow_custom && opt_count > 0 => {
                self.agent.question_state.custom_mode = !self.agent.question_state.custom_mode;
            }
            KeyCode::Up if !self.agent.question_state.custom_mode && opt_count > 0 => {
                let sel = self.agent.question_state.selected_option;
                self.agent.question_state.selected_option =
                    if sel == 0 { opt_count - 1 } else { sel - 1 };
            }
            KeyCode::Down if !self.agent.question_state.custom_mode && opt_count > 0 => {
                self.agent.question_state.selected_option =
                    (self.agent.question_state.selected_option + 1) % opt_count;
            }
            KeyCode::Backspace
                if (self.agent.question_state.custom_mode || opt_count == 0) && allow_custom =>
            {
                self.agent.question_state.custom_input.pop();
            }
            KeyCode::Char(ch)
                if !ctrl
                    && !ch.is_control()
                    && (self.agent.question_state.custom_mode || opt_count == 0)
                    && allow_custom =>
            {
                self.agent.question_state.custom_input.push(ch);
            }
            KeyCode::Enter => self.submit_agent_question_answer(),
            _ => {}
        }
    }
}
