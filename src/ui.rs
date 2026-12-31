//! Terminal rendering and terminal cleanup guard.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

use crate::app::{
    App, ConfirmAction, ConfirmButton, ConfirmDialog, KeyHint, Screen, StatusBanner, StatusKind,
    Tab,
};
use crate::device::DeviceState;
use crate::miui::{PresetCategory, PreviewState};
use crate::optimize::Metric;
use crate::theme::{Theme, theme};

/// Minimum terminal width for normal rendering.
pub const MIN_WIDTH: u16 = 60;
/// Minimum terminal height for normal rendering.
pub const MIN_HEIGHT: u16 = 16;
/// Warning shown instead of the normal UI when the terminal is too small.
pub const TOO_SMALL_HEADING: &str = "Terminal too small";

const HELP_SECTIONS: &[(&str, &[(&str, &str)])] = &[
    (
        "Global",
        &[
            ("Tab / Shift-Tab", "switch tabs (Apps, Optimize, MIUI)"),
            ("?", "open or close this Help overlay"),
            ("s", "open session History of results and errors"),
            ("d", "change device (returns to the picker)"),
            ("q", "quit (blocked while an action is running)"),
            ("Up/Down or k/j", "scroll Help and History overlays"),
            (
                "PageUp / PageDown",
                "page through Help and History overlays",
            ),
        ],
    ),
    (
        "History",
        &[
            ("s", "open session History at newest entry"),
            ("Up/Down or k/j", "scroll the History overlay"),
            ("PageUp / PageDown", "page through History"),
            ("Esc/s/Enter", "close History"),
        ],
    ),
    (
        "Device picker",
        &[
            ("Up/Down or k/j", "select a device"),
            ("Enter", "connect to the selected authorized device"),
            ("R", "refresh the ADB device list"),
        ],
    ),
    (
        "Apps",
        &[
            ("Up/Down or k/j", "select an app"),
            ("/", "edit search query (Enter/Esc finishes)"),
            ("t", "cycle type filter: all, user, system, restorable"),
            ("u", "uninstall a user app or debloat a system app"),
            ("r", "restore a debloated system app"),
            ("R", "refresh the app inventory"),
        ],
    ),
    (
        "Optimize",
        &[
            ("Up/Down or k/j", "select a tweak"),
            ("Enter", "change the selected tweak"),
            ("c", "trim app caches (confirmed)"),
            ("b", "stop background apps (confirmed)"),
            ("x", "reset managed tweaks to defaults (confirmed)"),
            ("R", "refresh storage, RAM, and tweak values"),
        ],
    ),
    (
        "MIUI",
        &[
            (
                "Up/Down or k/j",
                "select MIUI Optimization or a preset category",
            ),
            (
                "Enter",
                "toggle MIUI Optimization or open a category preview",
            ),
            ("Enter in preview", "apply the preset after confirmation"),
            ("R", "refresh MIUI information and app inventory"),
        ],
    ),
    (
        "Confirmation dialogs",
        &[
            ("Left/Right/Tab", "switch between Cancel and Confirm"),
            ("Enter", "activate the focused button (Cancel is default)"),
            ("Up/Down or k/j", "scroll a long dialog or package list"),
            ("Esc", "cancel without changing the device"),
        ],
    ),
];

const HELP_SAFETY: &[&str] = &[
    "Uninstalling a user app removes the app and all its data; this cannot be undone by the app.",
    "Debloating a system app and applying MIUI presets only remove packages for this user; they can be restored later from the Restorable list in Apps. The system image and other users are not affected.",
    "Changing MIUI Optimization may require a reboot and needs USB debugging (Security settings); the app never reboots the phone automatically.",
    "Every device-changing action is confirmed, pinned to the selected device serial, and refuses a second action while one is running.",
];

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
    let theme = theme();
    let area = frame.area();
    let width = area.width.saturating_sub(2).max(1) as usize;
    let lines: Vec<Line<'static>> = adb_missing_text(detail)
        .split('\n')
        .flat_map(|line| wrap_text(line, width))
        .map(Line::from)
        .collect();
    let block = Block::bordered()
        .title(Span::styled(" ADB unavailable ", theme.error))
        .border_style(theme.dialog_border);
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
    if let Some(dialog) = app.confirmation() {
        render_confirm_dialog(frame, area, dialog, app.confirmation_scroll());
    }
    if app.help_open() {
        render_help(frame, area, app);
    } else if app.history_open() {
        render_history(frame, area, app);
    }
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

fn truncate_with_ellipsis(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        return input.to_string();
    }
    if max_chars == 0 {
        return String::new();
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    let (head, _) = char_prefix(input, max_chars - 1);
    format!("{head}…")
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

fn clamp_lines(lines: &mut Vec<Line<'static>>, budget: usize, width: usize, style: Style) {
    if budget == 0 {
        lines.clear();
        return;
    }
    if lines.len() <= budget {
        return;
    }
    lines.truncate(budget);
    if let Some(last) = lines.last_mut() {
        let text: String = last
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        let width = width.max(1);
        let shortened = if text.chars().count() >= width {
            let (head, _) = char_prefix(&text, width.saturating_sub(1));
            format!("{head}…")
        } else {
            format!("{text}…")
        };
        *last = Line::from(Span::styled(shortened, style));
    }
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
// Theme helpers: badges, markers, status, hints
// ---------------------------------------------------------------------------

fn status_badge(kind: StatusKind) -> (&'static str, Style) {
    let theme = theme();
    match kind {
        StatusKind::Success => ("✓ SUCCESS", theme.badge_success),
        StatusKind::Failure => ("✕ FAILURE", theme.badge_failure),
        StatusKind::Info => ("● INFO", theme.badge_info),
    }
}

fn style_status_line(line: &str, kind: StatusKind) -> Line<'static> {
    let theme = theme();
    let (badge, style) = status_badge(kind);
    if let Some(rest) = line.strip_prefix(badge) {
        let mut spans = vec![Span::styled(badge.to_string(), style)];
        if !rest.is_empty() {
            spans.push(Span::styled(rest.to_string(), theme.text));
        }
        Line::from(spans)
    } else {
        Line::from(Span::styled(line.to_string(), theme.text))
    }
}

fn wrapped_status_lines(banner: &StatusBanner, width: usize) -> Vec<String> {
    let (badge, _) = status_badge(banner.kind);
    wrap_text(&format!("{badge} {}", banner.message), width)
}

fn progress_bar(index: usize, total: usize, width: usize) -> String {
    let width = width.max(1);
    let total = total.max(1);
    let filled = ((index.min(total) * width) / total).min(width);
    let mut bar = String::new();
    for _ in 0..filled {
        bar.push('█');
    }
    for _ in filled..width {
        bar.push('░');
    }
    bar
}

fn pack_hint_lines(hints: &[KeyHint], width: usize) -> Vec<Line<'static>> {
    let theme = theme();
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut current_width = 0usize;
    for hint in hints {
        let item_width = hint.key.chars().count() + 2 + hint.description.chars().count();
        let separator_width = if spans.is_empty() { 0 } else { 3 };
        if !spans.is_empty() && current_width + separator_width + item_width > width {
            lines.push(Line::from(std::mem::take(&mut spans)));
            current_width = 0;
        }
        if !spans.is_empty() {
            spans.push(Span::styled(" | ", theme.muted));
            current_width += 3;
        }
        spans.push(Span::styled(hint.key.to_string(), theme.key));
        spans.push(Span::styled(": ".to_string(), theme.muted));
        spans.push(Span::styled(hint.description.to_string(), theme.muted));
        current_width += item_width;
    }
    if !spans.is_empty() {
        lines.push(Line::from(spans));
    }
    if lines.is_empty() {
        lines.push(Line::from(""));
    }
    lines
}

// ---------------------------------------------------------------------------
// Help and History overlays
// ---------------------------------------------------------------------------

fn build_help_lines(width: usize) -> Vec<Line<'static>> {
    let theme = theme();
    let width = width.max(1);
    let mut lines = Vec::new();
    for &(title, entries) in HELP_SECTIONS {
        for line in wrap_text(title, width) {
            lines.push(Line::from(Span::styled(line, theme.accent)));
        }
        for &(key, description) in entries {
            let text = format!("  {key}: {description}");
            for line in wrap_text(&text, width) {
                lines.push(Line::from(Span::styled(line, theme.text)));
            }
        }
    }
    for line in wrap_text("Safety notes", width) {
        lines.push(Line::from(Span::styled(line, theme.warning)));
    }
    for note in HELP_SAFETY {
        let text = format!("  ! {note}");
        for line in wrap_text(&text, width) {
            lines.push(Line::from(Span::styled(line, theme.warning)));
        }
    }
    if lines.is_empty() {
        lines.push(Line::from(""));
    }
    lines
}

/// Number of wrapped Help lines at `width` (used for scroll clamping).
pub(crate) fn help_line_count(width: usize) -> usize {
    build_help_lines(width).len().max(1)
}

fn build_history_lines(history: &[StatusBanner], width: usize) -> Vec<Line<'static>> {
    let theme = theme();
    let width = width.max(1);
    let mut lines = Vec::new();
    if history.is_empty() {
        lines.push(Line::from(Span::styled(
            "No status entries in this session.",
            theme.muted,
        )));
        return lines;
    }
    for (index, banner) in history.iter().enumerate() {
        let (badge, style) = status_badge(banner.kind);
        let full = format!("{badge} {}", banner.message);
        for (line_index, line) in wrap_text(&full, width).into_iter().enumerate() {
            if line_index == 0
                && let Some(rest) = line.strip_prefix(badge)
            {
                let mut spans = vec![Span::styled(badge.to_string(), style)];
                if !rest.is_empty() {
                    spans.push(Span::styled(rest.to_string(), theme.text));
                }
                lines.push(Line::from(spans));
            } else {
                lines.push(Line::from(Span::styled(line, theme.text)));
            }
        }
        if index + 1 < history.len() {
            lines.push(Line::from(""));
        }
    }
    lines
}

/// Number of wrapped History lines at `width` (used for scroll clamping).
pub(crate) fn history_line_count(history: &[StatusBanner], width: usize) -> usize {
    build_history_lines(history, width).len().max(1)
}

fn overlay_content_height(area: Rect) -> usize {
    area.height.saturating_sub(3).max(1) as usize
}

fn render_help(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let theme = theme();
    let width = area.width.saturating_sub(2).max(1) as usize;
    let lines = build_help_lines(width);
    let content_height = overlay_content_height(area);
    let start = app
        .help_scroll()
        .min(lines.len().saturating_sub(content_height));
    let end = (start + content_height).min(lines.len());
    render_overlay(
        frame,
        area,
        &format!(" Help [{}-{} of {}] ", start + 1, end, lines.len()),
        &lines[start..end],
        "↑↓ scroll · PgUp/PgDn page · Esc/?/Enter close · q quit",
        &theme,
    );
}

fn render_history(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let theme = theme();
    let width = area.width.saturating_sub(2).max(1) as usize;
    let lines = build_history_lines(app.history(), width);
    let content_height = overlay_content_height(area);
    let start = app
        .history_scroll()
        .min(lines.len().saturating_sub(content_height));
    let end = (start + content_height).min(lines.len());
    render_overlay(
        frame,
        area,
        &format!(
            " History [{} entries · lines {}-{} of {}] ",
            app.history().len(),
            if lines.is_empty() { 0 } else { start + 1 },
            end,
            lines.len()
        ),
        &lines[start..end],
        "↑↓ scroll · PgUp/PgDn page · Esc/s/Enter close · q quit",
        &theme,
    );
}

fn render_overlay(
    frame: &mut Frame<'_>,
    area: Rect,
    title: &str,
    content: &[Line<'static>],
    hint: &str,
    theme: &Theme,
) {
    frame.render_widget(Clear, area);
    let block = Block::bordered()
        .title(Span::styled(title.to_string(), theme.title))
        .border_style(theme.dialog_border);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 {
        return;
    }
    let content_height = inner.height.saturating_sub(1) as usize;
    if content_height > 0 {
        let rect = Rect::new(inner.x, inner.y, inner.width, content_height as u16);
        frame.render_widget(Paragraph::new(content.to_vec()), rect);
    }
    let hint_rect = Rect::new(
        inner.x,
        inner.y + inner.height.saturating_sub(1),
        inner.width,
        1,
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(hint.to_string(), theme.muted))),
        hint_rect,
    );
}

// ---------------------------------------------------------------------------
// Shared chrome: top bar, tabs, footer, panel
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

fn footer_content(app: &App, width: usize, viewport_height: u16) -> FooterContent {
    let theme = theme();
    let width = width.max(1);
    let mut status = Vec::new();
    if let Some(banner) = app.status() {
        let full = wrapped_status_lines(banner, width);
        let compact_limit = if viewport_height < 20 { 1 } else { 2 };
        if full.len() <= compact_limit {
            status.extend(full.iter().map(|line| style_status_line(line, banner.kind)));
        } else if compact_limit == 1 {
            let suffix = "  … s: History";
            let suffix_len = suffix.chars().count();
            let available = width.saturating_sub(suffix_len).max(1);
            let first = truncate_with_ellipsis(&full[0], available);
            let mut line = style_status_line(&first, banner.kind);
            line.spans
                .push(Span::styled(suffix.to_string(), theme.info));
            status.push(line);
        } else {
            for line in full.iter().take(compact_limit - 1) {
                status.push(style_status_line(line, banner.kind));
            }
            status.push(Line::from(Span::styled(
                "… full text in s: History".to_string(),
                theme.info,
            )));
        }
    }

    let mut busy = Vec::new();
    if app.is_busy() {
        let spinner = app.busy_spinner().unwrap_or("⠋");
        if let Some(progress) = app.busy_progress() {
            let bar = progress_bar(progress.index, progress.total, 10);
            let text = format!(
                "{spinner} Preset {} {bar} {}/{} · current {}",
                progress.category.label(),
                progress.index,
                progress.total,
                progress.package
            );
            busy.extend(
                wrap_text(&text, width)
                    .into_iter()
                    .map(|line| Line::from(Span::styled(line, theme.info))),
            );
        } else if let Some(text) = app.busy_text() {
            let full = format!("{spinner} Busy: {text}");
            busy.extend(
                wrap_text(&full, width)
                    .into_iter()
                    .map(|line| Line::from(Span::styled(line, theme.info))),
            );
        }
    }

    let hints = pack_hint_lines(&app.key_hints(), width);
    FooterContent {
        status,
        busy,
        hints,
    }
}

struct ShellLayout {
    top: Rect,
    tabs: Option<Rect>,
    panel: Rect,
    status: Rect,
    busy: Rect,
    hints: Rect,
}

fn shell_layout(area: Rect, footer: &FooterContent, with_tabs: bool) -> ShellLayout {
    let (status_h, busy_h, hints_h) = footer.heights();
    let tabs_h = if with_tabs { 1 } else { 0 };
    let footer_h = status_h + busy_h + hints_h;
    let panel_h = area.height.saturating_sub(1 + tabs_h + footer_h).max(3);
    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(tabs_h),
        Constraint::Length(panel_h),
        Constraint::Length(status_h),
        Constraint::Length(busy_h),
        Constraint::Length(hints_h),
    ])
    .split(area);
    ShellLayout {
        top: chunks[0],
        tabs: if with_tabs { Some(chunks[1]) } else { None },
        panel: chunks[2],
        status: chunks[3],
        busy: chunks[4],
        hints: chunks[5],
    }
}

fn render_footer(frame: &mut Frame<'_>, layout: &ShellLayout, footer: FooterContent) {
    if !footer.status.is_empty() {
        frame.render_widget(Paragraph::new(footer.status), layout.status);
    }
    if !footer.busy.is_empty() {
        frame.render_widget(Paragraph::new(footer.busy), layout.busy);
    }
    frame.render_widget(Paragraph::new(footer.hints), layout.hints);
}

fn render_top_bar(frame: &mut Frame<'_>, rect: Rect, app: &App, active: &str) {
    let theme = theme();
    let width = rect.width as usize;
    let view = format!(" {active} ");
    let view_len = view.chars().count();
    let device = app.selected_device();
    let serial_len = device.map(|d| d.serial.chars().count());
    let min_rest = match serial_len {
        Some(serial_len) => 1 + 3 + serial_len + 1 + view_len,
        None => 1 + view_len,
    };
    let title_full = " Android Maintenance ";
    let title_budget = width.saturating_sub(min_rest);
    let title = if title_budget >= title_full.chars().count() {
        title_full.to_string()
    } else if title_budget >= 4 {
        let trimmed = title_full.trim();
        format!(
            " {} ",
            truncate_with_ellipsis(trimmed, title_budget.saturating_sub(2).max(1))
        )
    } else {
        String::new()
    };

    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut used = 0usize;
    if !title.is_empty() {
        used += title.chars().count();
        spans.push(Span::styled(title, theme.accent));
        spans.push(Span::styled("│".to_string(), theme.muted));
        used += 1;
    }

    if let Some(device) = device {
        spans.push(Span::raw(" "));
        spans.push(Span::styled("●".to_string(), theme.success));
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            device.serial.clone(),
            theme.text.add_modifier(Modifier::BOLD),
        ));
        used += 3 + device.serial.chars().count();
        let reserve = view_len + 1;
        if let Some(model) = &device.model {
            let text = format!(" ({model})");
            let len = text.chars().count();
            if used + len + reserve <= width {
                spans.push(Span::styled(text, theme.muted));
                used += len;
            }
        }
        if let Some(rom) = app.rom_info().filter(|rom| rom.is_xiaomi()) {
            let text = format!("{} {} · {}", rom.label(), rom.version, rom.region);
            let prefix = " │ ";
            let available = width.saturating_sub(used + reserve + prefix.chars().count());
            if available >= 4 {
                let shown = truncate_with_ellipsis(&text, available);
                spans.push(Span::styled(prefix.to_string(), theme.muted));
                used += prefix.chars().count();
                let shown_len = shown.chars().count();
                spans.push(Span::styled(shown, theme.warning));
                used += shown_len;
            }
        }
        if used + reserve <= width {
            spans.push(Span::raw(" ".repeat(width - used - view_len)));
        }
        spans.push(Span::styled(view, theme.info));
    } else {
        if used + 1 + view_len <= width {
            spans.push(Span::raw(" ".repeat(width - used - view_len)));
        }
        spans.push(Span::styled(view, theme.info));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), rect);
}

fn render_tab_bar(frame: &mut Frame<'_>, rect: Rect, app: &App) {
    let theme = theme();
    let active = app.active_tab();
    let mut spans: Vec<Span<'static>> = Vec::new();
    for tab in app.available_tabs() {
        let selected = active == Some(tab);
        let text = if selected {
            format!(" ▸ {} ", tab.label())
        } else {
            format!("   {}  ", tab.label())
        };
        let style = if selected {
            theme.selection
        } else {
            theme.muted
        };
        spans.push(Span::styled(text, style));
        spans.push(Span::raw(" "));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), rect);
}

fn render_panel(
    frame: &mut Frame<'_>,
    rect: Rect,
    title: &str,
    focused: bool,
    body: impl FnOnce(&mut Frame<'_>, Rect, &App),
    app: &App,
) {
    let theme = theme();
    let block = Block::bordered()
        .title(Span::styled(format!(" {title} "), theme.title))
        .border_style(if focused {
            theme.border_focus
        } else {
            theme.border
        });
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.height > 0 {
        body(frame, inner, app);
    }
}

fn render_shell(
    frame: &mut Frame<'_>,
    app: &App,
    title: &str,
    body: impl FnOnce(&mut Frame<'_>, Rect, &App),
) {
    let area = frame.area();
    let footer = footer_content(app, area.width as usize, area.height);
    let layout = shell_layout(area, &footer, true);
    let active_label = app.active_tab().map(Tab::label).unwrap_or("Device picker");
    render_top_bar(frame, layout.top, app, active_label);
    if let Some(tabs) = layout.tabs {
        render_tab_bar(frame, tabs, app);
    }
    let focused = app.confirmation().is_none() && !app.help_open() && !app.history_open();
    render_panel(frame, layout.panel, title, focused, body, app);
    render_footer(frame, &layout, footer);
}

fn render_too_small(frame: &mut Frame<'_>, area: Rect) {
    let theme = theme();
    let message = format!(
        "{TOO_SMALL_HEADING}\nMinimum size: {MIN_WIDTH}x{MIN_HEIGHT} (current: {}x{})\nResize the terminal to continue.",
        area.width, area.height
    );
    let width = area.width.min(60);
    let inner_width = width.saturating_sub(2).max(1) as usize;
    let lines: Vec<Line<'static>> = message
        .split('\n')
        .flat_map(|line| wrap_text(line, inner_width))
        .map(|line| Line::from(Span::styled(line, theme.warning)))
        .collect();
    let height = (lines.len() as u16).saturating_add(2).min(area.height);
    if area.width < 4 || area.height < 3 || height < 3 {
        let rect = centered_rect(area, width, (lines.len() as u16).min(area.height));
        frame.render_widget(Paragraph::new(lines), rect);
        return;
    }
    let rect = centered_rect(area, width, height);
    frame.render_widget(Clear, area);
    let block = Block::bordered()
        .title(Span::styled(format!(" {TOO_SMALL_HEADING} "), theme.title))
        .border_style(theme.dialog_border);
    frame.render_widget(Paragraph::new(lines).block(block), rect);
}

fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    let x = area.x + (area.width - width) / 2;
    let y = area.y + (area.height - height) / 2;
    Rect::new(x, y, width, height)
}

// ---------------------------------------------------------------------------
// Device picker
// ---------------------------------------------------------------------------

fn render_picker(frame: &mut Frame<'_>, app: &App) {
    let area = frame.area();
    let footer = footer_content(app, area.width as usize, area.height);
    let layout = shell_layout(area, &footer, false);
    render_top_bar(frame, layout.top, app, "Device picker");
    let focused = app.confirmation().is_none() && !app.help_open() && !app.history_open();
    render_panel(
        frame,
        layout.panel,
        "Devices",
        focused,
        render_picker_body,
        app,
    );
    render_footer(frame, &layout, footer);
}

fn device_state_badge(state: &DeviceState) -> (&'static str, Style) {
    let theme = theme();
    match state {
        DeviceState::Device => ("●", theme.badge_success),
        DeviceState::Unauthorized => ("!", theme.badge_system),
        DeviceState::Offline => ("!", theme.badge_failure),
        DeviceState::NoPermissions => ("✕", theme.badge_failure),
        DeviceState::Unknown(_) => ("?", theme.muted),
    }
}

fn render_picker_body(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let theme = theme();
    let width = area.width as usize;
    let height = area.height as usize;
    let mut error_lines = app
        .picker_error()
        .map(|error| styled_lines(&format!("! Error: {error}"), width, theme.error))
        .unwrap_or_default();
    let error_present = !error_lines.is_empty();
    let retry_lines: Vec<Line<'static>> = if error_present {
        vec![Line::from(Span::styled(
            "Press R to refresh devices.".to_string(),
            theme.info,
        ))]
    } else {
        Vec::new()
    };
    let devices = app.picker_devices();
    let mut guidance: Vec<Line<'static>> = app
        .picker_guidance()
        .map(|text| styled_lines(&format!("! Guidance: {text}"), width, theme.warning))
        .unwrap_or_default();

    let reserve = usize::from(!devices.is_empty());
    let usable = height
        .saturating_sub(reserve)
        .saturating_sub(retry_lines.len());
    let mut error_budget = error_lines.len();
    let mut guidance_budget = guidance.len();
    if error_budget + guidance_budget > usable {
        let min_error = usize::from(error_budget > 0);
        let min_guidance = usize::from(guidance_budget > 0);
        if usable >= min_error + min_guidance {
            let extra = usable - min_error - min_guidance;
            let error_extra = error_lines.len().saturating_sub(min_error).min(extra);
            error_budget = min_error + error_extra;
            let extra_left = extra - error_extra;
            guidance_budget = guidance.len().min(min_guidance + extra_left);
        } else if usable == 1 && error_budget > 0 {
            error_budget = 1;
            guidance_budget = 0;
        } else if usable == 1 {
            guidance_budget = guidance.len().min(1);
        } else {
            error_budget = 0;
            guidance_budget = 0;
        }
    }
    clamp_lines(&mut error_lines, error_budget, width, theme.error);
    clamp_lines(&mut guidance, guidance_budget, width, theme.warning);

    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.extend(error_lines);
    lines.extend(retry_lines);

    if devices.is_empty() {
        if !error_present {
            if app.is_busy() {
                let spinner = app.busy_spinner().unwrap_or("⠋");
                let label = app.busy_text().unwrap_or("loading devices");
                lines.extend(styled_lines(
                    &format!("{spinner} Loading devices — {label}"),
                    width,
                    theme.info,
                ));
            } else if let Some(text) = app.picker_empty_text() {
                lines.extend(styled_lines(text, width, theme.text));
                lines.push(Line::from(Span::styled(
                    "Press R to refresh devices.".to_string(),
                    theme.info,
                )));
            }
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
            let marker = if selected { "▸ " } else { "  " };
            let (glyph, badge_style) = device_state_badge(&device.state);
            let model = device.model.as_deref().unwrap_or("unknown");
            if selected {
                let text = format!(
                    "{marker}{} {glyph} {}  model: {model}",
                    device.serial,
                    device.state.label()
                );
                lines.push(Line::from(Span::styled(text, theme.selection)));
            } else {
                let base = if device.is_selectable() {
                    theme.text
                } else {
                    theme.muted
                };
                lines.push(Line::from(vec![
                    Span::styled(marker.to_string(), base),
                    Span::styled(device.serial.clone(), base),
                    Span::raw(" "),
                    Span::styled(glyph.to_string(), badge_style),
                    Span::styled(format!(" {}", device.state.label()), base),
                    Span::styled(format!("  model: {model}"), theme.muted),
                ]));
            }
        }
    }

    lines.extend(guidance);
    frame.render_widget(Paragraph::new(lines), area);
}

// ---------------------------------------------------------------------------
// Apps
// ---------------------------------------------------------------------------

fn app_kind_style(kind: crate::apps::AppKind) -> Style {
    let theme = theme();
    match kind {
        crate::apps::AppKind::User => theme.badge_user,
        crate::apps::AppKind::System => theme.badge_system,
        crate::apps::AppKind::Restorable => theme.badge_restorable,
    }
}

fn render_apps_body(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let theme = theme();
    let width = area.width as usize;
    let height = area.height as usize;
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
        theme.warning
    } else {
        theme.accent
    };
    let mut header: Vec<Line<'static>> = vec![Line::from(Span::styled(filter_text, filter_style))];
    if app.apps_editing_search() {
        header.push(Line::from(Span::styled(
            "Editing search query (Enter/Esc finishes, Backspace deletes).".to_string(),
            theme.info,
        )));
    }

    let mut error_lines = app
        .apps_error()
        .map(|error| styled_lines(&format!("! Error: {error}"), width, theme.error))
        .unwrap_or_default();
    let mut retry_lines: Vec<Line<'static>> = if app.apps_error().is_some() {
        vec![Line::from(Span::styled(
            "Press R to retry loading the app inventory.".to_string(),
            theme.info,
        ))]
    } else {
        Vec::new()
    };
    let has_rows = matches!(
        result,
        crate::apps::FilterResult::Matches { apps, .. } if !apps.is_empty()
    );
    let reserve = usize::from(has_rows);
    let available = height.saturating_sub(reserve);
    if header.len() > 1 && header.len() + error_lines.len() + retry_lines.len() > available {
        header.truncate(1);
    }
    let mut error_budget = error_lines.len();
    if header.len() + error_lines.len() + retry_lines.len() > available {
        if header.len() > available {
            header.truncate(available);
        }
        let remaining = available.saturating_sub(header.len());
        if error_lines.is_empty() {
            retry_lines.truncate(remaining);
            error_budget = 0;
        } else if remaining == 0 {
            error_budget = 0;
            retry_lines.clear();
        } else if remaining == 1 {
            error_budget = 1;
            retry_lines.clear();
        } else {
            retry_lines.truncate(retry_lines.len().min(1));
            error_budget = remaining.saturating_sub(retry_lines.len()).max(1);
        }
    }
    clamp_lines(&mut error_lines, error_budget, width, theme.error);

    let mut lines = header;
    lines.extend(error_lines);
    lines.extend(retry_lines);

    match result {
        crate::apps::FilterResult::EmptyInventory => {
            if app.apps_error().is_none() {
                if app.apps_inventory().is_none() {
                    let spinner = app.busy_spinner().unwrap_or("⠋");
                    lines.push(Line::from(Span::styled(
                        format!("{spinner} Loading app inventory..."),
                        theme.info,
                    )));
                } else {
                    lines.extend(styled_lines(
                        "Inventory is empty: the device reported no packages for this user.",
                        width,
                        theme.muted,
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
                theme.info,
            ));
        }
        crate::apps::FilterResult::Matches { apps, .. } => {
            let remaining = height.saturating_sub(lines.len()).max(1);
            let range = visible_window(apps.len(), app.apps_selection(), remaining);
            for (index, entry) in apps.iter().enumerate().skip(range.start).take(range.len()) {
                let selected = index == app.apps_selection();
                let marker = if selected { "▸ " } else { "  " };
                if selected {
                    let text = format!("{marker}{} [{}]", entry.package, entry.kind.label());
                    lines.push(Line::from(Span::styled(text, theme.selection)));
                } else {
                    lines.push(Line::from(vec![
                        Span::styled(marker.to_string(), theme.text),
                        Span::styled(entry.package.clone(), theme.text),
                        Span::raw(" "),
                        Span::styled(
                            format!("[{}]", entry.kind.label()),
                            app_kind_style(entry.kind),
                        ),
                    ]));
                }
            }
        }
    }
    frame.render_widget(Paragraph::new(lines), area);
}

// ---------------------------------------------------------------------------
// Optimize
// ---------------------------------------------------------------------------

fn render_optimize_body(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let theme = theme();
    let width = area.width as usize;
    let height = area.height as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(Span::styled(
        "Storage and RAM overview:".to_string(),
        theme.accent,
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
                    lines.extend(styled_lines(&text, width, theme.text));
                }
                Metric::Unavailable(error) => {
                    lines.extend(styled_lines(
                        &format!("! Storage: unavailable - {error}"),
                        width,
                        theme.error,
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
                    lines.extend(styled_lines(&text, width, theme.text));
                }
                Metric::Unavailable(error) => {
                    lines.extend(styled_lines(
                        &format!("! RAM: unavailable - {error}"),
                        width,
                        theme.error,
                    ));
                }
            }
        }
        None => {
            if app.optimize_error().is_none() {
                if app.is_busy() {
                    let spinner = app.busy_spinner().unwrap_or("⠋");
                    lines.push(Line::from(Span::styled(
                        format!("{spinner} Loading storage and RAM overview..."),
                        theme.info,
                    )));
                } else {
                    lines.push(Line::from(Span::styled(
                        "Storage and RAM overview not loaded.".to_string(),
                        theme.muted,
                    )));
                }
            }
        }
    }
    if let Some(error) = app.optimize_error() {
        lines.extend(styled_lines(
            &format!("! Error: {error}"),
            width,
            theme.error,
        ));
        lines.push(Line::from(Span::styled(
            "Press R to refresh.".to_string(),
            theme.info,
        )));
    }

    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Tweaks:".to_string(),
        theme.accent,
    )));
    let mut tweak_ranges: Vec<(usize, usize)> = Vec::new();
    match app.optimize_tweaks() {
        Some(tweaks) => {
            for (index, kind) in crate::optimize::TweakKind::ALL.into_iter().enumerate() {
                let selected = index == app.optimize_selection();
                let marker = if selected { "▸ " } else { "  " };
                let (value_text, unavailable) = match tweaks.get(kind) {
                    Metric::Available(value) => (value.display(), false),
                    Metric::Unavailable(error) => {
                        (format!("unavailable - {error} [not editable]"), true)
                    }
                };
                let prefix = if unavailable && !selected { "! " } else { "" };
                let text = format!(
                    "{prefix}{marker}{} ({}): {value_text}",
                    kind.label(),
                    kind.key()
                );
                let style = if selected {
                    theme.selection
                } else if unavailable {
                    theme.error
                } else {
                    theme.text
                };
                let range_start = lines.len();
                lines.extend(styled_lines(&text, width, style));
                tweak_ranges.push((range_start, lines.len()));
            }
        }
        None => {
            if app.optimize_error().is_none() {
                let text = if app.is_busy() {
                    let spinner = app.busy_spinner().unwrap_or("⠋");
                    format!("{spinner} Loading tweaks...")
                } else {
                    "Tweaks not loaded.".to_string()
                };
                lines.push(Line::from(Span::styled(text, theme.muted)));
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

fn preview_state_style(state: PreviewState) -> Style {
    let theme = theme();
    match state {
        PreviewState::WillDebloat => theme.badge_will,
        PreviewState::AlreadyDebloated => theme.badge_already,
        PreviewState::NotOnDevice => theme.badge_not_present,
    }
}

fn render_miui_body(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let theme = theme();
    let width = area.width as usize;
    let height = area.height as usize;
    let mut base: Vec<Line<'static>> = Vec::new();

    if let Some(rom) = app.rom_info() {
        base.push(Line::from(Span::styled(
            format!(
                "ROM: {} {} | Region: {}",
                rom.label(),
                rom.version,
                rom.region
            ),
            theme.accent,
        )));
    }
    if let Some(notice) = app.miui_notice() {
        base.extend(styled_lines(notice, width, theme.info));
    }
    if app.miui_optimization().is_none() && app.is_busy() && app.miui_actions_enabled() {
        let spinner = app.busy_spinner().unwrap_or("⠋");
        base.push(Line::from(Span::styled(
            format!("{spinner} Loading MIUI information..."),
            theme.info,
        )));
    }

    let mut error_lines: Vec<Line<'static>> = Vec::new();
    if let Some(error) = app.rom_error() {
        error_lines.extend(styled_lines(
            &format!("! MIUI information unavailable: {error}"),
            width,
            theme.error,
        ));
    }
    if let Some(error) = app.miui_error() {
        error_lines.extend(styled_lines(
            &format!("! Error: {error}"),
            width,
            theme.error,
        ));
    }
    let mut retry_lines: Vec<Line<'static>> =
        if app.miui_error().is_some() && app.miui_actions_enabled() {
            vec![Line::from(Span::styled(
                "Press R to retry refreshing MIUI information.".to_string(),
                theme.info,
            ))]
        } else {
            Vec::new()
        };

    let available = height.saturating_sub(1);
    if base.len() > available {
        base.truncate(available);
    }
    let remaining = available.saturating_sub(base.len());
    if error_lines.is_empty() {
        retry_lines.clear();
    } else if remaining == 0 {
        error_lines.clear();
        retry_lines.clear();
    } else if remaining == 1 {
        retry_lines.clear();
        clamp_lines(&mut error_lines, 1, width, theme.error);
    } else {
        retry_lines.truncate(retry_lines.len().min(1));
        let error_budget = remaining.saturating_sub(retry_lines.len()).max(1);
        clamp_lines(&mut error_lines, error_budget, width, theme.error);
    }
    let mut lines = base;
    lines.extend(error_lines);
    lines.extend(retry_lines);

    let read_only = app.miui_read_only();
    let optimization_unavailable =
        !read_only && matches!(app.miui_optimization(), Some(Metric::Unavailable(_)));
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
    rows.push((optimization_text, optimization_unavailable, read_only));

    for preview in app.miui_category_previews() {
        let mut text = format!(
            "{} - {} present, {} to debloat",
            preview.category.label(),
            preview.present_count(),
            preview.to_debloat_count()
        );
        if read_only {
            text.push_str(" [disabled on HyperOS]");
        }
        rows.push((text, false, read_only));
    }

    let remaining = height.saturating_sub(lines.len()).max(1);
    let range = visible_window(rows.len(), app.miui_selection(), remaining);
    for (index, (text, unavailable, disabled)) in rows
        .into_iter()
        .enumerate()
        .skip(range.start)
        .take(range.len())
    {
        let selected = index == app.miui_selection();
        let marker = if selected { "▸ " } else { "  " };
        let prefix = if unavailable && !selected { "! " } else { "" };
        let style = if selected {
            theme.selection
        } else if unavailable {
            theme.error
        } else if disabled {
            theme.muted
        } else {
            theme.text
        };
        lines.push(Line::from(Span::styled(
            format!("{prefix}{marker}{text}"),
            style,
        )));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

fn render_miui_preview_body(frame: &mut Frame<'_>, area: Rect, app: &App) {
    let theme = theme();
    let width = area.width as usize;
    let height = area.height as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();

    let Some(preview) = app.miui_preview() else {
        lines.push(Line::from(Span::styled(
            "No preset category is open.".to_string(),
            theme.muted,
        )));
        frame.render_widget(Paragraph::new(lines), area);
        return;
    };

    lines.push(Line::from(Span::styled(
        format!("Category: {}", preview.category.label()),
        theme.accent,
    )));
    lines.push(Line::from(Span::styled(
        format!(
            "Present: {} | Will debloat: {} | Already debloated: {}",
            preview.present_count(),
            preview.to_debloat_count(),
            preview.already_debloated_count()
        ),
        theme.text,
    )));
    let mut notice_lines = app
        .miui_notice()
        .map(|notice| styled_lines(notice, width, theme.info))
        .unwrap_or_default();
    let mut error_lines = app
        .miui_error()
        .map(|error| styled_lines(&format!("! Error: {error}"), width, theme.error))
        .unwrap_or_default();

    let apply_line = if app.miui_apply_available() {
        Line::from(Span::styled(
            format!(
                "Apply available: press Enter to review and confirm debloating {} package(s).",
                preview.to_debloat_count()
            ),
            theme.success,
        ))
    } else if app.miui_read_only() {
        Line::from(Span::styled(
            "Apply disabled: HyperOS panel is read-only.".to_string(),
            theme.info,
        ))
    } else {
        Line::from(Span::styled(
            "Apply unavailable: nothing to debloat in this category on this device.".to_string(),
            theme.info,
        ))
    };

    // Reserve a row for the selected preview entry before allocating space to
    // notices and errors so long error text can never hide the selection.
    let row_reserve = usize::from(!preview.rows.is_empty());
    let mut extra_budget = height.saturating_sub(lines.len() + 1 + row_reserve);
    if error_lines.len() + notice_lines.len() > extra_budget {
        let error_budget = error_lines.len().min(extra_budget);
        clamp_lines(&mut error_lines, error_budget, width, theme.error);
        extra_budget = extra_budget.saturating_sub(error_lines.len());
        let notice_budget = notice_lines.len().min(extra_budget);
        clamp_lines(&mut notice_lines, notice_budget, width, theme.info);
    }

    lines.extend(notice_lines);
    lines.extend(error_lines);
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
        let marker = if selected { "▸ " } else { "  " };
        let text = format!(
            "{marker}{} ({}) - {}",
            row.package,
            row.label,
            row.state.label()
        );
        let style = if selected {
            theme.selection
        } else {
            preview_state_style(row.state)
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

/// Maximum scroll offset for a non-package confirmation dialog at the given viewport.
pub(crate) fn confirm_scroll_max(
    dialog: &ConfirmDialog,
    viewport_width: u16,
    viewport_height: u16,
) -> usize {
    if !dialog.packages.is_empty() {
        return dialog.packages.len().saturating_sub(1);
    }
    let area_width = viewport_width.max(1);
    let area_height = viewport_height.max(1);
    let inner_width = area_width.saturating_sub(6).clamp(1, 92);
    let content_width = inner_width.saturating_sub(2).max(1) as usize;
    let mut fixed_count = 0usize;
    fixed_count += labeled_lines(
        "Action",
        &action_label(&dialog.action),
        content_width,
        Style::default(),
    )
    .len();
    fixed_count += labeled_lines(
        "Device",
        &dialog.device_serial,
        content_width,
        Style::default(),
    )
    .len();
    fixed_count += labeled_lines("Target", &dialog.target, content_width, Style::default()).len();
    fixed_count += labeled_lines(
        "Consequence",
        &dialog.consequence,
        content_width,
        Style::default(),
    )
    .len();
    if dialog.irreversible {
        fixed_count += 1;
    }
    let desired_height = (fixed_count as u16).saturating_add(3);
    let dialog_height = desired_height.min(area_height).max(4);
    let content_height = dialog_height.saturating_sub(3) as usize;
    fixed_count.saturating_sub(content_height)
}

fn package_label(category: PresetCategory, package: &str) -> Option<&'static str> {
    category
        .entries()
        .iter()
        .find(|entry| entry.package == package)
        .map(|entry| entry.label)
}

fn render_confirm_dialog(frame: &mut Frame<'_>, area: Rect, dialog: &ConfirmDialog, scroll: usize) {
    let theme = theme();
    let inner_width = area.width.saturating_sub(6).clamp(1, 92);
    let content_width = inner_width.saturating_sub(2).max(1) as usize;
    let action_lines = labeled_lines(
        "Action",
        &action_label(&dialog.action),
        content_width,
        theme.text,
    );
    let device_lines = labeled_lines("Device", &dialog.device_serial, content_width, theme.text);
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
        labeled_lines("Target", &summary, content_width, theme.text)
    } else {
        labeled_lines("Target", &dialog.target, content_width, theme.text)
    };
    let consequence_lines = labeled_lines(
        "Consequence",
        &dialog.consequence,
        content_width,
        theme.text,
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
            theme.error,
        ));
    }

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
        .title(Span::styled(format!(" {} ", dialog.title), theme.title))
        .border_style(theme.dialog_border);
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
                        visible_packages.push(Line::from(Span::styled(line.clone(), theme.text)));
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
                content.push(Line::from(Span::styled(indicator, theme.info)));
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
    let theme = theme();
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
        theme.selection
    } else {
        theme.text
    };
    let confirm_style = if cancel_focused {
        theme.text
    } else {
        theme.selection
    };
    Line::from(vec![
        Span::styled("Buttons: ", theme.muted),
        Span::styled(cancel_text.to_string(), cancel_style),
        Span::raw("   "),
        Span::styled(confirm_text.to_string(), confirm_style),
    ])
}
