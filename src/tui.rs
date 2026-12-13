//! Terminal setup, event loop and restoration.

use std::io::{Stdout, stdout};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crossterm::cursor::Show;
use crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::DefaultTerminal;
use ratatui::backend::CrosstermBackend;

use crate::app::{App, SamplerHandle, SamplerRequest, SamplerResult};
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
    pub files: Option<std::path::PathBuf>,
    pub lang: Lang,
    /// Pin this panel to a captured focus process.
    pub locked: Option<LockedFocus>,
    /// Register this process in the cross-instance manager.
    pub instance_kind: crate::instances::InstanceKind,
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
    let sampler = start_sampler(collector);
    let mut app = App::new(snapshot, config, None);
    app.attach_sampler(sampler);
    if let Some(section) = options.section {
        app.set_section(section);
    }
    if let Some(files) = options.files {
        app.open_files(files);
    }
    let instance_target = options
        .locked
        .as_ref()
        .map(|locked| (locked.pid, locked.app.clone(), locked.title.clone()));
    let instance_kind = options.instance_kind;
    if let Some(locked) = options.locked {
        app.lock_focus(locked);
    }
    if let Some((pid, app_name, title)) = instance_target {
        let label = if title.is_empty() {
            app_name.clone()
        } else {
            title.clone()
        };
        if let Some(guard) = crate::instances::InstanceGuard::register(
            instance_kind,
            Some(pid),
            app_name,
            title,
            format!("rtop · {label} [{pid}]"),
        ) {
            app.attach_instance(guard);
        }
    } else if let Some(guard) = crate::instances::InstanceGuard::register(
        instance_kind,
        None,
        String::new(),
        String::new(),
        "rtop".to_string(),
    ) {
        app.attach_instance(guard);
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

fn start_sampler(mut collector: Collector) -> SamplerHandle {
    let (requests, request_rx) = mpsc::channel::<SamplerRequest>();
    let (result_tx, results) = mpsc::channel::<SamplerResult>();
    let _ = std::thread::Builder::new()
        .name("rtop-sampler".into())
        .spawn(move || {
            while let Ok(request) = request_rx.recv() {
                if request.invalidate_services {
                    collector.invalidate_services();
                }
                let started = Instant::now();
                let snapshot = collector.collect(&request.options);
                if result_tx
                    .send(SamplerResult {
                        snapshot,
                        elapsed: started.elapsed(),
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
    SamplerHandle { requests, results }
}

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App) -> std::io::Result<()> {
    loop {
        app.tick();
        terminal.draw(|frame| ui::draw(frame, app))?;
        if app.should_quit {
            break;
        }
        if event::poll(Duration::from_millis(50))? {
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
