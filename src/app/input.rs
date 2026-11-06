use super::*;

impl App {
    pub fn handle(&mut self, event: Event) {
        let previous_input = self.input.clone();
        match event {
            Event::Paste(text) => {
                let text = text.replace('\r', "");
                if self.setup_open {
                    self.setup_insert(&text.replace('\n', ""));
                } else {
                    self.insert(&text);
                }
            }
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
        match mouse.kind {
            MouseEventKind::ScrollUp => {
                self.scroll_lines(-1);
            }
            MouseEventKind::ScrollDown => {
                self.scroll_lines(1);
            }
            _ => {}
        }
    }

    pub(super) fn on_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);

        if self.setup_open {
            self.on_setup_key(key);
            return;
        }

        if let Some(menu) = self.choice_menu {
            let count = self.choice_options(menu).len();
            match key.code {
                KeyCode::Esc => self.choice_menu = None,
                KeyCode::Char('c') if ctrl => self.choice_menu = None,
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
                KeyCode::Enter => {
                    let action = self
                        .choice_options(menu)
                        .get(self.choice_selected)
                        .map(|(_, action)| action.clone());
                    self.choice_menu = None;
                    if let Some(action) = action {
                        self.execute_palette_action(action);
                    }
                }
                _ => {}
            }
            return;
        }

        if self.session_picker_open {
            let items = history::list();
            let count = items.len();
            match key.code {
                KeyCode::Esc | KeyCode::Right => {
                    self.session_picker_open = false;
                    self.session_picker_preview = None;
                }
                KeyCode::Up => {
                    if self.session_picker_selected > 0 {
                        self.session_picker_selected -= 1;
                        self.update_session_preview();
                    }
                }
                KeyCode::Down => {
                    if count > 0 && self.session_picker_selected + 1 < count {
                        self.session_picker_selected += 1;
                        self.update_session_preview();
                    }
                }
                KeyCode::Enter => {
                    if self.session_picker_selected < count {
                        let idx = self.session_picker_selected;
                        self.execute_palette_action(PaletteAction::OpenConversation(idx));
                    }
                    self.session_picker_open = false;
                    self.session_picker_preview = None;
                }
                KeyCode::Char('d') | KeyCode::Delete => {
                    if let Some(item) = items.get(self.session_picker_selected) {
                        let is_current = item.id == self.conv.id;
                        let title = item.title.clone();
                        let _ = history::remove(&item.path);
                        if is_current {
                            self.conv = self.new_conversation();
                            self.messages.clear();
                        }
                        self.push(Message::note(format!("Session deleted: {title}.")));
                        let new_items = history::list();
                        if self.session_picker_selected >= new_items.len() && !new_items.is_empty()
                        {
                            self.session_picker_selected = new_items.len() - 1;
                        }
                        self.update_session_preview();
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
                KeyCode::Enter => {
                    let items = self.filtered_palette_items();
                    if let Some(item) = items.get(self.palette_selected) {
                        let action = item.action.clone();
                        self.execute_palette_action(action);
                    }
                    self.palette_open = false;
                    self.palette_input.clear();
                }
                KeyCode::Backspace => {
                    self.palette_input.pop();
                    self.palette_selected = 0;
                }
                KeyCode::Char('c') if ctrl => {
                    self.palette_open = false;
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
                KeyCode::Esc => {
                    self.search_open = false;
                    self.search_query.clear();
                    self.cache_width = 0;
                }
                KeyCode::Enter => {
                    self.scroll_to_next_search_match();
                }
                KeyCode::Backspace => {
                    self.search_query.pop();
                    self.cache_width = 0;
                }
                KeyCode::Char('c') if ctrl => {
                    self.search_open = false;
                    self.search_query.clear();
                    self.cache_width = 0;
                }
                KeyCode::Char(ch) if !ctrl => {
                    self.search_query.push(ch);
                    self.cache_width = 0;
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
                KeyCode::Char('c') if ctrl => self.quit(),
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Char('c') if ctrl => self.quit(),
            KeyCode::Char('o') if ctrl => {
                self.session_picker_open = true;
                self.session_picker_selected = 0;
                self.update_session_preview();
            }
            KeyCode::F(2) => {
                self.stats_open = true;
            }
            KeyCode::Char('g') if ctrl => {
                self.stats_open = true;
            }
            KeyCode::Char('p') if ctrl => {
                self.palette_open = true;
                self.palette_input.clear();
                self.palette_selected = 0;
            }
            KeyCode::Char('f') if ctrl => {
                self.search_open = true;
                self.search_query.clear();
                self.cache_width = 0;
            }
            KeyCode::Char('y') if ctrl => {
                let last_assistant = self
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m.kind == Kind::Assistant && !m.pending);
                if let Some(msg) = last_assistant {
                    copy_to_clipboard(&msg.body);
                    let len = msg.body.chars().count();
                    self.push(Message::note(format!(
                        "Copied the last response to the clipboard ({len} characters)."
                    )));
                } else {
                    self.push(Message::error("No response to copy."));
                }
            }
            KeyCode::Char('t') if ctrl => {
                self.show_reasoning = !self.show_reasoning;
                self.cache_width = 0;
                self.save_config();
                let state = if self.show_reasoning {
                    "visible"
                } else {
                    "hidden"
                };
                self.push(Message::note(format!("Reasoning is {state}.")));
            }
            KeyCode::Esc => {
                if self.streaming {
                    self.stop();
                } else if !self.input.is_empty() {
                    self.clear_input();
                }
            }
            KeyCode::Enter if alt || ctrl => self.insert("\n"),
            KeyCode::Char('j') if ctrl => self.insert("\n"),
            KeyCode::Enter => self.submit(),
            KeyCode::Backspace if ctrl || alt => self.delete_word(),
            KeyCode::Char('h') if ctrl => self.backspace(),
            KeyCode::Char('\u{7f}') | KeyCode::Char('\u{8}') => self.backspace(),
            KeyCode::Backspace => self.backspace(),
            KeyCode::Delete => self.delete_forward(),
            KeyCode::Left => {
                if self.input.is_empty() || self.cursor == 0 {
                    self.session_picker_open = true;
                    self.session_picker_selected = 0;
                    self.update_session_preview();
                } else {
                    self.move_by(-1);
                }
            }
            KeyCode::Right => self.move_by(1),
            KeyCode::Home if ctrl => {
                self.stick = false;
                self.scroll = 0;
            }
            KeyCode::End if ctrl => self.stick = true,
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.input.chars().count(),
            KeyCode::PageUp => self.page(-1),
            KeyCode::PageDown => self.page(1),
            KeyCode::Up => self.vertical(-1),
            KeyCode::Down => self.vertical(1),
            KeyCode::Tab => self.complete(),
            KeyCode::Char('u') if ctrl => self.clear_input(),
            KeyCode::Char('w') if ctrl => self.delete_word(),
            KeyCode::Char('k') if ctrl => self.kill_to_end(),
            KeyCode::Char('a') if ctrl => self.cursor = 0,
            KeyCode::Char('e') if ctrl => self.cursor = self.input.chars().count(),
            KeyCode::F(1) => {
                self.help = true;
                self.help_scroll = 0;
            }
            KeyCode::Char('?') if self.input.is_empty() => {
                self.help = true;
                self.help_scroll = 0;
            }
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
            self.message_queue.push_back(raw.clone());
            self.messages.push(Message::queued(raw));
            self.cache_width = 0;
            self.stick = true;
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
    }

    pub(super) fn insert(&mut self, text: &str) {
        let mut chars: Vec<char> = self.input.chars().collect();
        let extra: Vec<char> = text
            .chars()
            .filter(|ch| *ch == '\n' || !ch.is_control())
            .collect();
        if extra.is_empty() {
            return;
        }
        let at = self.cursor.min(chars.len());
        chars.splice(at..at, extra.iter().copied());
        self.cursor = at + extra.len();
        self.input = chars.into_iter().collect();
        self.history_pos = None;
    }

    pub(super) fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let mut chars: Vec<char> = self.input.chars().collect();
        let at = self.cursor.min(chars.len());
        if at == 0 {
            return;
        }
        chars.remove(at - 1);
        self.cursor = at - 1;
        self.input = chars.into_iter().collect();
        self.history_pos = None;
    }

    pub(super) fn delete_forward(&mut self) {
        let mut chars: Vec<char> = self.input.chars().collect();
        if self.cursor >= chars.len() {
            return;
        }
        chars.remove(self.cursor);
        self.input = chars.into_iter().collect();
        self.history_pos = None;
    }

    pub(super) fn delete_word(&mut self) {
        let mut chars: Vec<char> = self.input.chars().collect();
        if self.cursor == 0 || chars.is_empty() {
            return;
        }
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
    }

    pub(super) fn kill_to_end(&mut self) {
        let chars: Vec<char> = self.input.chars().take(self.cursor).collect();
        self.cursor = chars.len();
        self.input = chars.into_iter().collect();
    }

    pub(super) fn move_by(&mut self, delta: isize) {
        let len = self.input.chars().count() as isize;
        self.cursor = (self.cursor as isize + delta).clamp(0, len) as usize;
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
        let width = self.input_width.max(1);
        let layout = crate::text::layout_input(&self.input, self.cursor, width);
        if direction < 0 && layout.cursor_line == 0 {
            if !self.input.contains('\n') {
                self.history_older();
            }
            return;
        }
        if direction > 0 && layout.cursor_line + 1 >= layout.lines.len() {
            if !self.input.contains('\n') {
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
    }

    pub(super) fn history_older(&mut self) {
        if self.history.is_empty() {
            return;
        }
        if self.history_pos.is_none() {
            self.stash = self.input.clone();
            self.history_pos = Some(self.history.len() - 1);
        } else if let Some(pos) = self.history_pos {
            if pos > 0 {
                self.history_pos = Some(pos - 1);
            }
        }
        if let Some(pos) = self.history_pos {
            self.input = self.history[pos].clone();
            self.cursor = self.input.chars().count();
        }
    }

    pub(super) fn history_newer(&mut self) {
        let Some(pos) = self.history_pos else {
            return;
        };
        if pos + 1 >= self.history.len() {
            self.history_pos = None;
            self.input = self.stash.clone();
        } else {
            self.history_pos = Some(pos + 1);
            self.input = self.history[pos + 1].clone();
        }
        self.cursor = self.input.chars().count();
    }

    pub(super) fn complete(&mut self) {
        let suggestions = self.suggestions();
        if suggestions.is_empty() {
            return;
        }
        let index = self.sug_i.min(suggestions.len() - 1);
        let selected = &suggestions[index].0;
        self.input = format!("{} ", selected);
        self.cursor = self.input.chars().count();
        self.sug_i = 0;
    }

    fn on_setup_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('c') if ctrl => self.should_quit = true,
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
        let count = if self.setup_field == 0 {
            self.setup_key.chars().count()
        } else {
            self.setup_endpoint.chars().count()
        };
        let cursor = if self.setup_field == 0 {
            self.setup_key_cursor
        } else {
            self.setup_endpoint_cursor
        } as isize;
        self.setup_set_cursor((cursor + delta).clamp(0, count as isize) as usize);
    }

    fn setup_set_cursor(&mut self, cursor: usize) {
        let count = if self.setup_field == 0 {
            self.setup_key.chars().count()
        } else {
            self.setup_endpoint.chars().count()
        };
        let cursor = cursor.min(count);
        if self.setup_field == 0 {
            self.setup_key_cursor = cursor;
        } else {
            self.setup_endpoint_cursor = cursor;
        }
    }

    fn setup_replace(&mut self, value: String) {
        let cursor = value.chars().count();
        if self.setup_field == 0 {
            self.setup_key = value;
            self.setup_key_cursor = cursor;
        } else {
            self.setup_endpoint = value;
            self.setup_endpoint_cursor = cursor;
        }
        self.setup_error.clear();
    }
}
