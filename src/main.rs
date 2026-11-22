mod api;
mod app;
mod cli;
mod files;
mod history;
mod runtime;
mod snapshot;
mod text;
mod theme;
mod ui;

pub const APP_NAME: &str = "Tender";
pub const APP_BIN: &str = "tender";

use std::io::{self, stdout};
use std::time::Duration;

use crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use crossterm::execute;
use crossterm::terminal::SetTitle;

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
            terminal.draw(|frame| ui::draw(frame, &mut app))?;
            dirty = false;
            if let Some(text) = app.take_pending_clipboard() {
                if !crate::app::copy_to_clipboard(&text) {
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
