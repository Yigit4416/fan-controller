mod actions;
mod editor;
mod model;
mod ui;

use crossterm::{
    cursor::Show,
    event::{self, Event, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use model::*;
use ratatui::{backend::CrosstermBackend, Terminal};
use std::{
    io::{self, IsTerminal},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

struct Screen;
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), Show, LeaveAlternateScreen);
        let _ = disable_raw_mode();
    }
}

pub fn start(preview: bool, auto_start: bool) -> io::Result<()> {
    if !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        return Err(io::Error::other(
            "dashboard needs an interactive terminal. Use fanctl status for plain output.",
        ));
    }
    let mut app = App::new(preview);
    if auto_start {
        eprintln!("Starting background AWCC curve. Closing the dashboard leaves it running. Use fanctl stop to request Dell profile control.");
        if let Err(e) = crate::background::launch() {
            app.control_error = Some(e);
        }
    }
    enable_raw_mode()?;
    let _screen = Screen;
    execute!(io::stdout(), EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;

    let (tx, rx) = mpsc::sync_channel(1);
    let (rate, changes) = mpsc::channel();
    let mut interval = app.settings.interval();
    thread::spawn(move || {
        let mut source = Source::new(preview);
        loop {
            let start = Instant::now();
            let sample = source.read();
            if tx.send(sample).is_err() {
                break;
            }
            loop {
                match changes.recv_timeout(interval.saturating_sub(start.elapsed())) {
                    Ok(new) => interval = new,
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(_) => return,
                }
            }
        }
    });
    let mut last = Instant::now();
    let mut dirty = true;
    let mut check = None;
    loop {
        match rx.try_recv() {
            Ok(result) => {
                app.update(result);
                last = Instant::now();
                dirty = true;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err(io::Error::other("monitor stopped"))
            }
            Err(_)
                if last.elapsed() > (app.settings.interval() * 4).max(Duration::from_secs(8))
                    && app.error.is_none() =>
            {
                app.update(Err("Waiting for hardware. Readings expired.".into()));
                dirty = true;
            }
            _ => {}
        }
        if !preview && check.is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(1)) {
            check = Some(Instant::now());
            match crate::background::status() {
                Ok(state) => {
                    app.control = state;
                    if matches!(
                        state,
                        crate::background::Status::Running(_) | crate::background::Status::Failsafe
                    ) {
                        app.control_error = None;
                    }
                }
                Err(e) => {
                    app.control_error = Some(e);
                }
            }
            app.refresh();
            dirty = true;
        }
        if let Some(actions::Dialog::Stopping(rx)) = &app.dialog {
            match rx.try_recv() {
                Ok(Ok(message)) => {
                    drop(_screen);
                    println!("{message}");
                    return Ok(());
                }
                Ok(Err(e)) => {
                    app.dialog = Some(actions::Dialog::Error(e));
                    dirty = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(_) => {
                    app.dialog = Some(actions::Dialog::Error("No stop confirmation".into()));
                    dirty = true;
                }
            }
        }
        if dirty {
            terminal.draw(|f| ui::draw(f, &app))?;
            dirty = false;
        }
        if event::poll(Duration::from_millis(100))? {
            match event::read()? {
                Event::Key(k) if k.kind == KeyEventKind::Press => {
                    let old = app.settings.interval();
                    if app.key(k) {
                        return Ok(());
                    }
                    if old != app.settings.interval() {
                        let _ = rate.send(app.settings.interval());
                    }
                    dirty = true;
                }
                Event::Resize(..) => dirty = true,
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests;
