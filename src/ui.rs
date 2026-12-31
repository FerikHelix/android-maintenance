//! Terminal rendering and terminal cleanup guard.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

use crate::app::{App, ConfirmAction, ConfirmButton, ConfirmDialog, KeyHint, Screen, StatusKind};
use crate::miui::PreviewState;
use crate::optimize::Metric;

/// Minimum terminal width for normal rendering.
pub const MIN_WIDTH: u16 = 60;
/// Minimum terminal height for normal rendering.
pub const MIN_HEIGHT: u16 = 16;
/// Warning shown instead of the normal UI when the terminal is too small.
pub const TOO_SMALL_HEADING: &str = "Terminal too small";
const STATUS_COMPACT_LINES: usize = 3;

/// Runs a cleanup callback exactly once when dropped or restored explicitly.
///
/// The entrypoint uses this to restore raw mode and the alternate screen on any
/// exit path, and tests use it with an injected flag to verify cleanup without
/// a real TTY.
pub struct TerminalGuard<F: FnOnce()> {
    cleanup: Option<F>,
}

impl<F: FnOnce()> TerminalGuard<F> {
    /// Create a guard that runs `cleanup` on drop unless [`Self::restore`] ran first.
    pub fn new(cleanup: F) -> Self {
        Self {
            cleanup: Some(cleanup),
        }
    }

    /// Run the cleanup callback now, if it has not run already.
    pub fn restore(&mut self) {
        if let Some(cleanup) = self.cleanup.take() {
            cleanup();
        }
    }

    /// Whether the cleanup callback is still pending.
    pub fn is_armed(&self) -> bool {
        self.cleanup.is_some()
    }
}

impl<F: FnOnce()> Drop for TerminalGuard<F> {
    fn drop(&mut self) {
        self.restore();
    }
}

/// Actionable plain-text message printed when ADB cannot be resolved at startup.
pub fn adb_missing_text(detail: &str) -> String {
    format!(
        "android-maintenance: ADB is unavailable.\n\n{detail}\n\nAndroid SDK platform-tools is required. Install it and then either:\n  - add platform-tools to your PATH, or\n  - set ADB=/path/to/platform-tools/adb, or\n  - set ANDROID_HOME or ANDROID_SDK_ROOT so platform-tools/adb is found.\n\nLookup order: ADB, PATH, $ANDROID_HOME/platform-tools/adb, $ANDROID_SDK_ROOT/platform-tools/adb, $HOME/Android/Sdk/platform-tools/adb.\n"
    )
}

/// Render the startup ADB-missing error into a frame (used for non-interactive presentation).
pub fn render_adb_missing(frame: &mut Frame<'_>, detail: &str) {
    let area = frame.area();
    let width = area.width.saturating_sub(2).max(1) as usize;
    let lines: Vec<Line<'static>> = adb_missing_text(detail)
        .split('\n')
        .flat_map(|line| wrap_text(line, width))
        .map(Line::from)
        .collect();
    let block = Block::bordered().title(Span::styled(" ADB unavailable ", error_style()));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

/// Render the full application state into a ratatui frame without mutating it.
pub fn render(frame: &mut Frame<'_>, app: &App) {
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        render_too_small(frame, area);
        return;
    }

    match app.screen() {
        Screen::Picker => render_picker(frame, app),
        Screen::Main => render_shell(frame, app, "Main", render_main_body),
        Screen::Apps => render_shell(frame, app, "Apps", render_apps_body),
        Screen::Optimize => render_shell(frame, app, "Optimize", render_optimize_body),
        Screen::Miui => render_shell(frame, app, "MIUI", render_miui_body),
        Screen::MiuiPreview => render_shell(
            frame,
            app,
            "MIUI category preview",
            render_miui_preview_body,
        ),
    }
    if app.status_detail_open() && app.status().is_some() {
        render_status_detail(frame, area, app);
    }
}

// ---------------------------------------------------------------------------
// Styles
// ---------------------------------------------------------------------------

fn title_style() -> Style {
    Style::default()
        .fg(Color::Cyan)
        .add_modifier(Modifier::BOLD)
}

fn info_style() -> Style {
    Style::default()
        .fg(Color::Yellow)
        .add_modifier(Modifier::BOLD)
}

fn success_style() -> Style {
    Style::default()
        .fg(Color::Green)
        .add_modifier(Modifier::BOLD)
}

fn error_style() -> Style {
    Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
}

fn selected_style() -> Style {
    Style::default()
        .fg(Color::White)
        .bg(Color::Blue)
        .add_modifier(Modifier::BOLD)
}

fn dim_style() -> Style {
    Style::default().fg(Color::DarkGray)
}

// ---------------------------------------------------------------------------
// Text helpers
// ---------------------------------------------------------------------------

fn char_prefix(input: &str, max_chars: usize) -> (&str, &str) {
    match input.char_indices().nth(max_chars) {
        Some((index, _)) => (&input[..index], &input[index..]),
        None => (input, ""),
    }
}

fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    for raw in text.split('\n') {
        if raw.trim().is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        for word in raw.split_whitespace() {
            if current.is_empty() {
                let mut rest = word;
                while rest.chars().count() > width {
                    let (head, tail) = char_prefix(rest, width);
                    lines.push(head.to_string());
                    rest = tail;
                }
                current = rest.to_string();
            } else if current.chars().count() + 1 + word.chars().count() <= width {
                current.push(' ');
                current.push_str(word);
            } else {
                lines.push(std::mem::take(&mut current));
                let mut rest = word;
                while rest.chars().count() > width {
                    let (head, tail) = char_prefix(rest, width);
                    lines.push(head.to_string());
                    rest = tail;
                }
                current = rest.to_string();
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn styled_lines(text: &str, width: usize, style: Style) -> Vec<Line<'static>> {
    wrap_text(text, width)
        .into_iter()
        .map(|line| Line::from(Span::styled(line, style)))
        .collect()
}

fn labeled_lines(label: &str, value: &str, width: usize, style: Style) -> Vec<Line<'static>> {
    let prefix = format!("{label}: ");
    let indent = " ".repeat(prefix.chars().count());
    let mut out = Vec::new();
    for (line_index, raw) in value.split('\n').enumerate() {
        let available = width.saturating_sub(prefix.chars().count()).max(1);
        for (chunk_index, chunk) in wrap_text(raw, available).into_iter().enumerate() {
            let line = if line_index == 0 && chunk_index == 0 {
                format!("{prefix}{chunk}")
            } else {
                format!("{indent}{chunk}")
            };
            out.push(Line::from(Span::styled(line, style)));
        }
    }
    if out.is_empty() {
        out.push(Line::from(Span::styled(prefix, style)));
    }
    out
}

fn pack_hints(hints: &[KeyHint], width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut current = String::new();
    for hint in hints {
        let item = format!("{}: {}", hint.key, hint.description);
        if current.is_empty() {
            current = item;
        } else if current.chars().count() + 3 + item.chars().count() <= width {
            current.push_str(" | ");
            current.push_str(&item);
        } else {
            lines.push(std::mem::take(&mut current));
            current = item;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn visible_window(len: usize, selection: usize, height: usize) -> std::ops::Range<usize> {
    if len == 0 || height == 0 {
        return 0..0;
    }
    if len <= height {
        return 0..len;
    }
    let selection = selection.min(len - 1);
    let mut start = selection.saturating_sub(height / 2);
    if start + height > len {
        start = len - height;
    }
    start..start + height
}

// ---------------------------------------------------------------------------
// Shared chrome: header, footer banners, busy indicator, hints, dialogs
// ---------------------------------------------------------------------------

struct FooterContent {
    status: Vec<Line<'static>>,
    busy: Vec<Line<'static>>,
    hints: Vec<Line<'static>>,
}

impl FooterContent {
    fn heights(&self) -> (u16, u16, u16) {
        (
            self.status.len() as u16,
            self.busy.len() as u16,
            self.hints.len().max(1) as u16,
        )
    }
}

fn status_tag_style(kind: StatusKind) -> (&'static str, Style) {
    match kind {
        StatusKind::Success => ("SUCCESS", success_style()),
        StatusKind::Failure => ("FAILURE", error_style()),
        StatusKind::Info => ("INFO", info_style()),
    }
}

fn status_wrapped_lines(banner: &crate::app::StatusBanner, width: usize) -> (Vec<String>, Style) {
    let (tag, style) = status_tag_style(banner.kind);
    let text = format!("[{tag}] {}", banner.message);
    (wrap_text(&text, width), style)
}

fn footer_content(app: &App, width: usize) -> FooterContent {
    let mut status = Vec::new();
    if let Some(banner) = app.status() {
        let (full, style) = status_wrapped_lines(banner, width);
        if full.len() <= STATUS_COMPACT_LINES {
            status.extend(
                full.into_iter()
                    .map(|line| Line::from(Span::styled(line, style))),
            );
        } else {
            for line in full.into_iter().take(STATUS_COMPACT_LINES - 1) {
                status.push(Line::from(Span::styled(line, style)));
            }
            status.push(Line::from(Span::styled(
                "... more: press s to view full status".to_string(),
                info_style(),
            )));
        }
    }
    let busy = app
        .busy_text()
        .map(|text| {
            let full = format!("Busy: {text}");
            wrap_text(&full, width)
                .into_iter()
                .map(|line| Line::from(Span::styled(line, info_style())))
                .collect()
        })
        .unwrap_or_default();
    let hints = pack_hints(&app.key_hints(), width)
        .into_iter()
        .map(|line| Line::from(Span::styled(line, dim_style())))
        .collect();
    FooterContent {
        status,
        busy,
        hints,
    }
}

fn render_shell(
    frame: &mut Frame<'_>,
    app: &App,
    title: &str,
    body: impl FnOnce(&mut Frame<'_>, Rect, &App),
) {
    let area = frame.area();
    let width = area.width as usize;
    let footer = footer_content(app, width);
    let (status_h, busy_h, hints_h) = footer.heights();
    let body_h = area
        .height
        .saturating_sub(1u16.saturating_add(status_h + busy_h + hints_h))
        .max(1);
    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(body_h),
        Constraint::Length(status_h),
        Constraint::Length(busy_h),
        Constraint::Length(hints_h),
    ])
    .split(area);

    let header = Line::from(Span::styled(header_text(app, title), title_style()));
    frame.render_widget(Paragraph::new(header), chunks[0]);
    body(frame, chunks[1], app);
    render_footer(frame, &chunks, footer);

    if let Some(dialog) = app.confirmation() {
        render_confirm_dialog(frame, area, dialog, app.confirmation_scroll());
    }
}

fn render_footer(frame: &mut Frame<'_>, chunks: &[Rect], footer: FooterContent) {
    if !footer.status.is_empty() {
        frame.render_widget(Paragraph::new(footer.status), chunks[2]);
    }
    if !footer.busy.is_empty() {
        frame.render_widget(Paragraph::new(footer.busy), chunks[3]);
    }
    frame.render_widget(Paragraph::new(footer.hints), chunks[4]);
}

fn header_text(app: &App, title: &str) -> String {
    let mut parts = Vec::new();
    match app.selected_device() {
        Some(device) => {
            let mut text = format!("Device: {}", device.serial);
            if let Some(model) = &device.model {
                text.push_str(&format!(" ({model})"));
            }
            parts.push(text);
            parts.push(format!("user {}", device.user_id));
        }
        None => parts.push("Device: (none)".to_string()),
    }
    if let Some(rom) = app.rom_info() {
        parts.push(format!("{} {} ({})", rom.label(), rom.version, rom.region));
    }
    parts.push(title.to_string());
    parts.join(" | ")
}

fn render_too_small(frame: &mut Frame<'_>, area: Rect) {
    let message = format!(
        "{TOO_SMALL_HEADING}\nMinimum size: {MIN_WIDTH}x{MIN_HEIGHT} (current: {}x{})\nResize the terminal to continue.",
        area.width, area.height
    );
    let lines: Vec<Line<'static>> = message
        .split('\n')
        .map(|line| Line::from(Span::styled(line.to_string(), info_style())))
        .collect();
    let width = area.width.min(60);
    let height = (lines.len() as u16).min(area.height);
    let rect = centered_rect(area, width, height);
    frame.render_widget(Paragraph::new(lines), rect);
}

fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    let x = area.x + (area.width - width) / 2;
    let y = area.y + (area.height - height) / 2;
    Rect::new(x, y, width, height)
}

// ---------------------------------------------------------------------------
// Picker
// ---------------------------------------------------------------------------

fn render_picker(frame: &mut Frame<'_>, app: &App) {
    let area = frame.area();
    let width = area.width as usize;
    let footer = footer_content(app, width);
    let (status_h, busy_h, hints_h) = footer.heights();
    let body_h = area
        .height
        .saturating_sub(1u16.saturating_add(status_h + busy_h + hints_h))
        .max(1);
    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(body_h),
        Constraint::Length(status_h),
        Constraint::Length(busy_h),
        Constraint::Length(hints_h),
    ])
    .split(area);

    let header = Line::from(Span::styled(
        "Android Maintenance - Device picker",
        title_style(),
    ));
    frame.render_widget(Paragraph::new(header), chunks[0]);
    render_picker_body(frame, chunks[1], app);
    render_footer(frame, &chunks, footer);
}

fn render_picker_body(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let width = area.width as usize;
    let height = area.height as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();

    if let Some(error) = app.picker_error() {
        lines.extend(styled_lines(
            &format!("Error: {error}"),
            width,
            error_style(),
        ));
        lines.push(Line::from(Span::styled(
            "Press R to refresh devices.".to_string(),
            info_style(),
        )));
    }

    let devices = app.picker_devices();
    let guidance: Vec<Line<'static>> = app
        .picker_guidance()
        .map(|text| styled_lines(&format!("Guidance: {text}"), width, info_style()))
        .unwrap_or_default();

    if devices.is_empty() {
        if app.picker_error().is_none()
            && let Some(text) = app.picker_empty_text()
        {
            lines.extend(styled_lines(text, width, Style::default()));
        }
    } else {
        let remaining = height.saturating_sub(lines.len() + guidance.len()).max(1);
        let range = visible_window(devices.len(), app.picker_selection(), remaining);
        for (index, device) in devices
            .iter()
            .enumerate()
            .skip(range.start)
            .take(range.len())
        {
            let selected = index == app.picker_selection();
            let marker = if selected { ">" } else { " " };
            let model = device.model.as_deref().unwrap_or("unknown");
            let text = format!(
                "{marker} {} [{}] model: {model}",
                device.serial,
                device.state.label()
            );
            let style = if selected {
                selected_style()
            } else if device.is_selectable() {
                Style::default()
            } else {
                dim_style()
            };
            lines.push(Line::from(Span::styled(text, style)));
        }
    }

    lines.extend(guidance);
    frame.render_widget(Paragraph::new(lines), area);
}

// ---------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------

fn render_main_body(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let width = area.width as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(Span::styled(
        "Select a section:".to_string(),
        info_style(),
    )));
    for (index, section) in app.main_sections().into_iter().enumerate() {
        let selected = index == app.main_selection();
        let marker = if selected { ">" } else { " " };
        let description = match section {
            crate::app::MainSection::Apps => {
                "browse/filter installed apps; uninstall user apps; debloat or restore system apps"
            }
            crate::app::MainSection::Optimize => {
                "storage and RAM overview; trim caches; stop background apps; tweaks"
            }
            crate::app::MainSection::Miui => {
                if app.miui_read_only() {
                    "HyperOS detected (read-only); MIUI-only actions disabled"
                } else {
                    "MIUI Optimization toggle and curated debloat presets"
                }
            }
        };
        let text = format!("{marker} {} - {description}", section.label());
        let style = if selected {
            selected_style()
        } else {
            Style::default()
        };
        lines.push(Line::from(Span::styled(text, style)));
    }
    lines.push(Line::from(""));
    if let Some(rom) = app.rom_info() {
        let text = if rom.is_xiaomi() {
            format!(
                "Detected ROM: {} {} | Region: {}",
                rom.label(),
                rom.version,
                rom.region
            )
        } else {
            "Detected ROM: Non-Xiaomi (no MIUI/HyperOS properties; MIUI section unavailable)"
                .to_string()
        };
        lines.extend(styled_lines(&text, width, Style::default()));
    }
    if let Some(error) = app.rom_error() {
        lines.extend(styled_lines(
            &format!("MIUI information unavailable: {error}"),
            width,
            error_style(),
        ));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

// ---------------------------------------------------------------------------
// Apps
// ---------------------------------------------------------------------------

fn render_apps_body(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let width = area.width as usize;
    let height = area.height as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();
    let result = app.apps_filter_result();
    let matched = result.matched_count();
    let total = result.total_inventory();
    let type_label = app.apps_type_filter().label();
    let query = app.apps_query();

    let filter_text = if app.apps_editing_search() {
        format!(
            "EDITING search | Search: \"{query}\"_ | Type: {type_label} | Matches: {matched}/{total}"
        )
    } else {
        format!("Search: \"{query}\" | Type: {type_label} | Matches: {matched}/{total}")
    };
    let filter_style = if app.apps_editing_search() {
        info_style()
    } else {
        title_style()
    };
    lines.push(Line::from(Span::styled(filter_text, filter_style)));
    if app.apps_editing_search() {
        lines.push(Line::from(Span::styled(
            "Editing search query (Enter/Esc finishes, Backspace deletes).".to_string(),
            info_style(),
        )));
    }

    if let Some(error) = app.apps_error() {
        lines.extend(styled_lines(
            &format!("Error: {error}"),
            width,
            error_style(),
        ));
        lines.push(Line::from(Span::styled(
            "Press R to retry loading the app inventory.".to_string(),
            info_style(),
        )));
    }

    match result {
        crate::apps::FilterResult::EmptyInventory => {
            if app.apps_error().is_none() {
                if app.apps_inventory().is_none() {
                    lines.push(Line::from("Loading app inventory..."));
                } else {
                    lines.extend(styled_lines(
                        "Inventory is empty: the device reported no packages for this user.",
                        width,
                        Style::default(),
                    ));
                }
            }
        }
        crate::apps::FilterResult::NoMatches { total_inventory } => {
            lines.extend(styled_lines(
                &format!(
                    "No apps match the current search/type filter. The inventory is not empty ({total_inventory} apps total); press / or t to change the filter."
                ),
                width,
                info_style(),
            ));
        }
        crate::apps::FilterResult::Matches { apps, .. } => {
            let remaining = height.saturating_sub(lines.len()).max(1);
            let range = visible_window(apps.len(), app.apps_selection(), remaining);
            for (index, entry) in apps.iter().enumerate().skip(range.start).take(range.len()) {
                let selected = index == app.apps_selection();
                let marker = if selected { ">" } else { " " };
                let text = format!("{marker} {} [{}]", entry.package, entry.kind.label());
                let style = if selected {
                    selected_style()
                } else {
                    Style::default()
                };
                lines.push(Line::from(Span::styled(text, style)));
            }
        }
    }
    frame.render_widget(Paragraph::new(lines), area);
}

// ---------------------------------------------------------------------------
// Optimize
// ---------------------------------------------------------------------------

fn render_optimize_body(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let width = area.width as usize;
    let height = area.height as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(Span::styled(
        "Storage and RAM overview:".to_string(),
        title_style(),
    )));
    match app.optimize_stats() {
        Some(stats) => {
            match &stats.storage {
                Metric::Available(storage) => {
                    let text = format!(
                        "Storage: total {}, used {}, available {}",
                        crate::optimize::format_bytes(storage.total_bytes),
                        crate::optimize::format_bytes(storage.used_bytes),
                        crate::optimize::format_bytes(storage.available_bytes)
                    );
                    lines.extend(styled_lines(&text, width, Style::default()));
                }
                Metric::Unavailable(error) => {
                    lines.extend(styled_lines(
                        &format!("Storage: unavailable - {error}"),
                        width,
                        error_style(),
                    ));
                }
            }
            match &stats.memory {
                Metric::Available(memory) => {
                    let text = format!(
                        "RAM: total {}, used {}, available {}",
                        crate::optimize::format_bytes(memory.total_bytes),
                        crate::optimize::format_bytes(memory.used_bytes),
                        crate::optimize::format_bytes(memory.available_bytes)
                    );
                    lines.extend(styled_lines(&text, width, Style::default()));
                }
                Metric::Unavailable(error) => {
                    lines.extend(styled_lines(
                        &format!("RAM: unavailable - {error}"),
                        width,
                        error_style(),
                    ));
                }
            }
        }
        None => {
            if app.optimize_error().is_none() {
                lines.push(Line::from("Storage and RAM overview not loaded."));
            }
        }
    }
    if let Some(error) = app.optimize_error() {
        lines.extend(styled_lines(
            &format!("Error: {error}"),
            width,
            error_style(),
        ));
        lines.push(Line::from(Span::styled(
            "Press R to refresh.".to_string(),
            info_style(),
        )));
    }

    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Tweaks:".to_string(),
        title_style(),
    )));
    let mut tweak_ranges: Vec<(usize, usize)> = Vec::new();
    match app.optimize_tweaks() {
        Some(tweaks) => {
            for (index, kind) in crate::optimize::TweakKind::ALL.into_iter().enumerate() {
                let selected = index == app.optimize_selection();
                let marker = if selected { ">" } else { " " };
                let (value_text, unavailable) = match tweaks.get(kind) {
                    Metric::Available(value) => (value.display(), false),
                    Metric::Unavailable(error) => {
                        (format!("unavailable - {error} [not editable]"), true)
                    }
                };
                let text = format!("{marker} {} ({}): {value_text}", kind.label(), kind.key());
                let style = if selected {
                    selected_style()
                } else if unavailable {
                    error_style()
                } else {
                    Style::default()
                };
                let range_start = lines.len();
                lines.extend(styled_lines(&text, width, style));
                tweak_ranges.push((range_start, lines.len()));
            }
        }
        None => {
            if app.optimize_error().is_none() {
                lines.push(Line::from("Tweaks not loaded."));
            }
        }
    }
    if lines.len() <= height {
        frame.render_widget(Paragraph::new(lines), area);
        return;
    }
    let mut start = 0usize;
    if let Some(&(sel_start, sel_end)) = tweak_ranges.get(app.optimize_selection()) {
        if sel_end > height {
            start = sel_end.saturating_sub(height);
        }
        if start > sel_start {
            start = sel_start;
        }
        let max_start = lines.len().saturating_sub(height);
        start = start.min(max_start);
        if start + height < sel_end {
            start = sel_end.saturating_sub(height).min(max_start);
        }
    }
    let visible: Vec<Line<'static>> = lines.into_iter().skip(start).take(height).collect();
    frame.render_widget(Paragraph::new(visible), area);
}

// ---------------------------------------------------------------------------
// MIUI panel and category preview
// ---------------------------------------------------------------------------

fn render_miui_body(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let width = area.width as usize;
    let height = area.height as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();

    if let Some(rom) = app.rom_info() {
        lines.push(Line::from(Span::styled(
            format!(
                "ROM: {} {} | Region: {}",
                rom.label(),
                rom.version,
                rom.region
            ),
            title_style(),
        )));
    }
    if let Some(notice) = app.miui_notice() {
        lines.extend(styled_lines(notice, width, info_style()));
    }
    if let Some(error) = app.rom_error() {
        lines.extend(styled_lines(
            &format!("MIUI information unavailable: {error}"),
            width,
            error_style(),
        ));
    }
    if let Some(error) = app.miui_error() {
        lines.extend(styled_lines(
            &format!("Error: {error}"),
            width,
            error_style(),
        ));
        if app.miui_actions_enabled() {
            lines.push(Line::from(Span::styled(
                "Press R to retry refreshing MIUI information.".to_string(),
                info_style(),
            )));
        }
    }

    let read_only = app.miui_read_only();
    let mut rows: Vec<(String, bool, bool)> = Vec::new();
    let optimization_text = if read_only {
        "MIUI Optimization: disabled on HyperOS (read-only)".to_string()
    } else {
        match app.miui_optimization() {
            None => "MIUI Optimization: not loaded".to_string(),
            Some(Metric::Available(value)) => format!("MIUI Optimization: {}", value.label()),
            Some(Metric::Unavailable(error)) => {
                format!("MIUI Optimization: unavailable - {error} [toggle disabled]")
            }
        }
    };
    rows.push((optimization_text, false, read_only));

    for (index, preview) in app.miui_category_previews().into_iter().enumerate() {
        let mut text = format!(
            "{} - {} present, {} to debloat",
            preview.category.label(),
            preview.present_count(),
            preview.to_debloat_count()
        );
        if read_only {
            text.push_str(" [disabled on HyperOS]");
        }
        rows.push((text, index + 1 == app.miui_selection(), read_only));
    }

    let remaining = height.saturating_sub(lines.len()).max(1);
    let range = visible_window(rows.len(), app.miui_selection(), remaining);
    for (index, (text, _, disabled)) in rows
        .into_iter()
        .enumerate()
        .skip(range.start)
        .take(range.len())
    {
        let selected = index == app.miui_selection();
        let marker = if selected { ">" } else { " " };
        let style = if selected {
            selected_style()
        } else if disabled {
            dim_style()
        } else {
            Style::default()
        };
        lines.push(Line::from(Span::styled(format!("{marker} {text}"), style)));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

fn render_miui_preview_body(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let width = area.width as usize;
    let height = area.height as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();

    let Some(preview) = app.miui_preview() else {
        lines.push(Line::from("No preset category is open."));
        frame.render_widget(Paragraph::new(lines), area);
        return;
    };

    lines.push(Line::from(Span::styled(
        format!("Category: {}", preview.category.label()),
        title_style(),
    )));
    lines.push(Line::from(format!(
        "Present: {} | Will debloat: {} | Already debloated: {}",
        preview.present_count(),
        preview.to_debloat_count(),
        preview.already_debloated_count()
    )));
    if let Some(notice) = app.miui_notice() {
        lines.extend(styled_lines(notice, width, info_style()));
    }
    if let Some(error) = app.miui_error() {
        lines.extend(styled_lines(
            &format!("Error: {error}"),
            width,
            error_style(),
        ));
    }

    let apply_line = if app.miui_apply_available() {
        Line::from(Span::styled(
            format!(
                "Apply available: press Enter to review and confirm debloating {} package(s).",
                preview.to_debloat_count()
            ),
            success_style(),
        ))
    } else if app.miui_read_only() {
        Line::from(Span::styled(
            "Apply disabled: HyperOS panel is read-only.".to_string(),
            info_style(),
        ))
    } else {
        Line::from(Span::styled(
            "Apply unavailable: nothing to debloat in this category on this device.".to_string(),
            info_style(),
        ))
    };
    lines.push(apply_line);

    let remaining = height.saturating_sub(lines.len()).max(1);
    let range = visible_window(preview.rows.len(), app.miui_preview_selection(), remaining);
    for (index, row) in preview
        .rows
        .iter()
        .enumerate()
        .skip(range.start)
        .take(range.len())
    {
        let selected = index == app.miui_preview_selection();
        let marker = if selected { ">" } else { " " };
        let text = format!(
            "{marker} {} ({}) - {}",
            row.package,
            row.label,
            row.state.label()
        );
        let style = if selected {
            selected_style()
        } else {
            match row.state {
                PreviewState::WillDebloat => Style::default().fg(Color::Green),
                PreviewState::AlreadyDebloated => Style::default().fg(Color::Yellow),
                PreviewState::NotOnDevice => dim_style(),
            }
        };
        lines.push(Line::from(Span::styled(text, style)));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

// ---------------------------------------------------------------------------
// Confirmation dialog
// ---------------------------------------------------------------------------

fn action_label(action: &ConfirmAction) -> String {
    match action {
        ConfirmAction::UninstallUserApp { package } => format!("Uninstall user app {package}"),
        ConfirmAction::DebloatSystemApp { package } => format!("Debloat system app {package}"),
        ConfirmAction::RestoreSystemApp { package } => format!("Restore system app {package}"),
        ConfirmAction::TrimCaches => "Trim app caches".to_string(),
        ConfirmAction::StopBackgroundApps => "Stop background apps".to_string(),
        ConfirmAction::ChangeTweak { kind, target } => {
            format!("Change {} to {}", kind.label(), target.display())
        }
        ConfirmAction::ResetTweaks => "Reset tweaks to defaults".to_string(),
        ConfirmAction::ToggleMiuiOptimization { value } => {
            format!("Change MIUI Optimization to {}", value.label())
        }
        ConfirmAction::ApplyPreset { category, packages } => format!(
            "Apply MIUI preset {} ({} packages)",
            category.label(),
            packages.len()
        ),
    }
}

fn render_status_detail(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let Some(banner) = app.status() else {
        return;
    };
    let text_width = area.width.saturating_sub(2).max(1) as usize;
    let (raw_lines, style) = status_wrapped_lines(banner, text_width);
    let total_lines = raw_lines.len();
    let lines: Vec<Line<'static>> = raw_lines
        .into_iter()
        .map(|line| Line::from(Span::styled(line, style)))
        .collect();
    let hint_text = "Up/Down or k/j: scroll | Esc/s/Enter: close | q: quit";
    let inner_height = area.height.saturating_sub(2) as usize;
    let show_hint = inner_height >= 2;
    let content_height = if show_hint {
        inner_height - 1
    } else {
        inner_height
    };
    let max_start = total_lines.saturating_sub(content_height);
    let start = app.status_scroll().min(max_start);
    let end = (start + content_height).min(total_lines);
    let title = format!(
        " Status detail [{}-{} of {}] ",
        if total_lines == 0 { 0 } else { start + 1 },
        end,
        total_lines
    );
    frame.render_widget(Clear, area);
    let block = Block::bordered()
        .title(Span::styled(title, title_style()))
        .border_style(Style::default().fg(Color::Yellow));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if content_height > 0 {
        let visible = lines
            .into_iter()
            .skip(start)
            .take(content_height)
            .collect::<Vec<_>>();
        let content_rect = Rect::new(
            inner.x,
            inner.y,
            inner.width,
            content_height.min(inner.height as usize) as u16,
        );
        frame.render_widget(Paragraph::new(visible), content_rect);
    }
    if show_hint && inner.height > 0 {
        let hint_rect = Rect::new(
            inner.x,
            inner.y + inner.height.saturating_sub(1),
            inner.width,
            1,
        );
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(hint_text, dim_style()))),
            hint_rect,
        );
    }
}

fn package_label(category: crate::miui::PresetCategory, package: &str) -> Option<&'static str> {
    category
        .entries()
        .iter()
        .find(|entry| entry.package == package)
        .map(|entry| entry.label)
}

fn render_confirm_dialog(frame: &mut Frame<'_>, area: Rect, dialog: &ConfirmDialog, scroll: usize) {
    let inner_width = area.width.saturating_sub(6).clamp(1, 92);
    let content_width = inner_width.saturating_sub(2).max(1) as usize;
    let action_lines = labeled_lines(
        "Action",
        &action_label(&dialog.action),
        content_width,
        Style::default(),
    );
    let device_lines = labeled_lines(
        "Device",
        &dialog.device_serial,
        content_width,
        Style::default(),
    );
    let has_packages = !dialog.packages.is_empty();
    let target_lines = if has_packages {
        let summary = match &dialog.action {
            ConfirmAction::ApplyPreset { category, .. } => format!(
                "Category: {}\nPackages to debloat ({}):",
                category.label(),
                dialog.packages.len()
            ),
            _ => dialog.target.clone(),
        };
        labeled_lines("Target", &summary, content_width, Style::default())
    } else {
        labeled_lines("Target", &dialog.target, content_width, Style::default())
    };
    let consequence_lines = labeled_lines(
        "Consequence",
        &dialog.consequence,
        content_width,
        Style::default(),
    );
    let mut fixed_lines: Vec<Line<'static>> = Vec::new();
    fixed_lines.extend(action_lines);
    fixed_lines.extend(device_lines);
    fixed_lines.extend(target_lines);
    fixed_lines.extend(consequence_lines);
    if dialog.irreversible {
        fixed_lines.extend(styled_lines(
            "WARNING: IRREVERSIBLE - this cannot be undone.",
            content_width,
            error_style(),
        ));
    }

    // Package blocks are wrapped at the dialog inner width (one line for curated packages).
    let package_blocks: Vec<Vec<String>> = if has_packages {
        let category = match &dialog.action {
            ConfirmAction::ApplyPreset { category, .. } => Some(*category),
            _ => None,
        };
        dialog
            .packages
            .iter()
            .map(|package| {
                let text = match category.and_then(|cat| package_label(cat, package)) {
                    Some(label) => format!("{package} ({label})"),
                    None => package.clone(),
                };
                wrap_text(&text, inner_width.saturating_sub(2).max(1) as usize)
            })
            .collect()
    } else {
        Vec::new()
    };
    let total_packages = package_blocks.len();
    let desired_content = if has_packages {
        fixed_lines.len() + 1 + package_blocks.iter().map(Vec::len).sum::<usize>()
    } else {
        fixed_lines.len()
    };
    let desired_height = (desired_content as u16).saturating_add(3);
    let dialog_width = inner_width.saturating_add(2).min(area.width);
    let dialog_height = desired_height.min(area.height).max(4);
    let rect = centered_rect(area, dialog_width, dialog_height);
    frame.render_widget(Clear, rect);
    let block = Block::bordered()
        .title(Span::styled(format!(" {} ", dialog.title), title_style()))
        .border_style(Style::default().fg(Color::Yellow));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    let content_height = inner.height.saturating_sub(1) as usize;
    let mut content: Vec<Line<'static>> = Vec::new();
    if content_height > 0 {
        if has_packages {
            let package_region = content_height.saturating_sub(fixed_lines.len());
            let available_rows = package_region.saturating_sub(1);
            let start = scroll.min(total_packages.saturating_sub(1));
            let mut visible_packages: Vec<Line<'static>> = Vec::new();
            let mut used_rows = 0usize;
            let mut end = start;
            if available_rows > 0 {
                while end < total_packages {
                    let block = &package_blocks[end];
                    if used_rows + block.len() > available_rows && end > start {
                        break;
                    }
                    let remaining = available_rows - used_rows;
                    for line in block.iter().take(remaining) {
                        visible_packages
                            .push(Line::from(Span::styled(line.clone(), Style::default())));
                    }
                    used_rows += block.len().min(remaining);
                    end += 1;
                    if used_rows >= available_rows {
                        break;
                    }
                }
            }
            if package_region > 0 {
                content.extend(fixed_lines);
                let indicator = if total_packages == 0 || end == start {
                    format!("Packages 0-0 of {total_packages}")
                } else {
                    format!(
                        "Packages {}-{} of {} (Up/Down or j/k to scroll)",
                        start + 1,
                        end,
                        total_packages
                    )
                };
                content.push(Line::from(Span::styled(indicator, info_style())));
                content.extend(visible_packages);
            } else {
                let max_start = fixed_lines.len().saturating_sub(content_height);
                let start = scroll.min(max_start);
                content.extend(fixed_lines.into_iter().skip(start).take(content_height));
            }
        } else if fixed_lines.len() > content_height {
            let max_start = fixed_lines.len().saturating_sub(content_height);
            let start = scroll.min(max_start);
            content.extend(fixed_lines.into_iter().skip(start).take(content_height));
        } else {
            content.extend(fixed_lines);
        }
        let content_rect = Rect::new(inner.x, inner.y, inner.width, content_height as u16);
        frame.render_widget(Paragraph::new(content), content_rect);
    }

    if inner.height > 0 {
        let button_y = inner.y + inner.height.saturating_sub(1);
        let button_rect = Rect::new(inner.x, button_y, inner.width, 1);
        frame.render_widget(Paragraph::new(button_line(dialog.focused)), button_rect);
    }
}

fn button_line(focused: ConfirmButton) -> Line<'static> {
    let cancel_focused = focused == ConfirmButton::Cancel;
    let cancel_text = if cancel_focused {
        "> Cancel <"
    } else {
        "  Cancel  "
    };
    let confirm_text = if cancel_focused {
        "  Confirm  "
    } else {
        "> Confirm <"
    };
    let cancel_style = if cancel_focused {
        selected_style()
    } else {
        Style::default()
    };
    let confirm_style = if cancel_focused {
        Style::default()
    } else {
        selected_style()
    };
    Line::from(vec![
        Span::raw("Buttons: "),
        Span::styled(cancel_text.to_string(), cancel_style),
        Span::raw("   "),
        Span::styled(confirm_text.to_string(), confirm_style),
    ])
}
