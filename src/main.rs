//! Entrypoint for the android-maintenance terminal application.

use std::io::{self, Write, stdout};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossterm::cursor::Show;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use android_maintenance::adb::{self, AdbRunner, StdAdbRunner};
use android_maintenance::app::{App, Key};
use android_maintenance::ui::{self, TerminalGuard};

const POLL_TIMEOUT: Duration = Duration::from_millis(50);

fn run_cleanup_once(restored: &AtomicBool, cleanup: impl FnOnce()) {
    if !restored.swap(true, Ordering::SeqCst) {
        cleanup();
    }
}

fn restore_terminal_once(restored: &AtomicBool) {
    run_cleanup_once(restored, || {
        let _ = execute!(stdout(), LeaveAlternateScreen, Show);
        let _ = disable_raw_mode();
        let _ = stdout().flush();
    });
}

fn map_key(code: KeyCode) -> Option<Key> {
    match code {
        KeyCode::Up => Some(Key::Up),
        KeyCode::Down => Some(Key::Down),
        KeyCode::Left => Some(Key::Left),
        KeyCode::Right => Some(Key::Right),
        KeyCode::Enter => Some(Key::Enter),
        KeyCode::Esc => Some(Key::Esc),
        KeyCode::Backspace => Some(Key::Backspace),
        KeyCode::Tab => Some(Key::Tab),
        KeyCode::BackTab => Some(Key::BackTab),
        KeyCode::PageUp => Some(Key::PageUp),
        KeyCode::PageDown => Some(Key::PageDown),
        KeyCode::Char(ch) => Some(Key::Char(ch)),
        _ => None,
    }
}

fn map_key_event(key: KeyEvent) -> Option<Key> {
    if key.kind != KeyEventKind::Press {
        return None;
    }
    map_key(key.code)
}

fn run(adb_path: PathBuf) -> io::Result<()> {
    let restored = Arc::new(AtomicBool::new(false));
    let hook_restored = Arc::clone(&restored);
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal_once(&hook_restored);
        previous_hook(info);
    }));

    enable_raw_mode()?;
    let guard_restored = Arc::clone(&restored);
    let _guard = TerminalGuard::new(move || restore_terminal_once(&guard_restored));

    let mut out = stdout();
    execute!(out, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout());
    let mut terminal = Terminal::new(backend)?;

    let runner: Arc<dyn AdbRunner> = Arc::new(StdAdbRunner::new(adb_path));
    let mut app = App::new(runner);
    if let Ok((width, height)) = crossterm::terminal::size() {
        app.set_viewport(width, height);
    }

    loop {
        app.poll();
        terminal.draw(|frame| ui::render(frame, &app))?;
        if app.should_quit() {
            break;
        }
        if event::poll(POLL_TIMEOUT)? {
            match event::read()? {
                Event::Key(key) => {
                    if let Some(mapped) = map_key_event(key) {
                        app.handle_key(mapped);
                    }
                }
                Event::Resize(width, height) => {
                    app.set_viewport(width, height);
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let adb_path = match adb::resolve_adb() {
        Ok(path) => path,
        Err(error) => {
            eprint!("{}", ui::adb_missing_text(&error.to_string()));
            return ExitCode::FAILURE;
        }
    };
    match run(adb_path) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("android-maintenance: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    #[test]
    fn key_events_map_presses_and_ignore_release_and_repeat() {
        let press = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE);
        assert_eq!(map_key_event(press), Some(Key::Char('q')));

        let release = KeyEvent::new_with_kind(
            KeyCode::Char('q'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        );
        assert_eq!(map_key_event(release), None);

        let repeat =
            KeyEvent::new_with_kind(KeyCode::Down, KeyModifiers::NONE, KeyEventKind::Repeat);
        assert_eq!(map_key_event(repeat), None);

        assert_eq!(
            map_key_event(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)),
            Some(Key::Up)
        );
        assert_eq!(
            map_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            Some(Key::Enter)
        );
        assert_eq!(
            map_key_event(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT)),
            Some(Key::BackTab)
        );
        assert_eq!(
            map_key_event(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE)),
            Some(Key::PageUp)
        );
        assert_eq!(
            map_key_event(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE)),
            Some(Key::PageDown)
        );
        assert_eq!(
            map_key_event(KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE)),
            None
        );
    }

    #[test]
    fn cleanup_shared_between_guard_and_panic_hook_runs_exactly_once() {
        let restored = AtomicBool::new(false);
        let calls = std::cell::Cell::new(0);
        run_cleanup_once(&restored, || calls.set(calls.get() + 1));
        run_cleanup_once(&restored, || calls.set(calls.get() + 1));
        assert_eq!(calls.get(), 1);
        assert!(restored.load(Ordering::SeqCst));
    }
}
