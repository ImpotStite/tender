use std::io::{self, stdout};
use std::time::Duration;

use crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use crossterm::execute;
use crossterm::terminal::SetTitle;
use tender::{app, cli, theme, ui, APP_NAME};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = cli::dispatch(&args) {
        std::process::exit(code);
    }
    if let Err(err) = run() {
        eprintln!("{err}");
        std::process::exit(1);
    }
}

fn run() -> io::Result<()> {
    let _ = execute!(stdout(), SetTitle(APP_NAME));
    let mut terminal = ratatui::init();
    let _restore = Restore;
    let _ = execute!(stdout(), EnableBracketedPaste, EnableMouseCapture);
    let mut app = app::App::new().map_err(io::Error::other)?;
    let color_mode = theme::detect_color_mode();
    let mut dirty = true;
    let mut last_anim = ui::anim_phase();
    while !app.should_quit {
        if app.drain() {
            dirty = true;
        }
        if app.save_draft_if_due() {
            dirty = true;
        }
        if app.poll_transients() {
            dirty = true;
        }
        let anim = ui::anim_phase();
        if anim != last_anim {
            last_anim = anim;
            dirty = true;
        }
        if dirty {
            terminal.draw(|frame| ui::draw_with_color_mode(frame, &mut app, color_mode))?;
            dirty = false;
            if let Some(text) = app.take_pending_clipboard() {
                if !app::copy_to_clipboard(&text) {
                    app.toast("Could not copy to the clipboard.");
                    dirty = true;
                }
            }
        }
        let wait = if app.streaming { 30 } else { 120 };
        if event::poll(Duration::from_millis(wait))? {
            app.handle(event::read()?);
            dirty = true;
        }
    }
    app.flush_settings().map_err(io::Error::other)?;
    Ok(())
}

struct Restore;

impl Drop for Restore {
    fn drop(&mut self) {
        let _ = execute!(stdout(), DisableBracketedPaste, DisableMouseCapture);
        ratatui::restore();
    }
}
