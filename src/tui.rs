//! Terminal setup, event loop and restoration.

use std::io::{Stdout, stdout};
use std::time::Duration;

use crossterm::cursor::Show;
use crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::DefaultTerminal;
use ratatui::backend::CrosstermBackend;

use crate::app::App;
use crate::collect::{CollectOptions, Collector};
use crate::config::{Config, MAX_REFRESH_MS, MIN_REFRESH_MS};
use crate::error::{Error, Result};
use crate::i18n::Lang;
use crate::model::{LockedFocus, Section};
use crate::ui;

/// Options passed from the CLI.
#[derive(Debug, Clone, Default)]
pub struct TuiOptions {
    pub section: Option<Section>,
    pub refresh_ms: Option<u64>,
    pub watch_pid: Option<u32>,
    pub lang: Lang,
    /// Pin this panel to a captured focus process.
    pub locked: Option<LockedFocus>,
}

pub fn run(mut config: Config, options: TuiOptions) -> Result<()> {
    config.language = options.lang.code().to_string();
    if let Some(refresh) = options.refresh_ms {
        config.refresh_ms = refresh.clamp(MIN_REFRESH_MS, MAX_REFRESH_MS);
    }
    if let Some(pid) = options.watch_pid {
        config.watch_pid = Some(pid);
    }

    let mut collector = Collector::new()?;
    collector.warm_up();
    let snapshot = collector.collect(&CollectOptions::from_config(&config));
    let mut app = App::new(snapshot, config, Some(collector));
    if let Some(section) = options.section {
        app.set_section(section);
    }
    if let Some(locked) = options.locked {
        app.lock_focus(locked);
    }
    app.enable_desktop();

    install_panic_hook();
    let mut terminal = setup_terminal()?;
    if app.follow_focus && app.config.watch.auto_window {
        let initial_pid = app
            .watched_pid
            .or_else(|| app.snapshot.focus.as_ref().and_then(|focus| focus.pid));
        let _ = crate::desktop::spawn_watch(&app.config, options.lang, initial_pid);
    }
    let result = event_loop(&mut terminal, &mut app);
    restore_terminal();
    result.map_err(Error::Io)
}

pub(crate) fn setup_terminal() -> Result<DefaultTerminal> {
    enable_raw_mode()?;
    let mut output = stdout();
    execute!(output, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(output);
    let mut terminal = ratatui::Terminal::new(backend)?;
    terminal.clear()?;
    Ok(terminal)
}

pub(crate) fn restore_terminal() {
    let _ = disable_raw_mode();
    let mut output: Stdout = stdout();
    let _ = execute!(output, DisableMouseCapture, LeaveAlternateScreen, Show);
}

pub(crate) fn install_panic_hook() {
    let original = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        original(info);
    }));
}

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App) -> std::io::Result<()> {
    loop {
        app.tick();
        terminal.draw(|frame| ui::draw(frame, app))?;
        if app.should_quit {
            break;
        }
        if event::poll(Duration::from_millis(200))? {
            match event::read()? {
                Event::Key(key) => {
                    if app.handle_key(key) {
                        break;
                    }
                }
                Event::Mouse(mouse) => app.handle_mouse(mouse),
                Event::Resize(_, _) => {}
                _ => {}
            }
        }
    }
    Ok(())
}
