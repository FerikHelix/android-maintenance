//! Application controller and flows.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use crate::adb::{AdbError, AdbRunner};
use crate::apps::{self, AppEntry, AppFilter, AppInventory, FilterResult, TypeFilter};
use crate::device::{self, Device};
use crate::miui::{
    self, CategoryPreview, OptimizationValue, PresetApplyReport, PresetCategory, PresetOutcome,
    PresetProgress, RomInfo,
};
use crate::optimize::{
    self, AnimationScale, DeviceStats, Metric, ResetTweaksReport, TweakKind, TweakValue, Tweaks,
};

/// Notice shown on the read-only HyperOS MIUI panel.
pub const HYPEROS_READ_ONLY_NOTICE: &str =
    "MIUI-only actions are unavailable on HyperOS; this panel is read-only.";

/// Animated busy spinner frames.
pub const SPINNER_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
/// Maximum number of status entries kept for the session.
pub const HISTORY_LIMIT: usize = 200;

/// Terminal-independent key events consumed by [`App::handle_key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Esc,
    Backspace,
    Char(char),
    Tab,
    BackTab,
    PageUp,
    PageDown,
}

/// Top-level screens of the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Picker,
    Apps,
    Optimize,
    Miui,
    MiuiPreview,
}

/// Tabs available in the device-aware shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Apps,
    Optimize,
    Miui,
}

impl Tab {
    /// User-facing label of the tab.
    pub fn label(self) -> &'static str {
        match self {
            Self::Apps => "Apps",
            Self::Optimize => "Optimize",
            Self::Miui => "MIUI",
        }
    }

    /// Screen displayed when this tab is active.
    pub fn screen(self) -> Screen {
        match self {
            Self::Apps => Screen::Apps,
            Self::Optimize => Screen::Optimize,
            Self::Miui => Screen::Miui,
        }
    }
}

/// Severity of the last status banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Success,
    Failure,
    Info,
}

/// Result or error banner shown after actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusBanner {
    pub kind: StatusKind,
    pub message: String,
}

impl StatusBanner {
    pub fn success(message: impl Into<String>) -> Self {
        Self {
            kind: StatusKind::Success,
            message: message.into(),
        }
    }

    pub fn failure(message: impl Into<String>) -> Self {
        Self {
            kind: StatusKind::Failure,
            message: message.into(),
        }
    }

    pub fn info(message: impl Into<String>) -> Self {
        Self {
            kind: StatusKind::Info,
            message: message.into(),
        }
    }
}

/// The focused button in a confirmation dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmButton {
    Cancel,
    Confirm,
}

/// New value desired for a tweak change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TweakTarget {
    AnimationScale(AnimationScale),
    Toggle(bool),
}

impl TweakTarget {
    /// User-facing value label.
    pub fn display(self) -> String {
        match self {
            Self::AnimationScale(scale) => scale.label().to_string(),
            Self::Toggle(true) => "on".to_string(),
            Self::Toggle(false) => "off".to_string(),
        }
    }
}

/// The device-mutating action awaiting confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmAction {
    UninstallUserApp {
        package: String,
    },
    DebloatSystemApp {
        package: String,
    },
    RestoreSystemApp {
        package: String,
    },
    TrimCaches,
    StopBackgroundApps,
    ChangeTweak {
        kind: TweakKind,
        target: TweakTarget,
    },
    ResetTweaks,
    ToggleMiuiOptimization {
        value: OptimizationValue,
    },
    ApplyPreset {
        category: PresetCategory,
        packages: Vec<String>,
    },
}

/// Confirmation dialog state. Cancel is focused by default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmDialog {
    pub action: ConfirmAction,
    pub title: String,
    pub device_serial: String,
    pub target: String,
    pub consequence: String,
    pub irreversible: bool,
    /// Packages that will be debloated for preset apply; empty otherwise.
    pub packages: Vec<String>,
    pub focused: ConfirmButton,
}

impl ConfirmDialog {
    fn toggle_focus(&mut self) {
        self.focused = match self.focused {
            ConfirmButton::Cancel => ConfirmButton::Confirm,
            ConfirmButton::Confirm => ConfirmButton::Cancel,
        };
    }
}

/// The currently selected device and its resolved Android user id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedDevice {
    pub serial: String,
    pub model: Option<String>,
    pub user_id: u32,
}

/// One key hint for the current screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyHint {
    pub key: &'static str,
    pub description: &'static str,
}

#[derive(Debug, Clone)]
struct LoadedDevice {
    model: Option<String>,
    user_id: u32,
    rom_info: Option<RomInfo>,
    rom_error: Option<String>,
}

#[derive(Debug)]
struct OptimizeData {
    stats: DeviceStats,
    tweaks: Tweaks,
    error: Option<String>,
}

#[derive(Debug)]
struct MiuiData {
    optimization: Metric<OptimizationValue>,
    inventory: Result<AppInventory, AdbError>,
}

enum AppMutationOutcome {
    Failed(AdbError),
    Succeeded {
        refresh: Result<AppInventory, AdbError>,
    },
}

enum TrimCachesOutcome {
    Failed(AdbError),
    Succeeded {
        stats: Result<DeviceStats, AdbError>,
    },
}

enum WorkerMessage {
    Progress(PresetProgress),
    Done(WorkerOutcome),
}

enum WorkerOutcome {
    Devices {
        result: Result<Vec<Device>, AdbError>,
        clear_stale_failure: bool,
    },
    DeviceLoaded {
        serial: String,
        result: Result<LoadedDevice, AdbError>,
    },
    AppsRefreshed(Result<AppInventory, AdbError>),
    AppMutation {
        success_message: String,
        failure_context: String,
        outcome: AppMutationOutcome,
    },
    OptimizeRefreshed(Result<OptimizeData, AdbError>),
    TrimCaches(TrimCachesOutcome),
    StopBackgroundApps(Result<(), AdbError>),
    TweakChanged {
        kind: TweakKind,
        target: TweakTarget,
        write_error: Option<String>,
        refreshed: Result<Metric<TweakValue>, AdbError>,
    },
    TweaksReset(Result<ResetTweaksReport, AdbError>),
    MiuiRefreshed(Result<MiuiData, AdbError>),
    MiuiOptimizationChanged(Result<miui::OptimizationChange, AdbError>),
    PresetApplied(PresetApplyReport),
}

struct BusyState {
    text: String,
    progress: Option<PresetProgress>,
    tick: u64,
    rx: Receiver<WorkerMessage>,
}

/// Application state machine and action dispatcher.
pub struct App {
    runner: Arc<dyn AdbRunner>,
    screen: Screen,
    should_quit: bool,
    busy: Option<BusyState>,
    status: Option<StatusBanner>,
    history: Vec<StatusBanner>,
    history_open: bool,
    history_scroll: usize,
    help_open: bool,
    help_scroll: usize,
    viewport_width: u16,
    viewport_height: u16,
    confirm: Option<ConfirmDialog>,
    confirm_scroll: usize,

    picker_devices: Vec<Device>,
    picker_selection: usize,
    picker_error: Option<String>,

    selected: Option<SelectedDevice>,
    rom_info: Option<RomInfo>,
    rom_error: Option<String>,

    apps_inventory: Option<AppInventory>,
    apps_filter: AppFilter,
    apps_view: FilterResult,
    apps_selection: usize,
    apps_editing_search: bool,
    apps_error: Option<String>,

    optimize_stats: Option<DeviceStats>,
    optimize_tweaks: Option<Tweaks>,
    optimize_selection: usize,
    optimize_error: Option<String>,

    miui_optimization: Option<Metric<OptimizationValue>>,
    miui_selection: usize,
    miui_preview: Option<CategoryPreview>,
    miui_preview_selection: usize,
    miui_error: Option<String>,
}

impl App {
    /// Create the controller on the device picker and start loading devices.
    pub fn new(runner: Arc<dyn AdbRunner>) -> Self {
        let mut app = Self {
            runner,
            screen: Screen::Picker,
            should_quit: false,
            busy: None,
            status: None,
            history: Vec::new(),
            history_open: false,
            history_scroll: 0,
            help_open: false,
            help_scroll: 0,
            viewport_width: 80,
            viewport_height: 24,
            confirm: None,
            confirm_scroll: 0,
            picker_devices: Vec::new(),
            picker_selection: 0,
            picker_error: None,
            selected: None,
            rom_info: None,
            rom_error: None,
            apps_inventory: None,
            apps_filter: AppFilter::default(),
            apps_view: FilterResult::EmptyInventory,
            apps_selection: 0,
            apps_editing_search: false,
            apps_error: None,
            optimize_stats: None,
            optimize_tweaks: None,
            optimize_selection: 0,
            optimize_error: None,
            miui_optimization: None,
            miui_selection: 0,
            miui_preview: None,
            miui_preview_selection: 0,
            miui_error: None,
        };
        app.dispatch_devices_refresh(false);
        app
    }

    /// Drain worker progress/results without blocking. Call often from the UI loop.
    pub fn poll(&mut self) {
        if let Some(busy) = self.busy.as_mut() {
            busy.tick = busy.tick.wrapping_add(1);
        }
        loop {
            let mut next = None;
            let mut disconnected = false;
            if let Some(busy) = self.busy.as_ref() {
                match busy.rx.try_recv() {
                    Ok(message) => next = Some(message),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => disconnected = true,
                }
            } else {
                break;
            }
            if disconnected {
                self.busy = None;
                self.set_status(StatusBanner::failure("Action worker stopped unexpectedly."));
                break;
            }
            match next.expect("message when not disconnected") {
                WorkerMessage::Progress(progress) => {
                    if let Some(busy) = self.busy.as_mut() {
                        busy.text = progress.message.clone();
                        busy.progress = Some(progress);
                    }
                }
                WorkerMessage::Done(outcome) => {
                    self.busy = None;
                    self.apply_outcome(outcome);
                }
            }
        }
    }

    /// Process one key press according to the current screen/dialog/busy state.
    pub fn handle_key(&mut self, key: Key) {
        if self.busy.is_some() {
            if key == Key::Char('q') {
                self.set_status(StatusBanner::info(
                    "Quit blocked: waiting for action to finish.",
                ));
            }
            return;
        }
        if self.confirm.is_some() {
            self.handle_confirm_key(key);
            return;
        }
        if self.screen == Screen::Apps && self.apps_editing_search {
            self.handle_search_key(key);
            return;
        }
        if self.help_open {
            self.handle_help_key(key);
            return;
        }
        if self.history_open {
            self.handle_history_key(key);
            return;
        }
        if key == Key::Char('?') {
            self.help_open = true;
            self.help_scroll = 0;
            return;
        }
        if key == Key::Char('s') && !self.history.is_empty() {
            self.history_open = true;
            self.history_scroll = self.history_scroll_max();
            return;
        }
        if key == Key::Char('q') {
            self.should_quit = true;
            return;
        }
        if matches!(key, Key::Tab | Key::BackTab) && self.screen != Screen::Picker {
            self.cycle_tab(key);
            return;
        }
        match self.screen {
            Screen::Picker => self.handle_picker_key(key),
            Screen::Apps => self.handle_apps_key(key),
            Screen::Optimize => self.handle_optimize_key(key),
            Screen::Miui => self.handle_miui_key(key),
            Screen::MiuiPreview => self.handle_miui_preview_key(key),
        }
    }

    /// Update the viewport size used for overlay scroll clamping.
    pub fn set_viewport(&mut self, width: u16, height: u16) {
        self.viewport_width = width.max(1);
        self.viewport_height = height.max(1);
        self.help_scroll = self.help_scroll.min(self.help_scroll_max());
        if self.history_open {
            self.history_scroll = self.history_scroll.min(self.history_scroll_max());
        }
    }

    fn set_status(&mut self, banner: StatusBanner) {
        self.status = Some(banner.clone());
        self.history.push(banner);
        if self.history.len() > HISTORY_LIMIT {
            self.history.remove(0);
        }
    }

    // ------------------------------------------------------------------
    // Read-only state accessors for the UI renderer
    // ------------------------------------------------------------------

    pub fn should_quit(&self) -> bool {
        self.should_quit
    }

    pub fn screen(&self) -> Screen {
        self.screen
    }

    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    pub fn busy_text(&self) -> Option<&str> {
        self.busy.as_ref().map(|busy| busy.text.as_str())
    }

    /// Current animated spinner glyph while an action is running.
    pub fn busy_spinner(&self) -> Option<&'static str> {
        self.busy
            .as_ref()
            .map(|busy| SPINNER_FRAMES[(busy.tick as usize) % SPINNER_FRAMES.len()])
    }

    /// Structured preset progress while a preset apply is running.
    pub fn busy_progress(&self) -> Option<&PresetProgress> {
        self.busy.as_ref().and_then(|busy| busy.progress.as_ref())
    }

    pub fn status(&self) -> Option<&StatusBanner> {
        self.status.as_ref()
    }

    /// Session status history, oldest first.
    pub fn history(&self) -> &[StatusBanner] {
        &self.history
    }

    /// Whether the Help overlay is open.
    pub fn help_open(&self) -> bool {
        self.help_open
    }

    /// Current Help overlay scroll offset in wrapped lines.
    pub fn help_scroll(&self) -> usize {
        self.help_scroll
    }

    /// Whether the History overlay is open.
    pub fn history_open(&self) -> bool {
        self.history_open
    }

    /// Current History overlay scroll offset in wrapped lines.
    pub fn history_scroll(&self) -> usize {
        self.history_scroll
    }

    pub fn confirmation(&self) -> Option<&ConfirmDialog> {
        self.confirm.as_ref()
    }

    /// Current scroll offset of the confirmation dialog (package list/detail).
    pub fn confirmation_scroll(&self) -> usize {
        self.confirm_scroll
    }

    pub fn picker_devices(&self) -> &[Device] {
        &self.picker_devices
    }

    pub fn picker_selection(&self) -> usize {
        self.picker_selection
    }

    pub fn picker_selected_device(&self) -> Option<&Device> {
        self.picker_devices.get(self.picker_selection)
    }

    pub fn picker_guidance(&self) -> Option<&'static str> {
        self.picker_selected_device().and_then(Device::guidance)
    }

    pub fn picker_error(&self) -> Option<&str> {
        self.picker_error.as_deref()
    }

    pub fn picker_empty_text(&self) -> Option<&'static str> {
        if self.picker_devices.is_empty() {
            Some(device::EMPTY_DEVICES_TEXT)
        } else {
            None
        }
    }

    pub fn selected_device(&self) -> Option<&SelectedDevice> {
        self.selected.as_ref()
    }

    pub fn selected_serial(&self) -> Option<&str> {
        self.selected.as_ref().map(|device| device.serial.as_str())
    }

    /// Tabs available for the selected device.
    pub fn available_tabs(&self) -> Vec<Tab> {
        let mut tabs = vec![Tab::Apps, Tab::Optimize];
        if self.rom_info.as_ref().is_some_and(RomInfo::is_xiaomi) {
            tabs.push(Tab::Miui);
        }
        tabs
    }

    /// Active shell tab, if the app is on a shell screen.
    pub fn active_tab(&self) -> Option<Tab> {
        match self.screen {
            Screen::Picker => None,
            Screen::Apps => Some(Tab::Apps),
            Screen::Optimize => Some(Tab::Optimize),
            Screen::Miui | Screen::MiuiPreview => Some(Tab::Miui),
        }
    }

    fn overlay_content_height(&self) -> usize {
        self.viewport_height.saturating_sub(3).max(1) as usize
    }

    fn help_scroll_max(&self) -> usize {
        let width = self.viewport_width.saturating_sub(2) as usize;
        crate::ui::help_line_count(width).saturating_sub(self.overlay_content_height())
    }

    fn history_scroll_max(&self) -> usize {
        let width = self.viewport_width.saturating_sub(2) as usize;
        crate::ui::history_line_count(&self.history, width)
            .saturating_sub(self.overlay_content_height())
    }

    pub fn rom_info(&self) -> Option<&RomInfo> {
        self.rom_info.as_ref()
    }

    /// Error from the ROM/MIUI detection query, if it failed.
    pub fn rom_error(&self) -> Option<&str> {
        self.rom_error.as_deref()
    }

    /// Whether the MIUI panel is read-only (HyperOS).
    pub fn miui_read_only(&self) -> bool {
        self.rom_info
            .as_ref()
            .is_some_and(|rom| !rom.actions_enabled())
    }

    /// Whether MIUI actions are enabled (MIUI only).
    pub fn miui_actions_enabled(&self) -> bool {
        self.rom_info.as_ref().is_some_and(RomInfo::actions_enabled)
    }

    /// Read-only notice for HyperOS, or `None` on MIUI/other devices.
    pub fn miui_notice(&self) -> Option<&'static str> {
        if self.miui_read_only() {
            Some(HYPEROS_READ_ONLY_NOTICE)
        } else {
            None
        }
    }

    pub fn apps_inventory(&self) -> Option<&AppInventory> {
        self.apps_inventory.as_ref()
    }

    pub fn apps_filter(&self) -> &AppFilter {
        &self.apps_filter
    }

    pub fn apps_query(&self) -> &str {
        &self.apps_filter.query
    }

    pub fn apps_type_filter(&self) -> TypeFilter {
        self.apps_filter.type_filter
    }

    pub fn apps_filter_result(&self) -> &FilterResult {
        &self.apps_view
    }

    pub fn apps_matches(&self) -> &[AppEntry] {
        self.apps_view.apps()
    }

    pub fn apps_selection(&self) -> usize {
        self.apps_selection
    }

    pub fn selected_app(&self) -> Option<&AppEntry> {
        self.apps_view.apps().get(self.apps_selection)
    }

    pub fn apps_editing_search(&self) -> bool {
        self.apps_editing_search
    }

    pub fn apps_error(&self) -> Option<&str> {
        self.apps_error.as_deref()
    }

    pub fn optimize_stats(&self) -> Option<&DeviceStats> {
        self.optimize_stats.as_ref()
    }

    pub fn optimize_tweaks(&self) -> Option<&Tweaks> {
        self.optimize_tweaks.as_ref()
    }

    pub fn optimize_selection(&self) -> usize {
        self.optimize_selection
    }

    pub fn optimize_selected_tweak(&self) -> Option<TweakKind> {
        TweakKind::ALL.get(self.optimize_selection).copied()
    }

    pub fn optimize_error(&self) -> Option<&str> {
        self.optimize_error.as_deref()
    }

    pub fn miui_optimization(&self) -> Option<&Metric<OptimizationValue>> {
        self.miui_optimization.as_ref()
    }

    pub fn miui_selection(&self) -> usize {
        self.miui_selection
    }

    pub fn miui_selected_category(&self) -> Option<PresetCategory> {
        if self.miui_selection == 0 || self.miui_selection > PresetCategory::ALL.len() {
            return None;
        }
        Some(PresetCategory::ALL[self.miui_selection - 1])
    }

    /// Previews of all curated preset categories against the latest inventory.
    pub fn miui_category_previews(&self) -> Vec<CategoryPreview> {
        let empty = AppInventory::default();
        let inventory = self.apps_inventory.as_ref().unwrap_or(&empty);
        miui::previews(inventory)
    }

    pub fn miui_preview(&self) -> Option<&CategoryPreview> {
        self.miui_preview.as_ref()
    }

    pub fn miui_preview_selection(&self) -> usize {
        self.miui_preview_selection
    }

    /// Whether the open category preview can be applied.
    pub fn miui_apply_available(&self) -> bool {
        self.miui_actions_enabled()
            && self
                .miui_preview
                .as_ref()
                .is_some_and(CategoryPreview::apply_available)
    }

    pub fn miui_error(&self) -> Option<&str> {
        self.miui_error.as_deref()
    }

    /// Contextual key hints for the current screen, dialog, or busy state.
    pub fn key_hints(&self) -> Vec<KeyHint> {
        fn hint(key: &'static str, description: &'static str) -> KeyHint {
            KeyHint { key, description }
        }
        if self.busy.is_some() {
            return vec![hint("q", "request quit (waits for action to finish)")];
        }
        if let Some(dialog) = self.confirm.as_ref() {
            let mut hints = vec![
                hint("Left/Right/Tab", "switch button"),
                hint("Enter", "activate focused button"),
                hint("Esc", "cancel"),
            ];
            if !dialog.packages.is_empty() {
                hints.push(hint("Up/Down or k/j", "scroll package list"));
            }
            return hints;
        }
        if self.screen == Screen::Apps && self.apps_editing_search {
            return vec![
                hint("Enter/Esc", "finish search"),
                hint("Backspace", "delete character"),
                hint("text", "edit query"),
            ];
        }
        if self.help_open {
            return vec![
                hint("Up/Down or k/j", "scroll help"),
                hint("PageUp/PageDown", "page help"),
                hint("Esc/?/Enter", "close help"),
                hint("q", "quit"),
            ];
        }
        if self.history_open {
            return vec![
                hint("Up/Down or k/j", "scroll history"),
                hint("PageUp/PageDown", "page history"),
                hint("Esc/s/Enter", "close history"),
                hint("q", "quit"),
            ];
        }
        let mut hints = match self.screen {
            Screen::Picker => vec![
                hint("Up/Down or k/j", "select device"),
                hint("Enter", "connect to device"),
                hint("R", "refresh devices"),
                hint("?", "help"),
                hint("q", "quit"),
            ],
            Screen::Apps => vec![
                hint("Up/Down or k/j", "select app"),
                hint("/", "search"),
                hint("t", "cycle type filter"),
                hint("u", "uninstall user app / debloat system app"),
                hint("r", "restore debloated app"),
                hint("R", "refresh inventory"),
                hint("Tab/Shift-Tab", "switch tab"),
                hint("d", "change device"),
                hint("?", "help"),
                hint("q", "quit"),
            ],
            Screen::Optimize => vec![
                hint("Up/Down or k/j", "select tweak"),
                hint("Enter", "change tweak"),
                hint("c", "trim caches"),
                hint("b", "stop background apps"),
                hint("x", "reset tweaks"),
                hint("R", "refresh"),
                hint("Tab/Shift-Tab", "switch tab"),
                hint("Esc", "back to Apps"),
                hint("d", "change device"),
                hint("?", "help"),
                hint("q", "quit"),
            ],
            Screen::Miui => {
                if self.miui_actions_enabled() {
                    vec![
                        hint("Up/Down or k/j", "select row"),
                        hint("Enter", "toggle MIUI Optimization / open preview"),
                        hint("R", "refresh"),
                        hint("Tab/Shift-Tab", "switch tab"),
                        hint("Esc", "back to Apps"),
                        hint("d", "change device"),
                        hint("?", "help"),
                        hint("q", "quit"),
                    ]
                } else {
                    vec![
                        hint("Up/Down or k/j", "select row"),
                        hint("Tab/Shift-Tab", "switch tab"),
                        hint("Esc", "back to Apps"),
                        hint("d", "change device"),
                        hint("?", "help"),
                        hint("q", "quit"),
                    ]
                }
            }
            Screen::MiuiPreview => {
                let mut hints = vec![hint("Up/Down or k/j", "scroll preview")];
                if self.miui_apply_available() {
                    hints.push(hint("Enter", "apply preset"));
                }
                if self.miui_actions_enabled() {
                    hints.push(hint("R", "refresh"));
                }
                hints.extend([
                    hint("Esc", "back to MIUI"),
                    hint("Tab/Shift-Tab", "switch tab"),
                    hint("d", "change device"),
                    hint("?", "help"),
                    hint("q", "quit"),
                ]);
                hints
            }
        };
        if !self.history.is_empty() {
            hints.push(hint("s", "history"));
        }
        hints
    }

    /// Single-line rendering of [`Self::key_hints`].
    pub fn key_hints_text(&self) -> String {
        self.key_hints()
            .iter()
            .map(|hint| format!("{}: {}", hint.key, hint.description))
            .collect::<Vec<_>>()
            .join(" | ")
    }

    // ------------------------------------------------------------------
    // Dialog builders
    // ------------------------------------------------------------------

    fn base_dialog(
        action: ConfirmAction,
        title: impl Into<String>,
        device_serial: &str,
        target: impl Into<String>,
        consequence: impl Into<String>,
        irreversible: bool,
        packages: Vec<String>,
    ) -> ConfirmDialog {
        ConfirmDialog {
            action,
            title: title.into(),
            device_serial: device_serial.to_string(),
            target: target.into(),
            consequence: consequence.into(),
            irreversible,
            packages,
            focused: ConfirmButton::Cancel,
        }
    }

    fn dialog_uninstall(serial: &str, package: &str) -> ConfirmDialog {
        Self::base_dialog(
            ConfirmAction::UninstallUserApp {
                package: package.to_string(),
            },
            "Uninstall user app",
            serial,
            package,
            "The app and all its data will be removed. This cannot be undone by the app.",
            true,
            Vec::new(),
        )
    }

    fn dialog_debloat(serial: &str, package: &str) -> ConfirmDialog {
        Self::base_dialog(
            ConfirmAction::DebloatSystemApp {
                package: package.to_string(),
            },
            "Debloat system app",
            serial,
            package,
            "The app is removed for this user only and can be restored later from the Restorable list in Apps. Other users and the system image are not affected.",
            false,
            Vec::new(),
        )
    }

    fn dialog_restore(serial: &str, package: &str) -> ConfirmDialog {
        Self::base_dialog(
            ConfirmAction::RestoreSystemApp {
                package: package.to_string(),
            },
            "Restore system app",
            serial,
            package,
            "Reinstalls the existing system package for this user. The app becomes active again and leaves the Restorable list.",
            false,
            Vec::new(),
        )
    }

    fn dialog_trim(serial: &str) -> ConfirmDialog {
        Self::base_dialog(
            ConfirmAction::TrimCaches,
            "Trim app caches",
            serial,
            "Cached files across all apps",
            "Cached files across apps are removed while app data and settings are kept.",
            false,
            Vec::new(),
        )
    }

    fn dialog_stop_background(serial: &str) -> ConfirmDialog {
        Self::base_dialog(
            ConfirmAction::StopBackgroundApps,
            "Stop background apps",
            serial,
            "Background app processes",
            "Background processes are ended, which may make open apps reload. App data is not cleared, no apps are uninstalled, and the system is not stopped.",
            false,
            Vec::new(),
        )
    }

    fn dialog_tweak(serial: &str, kind: TweakKind, target: TweakTarget) -> ConfirmDialog {
        let consequence = match kind {
            TweakKind::StayAwakeWhileCharging => match target {
                TweakTarget::Toggle(true) => {
                    "Enables staying awake while charging. Reversible from Optimize or with Reset tweaks."
                        .to_string()
                }
                TweakTarget::Toggle(false) => {
                    "Disables staying awake while charging. Reversible from Optimize or with Reset tweaks."
                        .to_string()
                }
                TweakTarget::AnimationScale(_) => String::new(),
            },
            TweakKind::DontKeepActivities => match target {
                TweakTarget::Toggle(true) => {
                    "Enables don't keep activities: unsaved screen state may be discarded when leaving apps. Reversible from Optimize or with Reset tweaks."
                        .to_string()
                }
                TweakTarget::Toggle(false) => {
                    "Disables don't keep activities. When enabled, unsaved screen state may be discarded when leaving apps; this turns that behavior off. Reversible from Optimize or with Reset tweaks."
                        .to_string()
                }
                TweakTarget::AnimationScale(_) => String::new(),
            },
            _ => format!(
                "Changes {} ({}) to {}. Reversible from Optimize or with Reset tweaks.",
                kind.label(),
                kind.key(),
                target.display()
            ),
        };
        let target_text = format!("{} ({}) -> {}", kind.label(), kind.key(), target.display());
        Self::base_dialog(
            ConfirmAction::ChangeTweak { kind, target },
            "Change tweak",
            serial,
            target_text,
            consequence,
            false,
            Vec::new(),
        )
    }

    fn dialog_reset_tweaks(serial: &str) -> ConfirmDialog {
        Self::base_dialog(
            ConfirmAction::ResetTweaks,
            "Reset tweaks",
            serial,
            "All managed tweaks",
            "Restores all managed tweaks to defaults: window, transition, and animator animation scales to 1x; stay awake while charging off; don't keep activities off. MIUI Optimization is not changed.",
            false,
            Vec::new(),
        )
    }

    fn dialog_miui_optimization(serial: &str, value: OptimizationValue) -> ConfirmDialog {
        let consequence = format!(
            "Changes MIUI Optimization to {}. This affects MIUI system behavior, may require a reboot, and may require enabling Developer options -> \"USB debugging (Security settings)\" on the phone (which can require a Xiaomi account on some builds). The app will not reboot the phone.",
            value.label()
        );
        Self::base_dialog(
            ConfirmAction::ToggleMiuiOptimization { value },
            "Change MIUI Optimization",
            serial,
            format!(
                "MIUI Optimization (secure setting {}) -> {}",
                miui::OPTIMIZATION_KEY,
                value.label()
            ),
            consequence,
            false,
            Vec::new(),
        )
    }

    fn dialog_apply_preset(
        serial: &str,
        category: PresetCategory,
        packages: &[String],
    ) -> ConfirmDialog {
        let entries = category.entries();
        let mut lines = vec![
            format!("Category: {}", category.label()),
            format!("Packages to debloat ({}):", packages.len()),
        ];
        for package in packages {
            let label = entries
                .iter()
                .find(|entry| entry.package == package.as_str())
                .map(|entry| entry.label)
                .unwrap_or(package.as_str());
            lines.push(format!(" - {package} ({label})"));
        }
        Self::base_dialog(
            ConfirmAction::ApplyPreset {
                category,
                packages: packages.to_vec(),
            },
            format!("Apply MIUI preset: {}", category.label()),
            serial,
            lines.join("\n"),
            "Each listed package is removed for this user only and can be restored later from the Restorable list in Apps. Already debloated or absent packages are skipped. Other users and the system image are not affected.",
            false,
            packages.to_vec(),
        )
    }

    // ------------------------------------------------------------------
    // Dispatch and worker plumbing
    // ------------------------------------------------------------------

    fn dispatch<F>(&mut self, action: impl Into<String>, target: impl Into<String>, work: F)
    where
        F: FnOnce(Arc<dyn AdbRunner>, mpsc::Sender<WorkerMessage>) -> WorkerOutcome
            + Send
            + 'static,
    {
        if self.busy.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let runner = Arc::clone(&self.runner);
        thread::spawn(move || {
            let outcome = work(runner, tx.clone());
            let _ = tx.send(WorkerMessage::Done(outcome));
        });
        self.busy = Some(BusyState {
            text: format!("{}: {}", action.into(), target.into()),
            progress: None,
            tick: 0,
            rx,
        });
    }

    fn dispatch_devices_refresh(&mut self, clear_stale_failure: bool) {
        self.dispatch("Refreshing devices", "adb devices", move |runner, _tx| {
            WorkerOutcome::Devices {
                result: device::list_devices(runner.as_ref()),
                clear_stale_failure,
            }
        });
    }

    fn refresh_apps(&mut self) {
        let Some(selected) = self.selected.as_ref() else {
            return;
        };
        let serial = selected.serial.clone();
        let user_id = selected.user_id;
        self.apps_error = None;
        self.dispatch("Refreshing apps", serial.clone(), move |runner, _tx| {
            WorkerOutcome::AppsRefreshed(apps::fetch_inventory(runner.as_ref(), &serial, user_id))
        });
    }

    fn refresh_optimize(&mut self) {
        let Some(selected) = self.selected.as_ref() else {
            return;
        };
        let serial = selected.serial.clone();
        self.optimize_error = None;
        self.dispatch(
            "Refreshing optimize data",
            serial.clone(),
            move |runner, _tx| {
                let result = (|| -> Result<OptimizeData, AdbError> {
                    let (stats, stats_error) =
                        optimize::read_device_stats_lenient(runner.as_ref(), &serial)?;
                    let (tweaks, tweaks_error) =
                        optimize::read_tweaks_lenient(runner.as_ref(), &serial)?;
                    let error = stats_error.or(tweaks_error).map(|err| err.to_string());
                    Ok(OptimizeData {
                        stats,
                        tweaks,
                        error,
                    })
                })();
                WorkerOutcome::OptimizeRefreshed(result)
            },
        );
    }

    fn refresh_miui(&mut self) {
        if !self.miui_actions_enabled() {
            return;
        }
        let Some(selected) = self.selected.as_ref() else {
            return;
        };
        let serial = selected.serial.clone();
        let user_id = selected.user_id;
        self.miui_error = None;
        self.dispatch(
            "Refreshing MIUI info",
            serial.clone(),
            move |runner, _tx| {
                let optimization = match miui::read_optimization(runner.as_ref(), &serial) {
                    Ok(metric) => metric,
                    Err(err @ AdbError::Disconnected { .. }) => {
                        return WorkerOutcome::MiuiRefreshed(Err(err));
                    }
                    Err(err) => Metric::Unavailable(err.to_string()),
                };
                let inventory = apps::fetch_inventory(runner.as_ref(), &serial, user_id);
                WorkerOutcome::MiuiRefreshed(Ok(MiuiData {
                    optimization,
                    inventory,
                }))
            },
        );
    }

    fn select_device(&mut self, device: Device) {
        self.clear_device_state();
        self.screen = Screen::Picker;
        self.picker_error = None;
        let serial = device.serial.clone();
        let model = device.model;
        self.dispatch(
            "Connecting to device",
            serial.clone(),
            move |runner, _tx| {
                let result = (|| -> Result<LoadedDevice, AdbError> {
                    let user_id = device::resolve_current_user(runner.as_ref(), &serial)?;
                    let (rom_info, rom_error) = match miui::read_rom_info(runner.as_ref(), &serial)
                    {
                        Ok(info) => (Some(info), None),
                        Err(err @ AdbError::Disconnected { .. }) => return Err(err),
                        Err(err) => (None, Some(err.to_string())),
                    };
                    Ok(LoadedDevice {
                        model,
                        user_id,
                        rom_info,
                        rom_error,
                    })
                })();
                WorkerOutcome::DeviceLoaded { serial, result }
            },
        );
    }

    fn change_device(&mut self) {
        self.clear_device_state();
        self.screen = Screen::Picker;
        self.status = None;
        self.picker_error = None;
        self.picker_selection = 0;
        self.help_open = false;
        self.help_scroll = 0;
        self.history_open = false;
        self.history_scroll = 0;
        self.dispatch_devices_refresh(false);
    }

    fn clear_device_state(&mut self) {
        self.selected = None;
        self.rom_info = None;
        self.rom_error = None;
        self.apps_inventory = None;
        self.apps_filter = AppFilter::default();
        self.apps_view = FilterResult::EmptyInventory;
        self.apps_selection = 0;
        self.apps_editing_search = false;
        self.apps_error = None;
        self.optimize_stats = None;
        self.optimize_tweaks = None;
        self.optimize_selection = 0;
        self.optimize_error = None;
        self.miui_optimization = None;
        self.miui_selection = 0;
        self.miui_preview = None;
        self.miui_preview_selection = 0;
        self.miui_error = None;
        self.confirm = None;
        self.confirm_scroll = 0;
        self.help_open = false;
        self.help_scroll = 0;
        self.history_open = false;
        self.history_scroll = 0;
    }

    fn handle_device_disconnect(&mut self, err: AdbError) {
        self.handle_device_disconnect_message(format!("{err}. Returning to the device picker."));
    }

    fn handle_device_disconnect_message(&mut self, message: String) {
        self.clear_device_state();
        self.screen = Screen::Picker;
        self.picker_devices.clear();
        self.picker_selection = 0;
        self.picker_error = None;
        self.set_status(StatusBanner::failure(message));
        self.dispatch_devices_refresh(false);
    }

    fn clear_stale_failure_after_refresh(&mut self, success_message: &str) {
        // A ROM/MIUI detection failure stays visible until the device changes;
        // a successful app refresh must not hide why MIUI is unavailable.
        if self.rom_error.is_some() {
            return;
        }
        if self
            .status
            .as_ref()
            .is_some_and(|banner| banner.kind == StatusKind::Failure)
        {
            self.set_status(StatusBanner::success(success_message));
        }
    }

    // ------------------------------------------------------------------
    // Outcome application
    // ------------------------------------------------------------------

    fn apply_outcome(&mut self, outcome: WorkerOutcome) {
        match outcome {
            WorkerOutcome::Devices {
                result,
                clear_stale_failure,
            } => self.apply_devices(result, clear_stale_failure),
            WorkerOutcome::DeviceLoaded { serial, result } => {
                self.apply_device_loaded(&serial, result)
            }
            WorkerOutcome::AppsRefreshed(result) => match result {
                Ok(inventory) => {
                    self.set_apps_inventory(inventory);
                    self.clear_stale_failure_after_refresh("Apps refreshed.");
                }
                Err(err) => {
                    if matches!(err, AdbError::Disconnected { .. }) {
                        self.handle_device_disconnect(err);
                    } else {
                        self.apps_error = Some(err.to_string());
                        self.set_status(StatusBanner::failure(format!(
                            "Failed to refresh apps: {err}"
                        )));
                    }
                }
            },
            WorkerOutcome::AppMutation {
                success_message,
                failure_context,
                outcome,
            } => match outcome {
                AppMutationOutcome::Failed(err) => {
                    if matches!(err, AdbError::Disconnected { .. }) {
                        self.handle_device_disconnect(err);
                    } else {
                        self.set_status(StatusBanner::failure(format!("{failure_context}: {err}")));
                    }
                }
                AppMutationOutcome::Succeeded { refresh } => match refresh {
                    Ok(inventory) => {
                        self.set_apps_inventory(inventory);
                        self.set_status(StatusBanner::success(success_message));
                    }
                    Err(err) => {
                        let detail = err.to_string();
                        self.apps_error = Some(format!("Refreshing the app list failed: {detail}"));
                        if matches!(err, AdbError::Disconnected { .. }) {
                            self.handle_device_disconnect_message(format!(
                                "{success_message} Warning: refreshing the app list failed: {detail}. Returning to the device picker."
                            ));
                        } else {
                            self.set_status(StatusBanner::success(format!(
                                "{success_message} Warning: refreshing the app list failed: {detail}"
                            )));
                        }
                    }
                },
            },
            WorkerOutcome::OptimizeRefreshed(result) => match result {
                Ok(data) => {
                    self.optimize_stats = Some(data.stats);
                    self.optimize_tweaks = Some(data.tweaks);
                    self.clamp_optimize_selection();
                    if let Some(error) = data.error {
                        self.optimize_error = Some(error.clone());
                        self.set_status(StatusBanner::failure(format!(
                            "Some optimize data could not be refreshed: {error}"
                        )));
                    } else {
                        self.optimize_error = None;
                        self.clear_stale_failure_after_refresh("Optimize data refreshed.");
                    }
                }
                Err(err) => {
                    if matches!(err, AdbError::Disconnected { .. }) {
                        self.handle_device_disconnect(err);
                    } else {
                        let detail = err.to_string();
                        self.optimize_error = Some(detail.clone());
                        if let Some(stats) = self.optimize_stats.as_mut() {
                            stats.storage = Metric::Unavailable(detail.clone());
                            stats.memory = Metric::Unavailable(detail.clone());
                        }
                        if let Some(tweaks) = self.optimize_tweaks.as_mut() {
                            for kind in TweakKind::ALL {
                                set_tweak_field(tweaks, kind, Metric::Unavailable(detail.clone()));
                            }
                        }
                        self.set_status(StatusBanner::failure(format!(
                            "Failed to refresh optimize data: {detail}"
                        )));
                    }
                }
            },
            WorkerOutcome::TrimCaches(outcome) => match outcome {
                TrimCachesOutcome::Failed(err) => {
                    self.apply_action_error("Failed to trim caches", err)
                }
                TrimCachesOutcome::Succeeded { stats } => match stats {
                    Ok(stats) => {
                        self.optimize_stats = Some(stats);
                        self.set_status(StatusBanner::success(
                            "App caches trimmed; storage overview refreshed.",
                        ));
                    }
                    Err(err) => {
                        let detail = err.to_string();
                        self.optimize_stats = Some(DeviceStats {
                            storage: Metric::Unavailable(format!(
                                "Storage refresh after cache trim failed: {detail}"
                            )),
                            memory: Metric::Unavailable(format!(
                                "Memory refresh after cache trim failed: {detail}"
                            )),
                        });
                        self.optimize_error = Some(format!(
                            "Refreshing storage stats after cache trim failed: {detail}"
                        ));
                        if matches!(err, AdbError::Disconnected { .. }) {
                            self.handle_device_disconnect_message(format!(
                                "App caches trimmed, but refreshing storage stats failed: {detail}. Returning to the device picker."
                            ));
                        } else {
                            self.set_status(StatusBanner::success(format!(
                                "App caches trimmed. Warning: refreshing storage stats failed: {detail}"
                            )));
                        }
                    }
                },
            },
            WorkerOutcome::StopBackgroundApps(result) => match result {
                Ok(()) => {
                    self.set_status(StatusBanner::success("Background apps stopped."));
                }
                Err(err) => self.apply_action_error("Failed to stop background apps", err),
            },
            WorkerOutcome::TweakChanged {
                kind,
                target,
                write_error,
                refreshed,
            } => self.apply_tweak_change(kind, target, write_error, refreshed),
            WorkerOutcome::TweaksReset(result) => match result {
                Ok(report) => self.apply_tweaks_reset(report),
                Err(err) => self.apply_action_error("Failed to reset tweaks", err),
            },
            WorkerOutcome::MiuiRefreshed(result) => match result {
                Ok(data) => {
                    self.miui_optimization = Some(data.optimization.clone());
                    match data.inventory {
                        Ok(inventory) => {
                            self.miui_error = None;
                            self.set_apps_inventory(inventory);
                            if let Some(category) = self.miui_preview.as_ref().map(|p| p.category) {
                                let preview = self
                                    .apps_inventory
                                    .as_ref()
                                    .map(|inventory| miui::preview_category(category, inventory));
                                self.miui_preview = preview;
                                self.clamp_miui_preview_selection();
                            }
                            match &data.optimization {
                                Metric::Available(_) => self.clear_stale_failure_after_refresh(
                                    "MIUI information refreshed.",
                                ),
                                Metric::Unavailable(error) => {
                                    self.miui_error = Some(error.clone());
                                    self.set_status(StatusBanner::failure(format!(
                                        "MIUI Optimization unavailable: {error}"
                                    )));
                                }
                            }
                        }
                        Err(err @ AdbError::Disconnected { .. }) => {
                            self.handle_device_disconnect(err);
                        }
                        Err(err) => {
                            let detail = err.to_string();
                            self.miui_error = Some(detail.clone());
                            self.set_status(StatusBanner::failure(format!(
                                "Failed to refresh MIUI app inventory: {detail}"
                            )));
                        }
                    }
                }
                Err(err) => {
                    if matches!(err, AdbError::Disconnected { .. }) {
                        self.handle_device_disconnect(err);
                    } else {
                        let detail = err.to_string();
                        self.miui_optimization = Some(Metric::Unavailable(detail.clone()));
                        self.miui_error = Some(detail.clone());
                        self.set_status(StatusBanner::failure(format!(
                            "Failed to refresh MIUI information: {detail}"
                        )));
                    }
                }
            },
            WorkerOutcome::MiuiOptimizationChanged(result) => match result {
                Ok(change) => {
                    let state = change.state.clone();
                    self.miui_optimization = Some(state.clone());
                    let state_text = match &state {
                        Metric::Available(value) => {
                            format!("Device now reports {}.", value.label())
                        }
                        Metric::Unavailable(error) => {
                            format!("Device state unavailable: {error}")
                        }
                    };
                    match change.write_error {
                        Some(error) => {
                            self.set_status(StatusBanner::failure(format!(
                                "Failed to change MIUI Optimization: {error}. {state_text}"
                            )));
                        }
                        None => match &state {
                            Metric::Available(value) if *value == change.requested => {
                                self.set_status(StatusBanner::success(format!(
                                    "MIUI Optimization {}.",
                                    value.label()
                                )));
                            }
                            Metric::Available(value) => {
                                self.set_status(StatusBanner::failure(format!(
                                    "MIUI Optimization change was not applied: requested {} but device reports {}.",
                                    change.requested.label(),
                                    value.label()
                                )));
                            }
                            Metric::Unavailable(error) => {
                                self.set_status(StatusBanner::failure(format!(
                                    "MIUI Optimization write succeeded, but the device state could not be read: {error}"
                                )));
                            }
                        },
                    }
                }
                Err(err) => {
                    if matches!(err, AdbError::Disconnected { .. }) {
                        self.handle_device_disconnect(err);
                    } else {
                        let detail = err.to_string();
                        self.miui_optimization = Some(Metric::Unavailable(detail.clone()));
                        self.set_status(StatusBanner::failure(format!(
                            "Failed to change MIUI Optimization: {detail}"
                        )));
                    }
                }
            },
            WorkerOutcome::PresetApplied(report) => self.apply_preset_report(report),
        }
    }

    fn apply_action_error(&mut self, context: &str, err: AdbError) {
        if matches!(err, AdbError::Disconnected { .. }) {
            self.handle_device_disconnect(err);
        } else {
            self.set_status(StatusBanner::failure(format!("{context}: {err}")));
        }
    }

    fn apply_devices(&mut self, result: Result<Vec<Device>, AdbError>, clear_stale_failure: bool) {
        match result {
            Ok(devices) => {
                self.picker_devices = devices;
                if self.picker_devices.is_empty() {
                    self.picker_selection = 0;
                } else if self.picker_selection >= self.picker_devices.len() {
                    self.picker_selection = self.picker_devices.len() - 1;
                }
                self.picker_error = None;
                if clear_stale_failure {
                    self.clear_stale_failure_after_refresh("Devices refreshed.");
                }
            }
            Err(err) => {
                self.picker_error = Some(err.to_string());
                self.set_status(StatusBanner::failure(format!(
                    "Failed to query devices: {err}"
                )));
            }
        }
    }

    fn apply_device_loaded(&mut self, serial: &str, result: Result<LoadedDevice, AdbError>) {
        match result {
            Ok(loaded) => {
                self.clear_device_state();
                self.selected = Some(SelectedDevice {
                    serial: serial.to_string(),
                    model: loaded.model,
                    user_id: loaded.user_id,
                });
                self.rom_info = loaded.rom_info;
                self.rom_error = loaded.rom_error.clone();
                self.screen = Screen::Apps;
                self.picker_error = None;
                if let Some(error) = self.rom_error.clone() {
                    self.set_status(StatusBanner::failure(format!(
                        "MIUI information unavailable: {error}"
                    )));
                } else {
                    self.status = None;
                }
                self.apps_inventory = None;
                self.apps_error = None;
                self.refresh_apps();
            }
            Err(err) => {
                if matches!(err, AdbError::Disconnected { .. }) {
                    self.handle_device_disconnect(err);
                } else {
                    self.clear_device_state();
                    self.screen = Screen::Picker;
                    let detail = err.to_string();
                    self.picker_error = Some(detail.clone());
                    self.set_status(StatusBanner::failure(format!(
                        "Failed to connect to {serial}: {detail}"
                    )));
                }
            }
        }
    }

    fn apply_tweak_change(
        &mut self,
        kind: TweakKind,
        target: TweakTarget,
        write_error: Option<String>,
        refreshed: Result<Metric<TweakValue>, AdbError>,
    ) {
        match refreshed {
            Err(err) => {
                let detail = err.to_string();
                let metric = Metric::Unavailable(format!("re-read failed: {detail}"));
                self.apply_tweak_metric(kind, metric);
                if matches!(err, AdbError::Disconnected { .. }) {
                    let message = match write_error {
                        Some(write_error) => format!(
                            "Failed to change {}: {write_error}; re-read failed: {detail}. Returning to the device picker.",
                            kind.label()
                        ),
                        None => format!(
                            "{} write succeeded, but re-reading failed: {detail}. Returning to the device picker.",
                            kind.label()
                        ),
                    };
                    self.handle_device_disconnect_message(message);
                    return;
                }
                let message = match write_error {
                    Some(write_error) => format!(
                        "Failed to change {}: {write_error}; re-read failed: {detail}",
                        kind.label()
                    ),
                    None => format!(
                        "{} write succeeded, but re-reading the value failed: {detail}",
                        kind.label()
                    ),
                };
                self.set_status(StatusBanner::failure(message));
            }
            Ok(metric) => {
                let available_value = metric.available().cloned();
                let available_display = available_value.as_ref().map(TweakValue::display);
                let metric_error = metric.error().map(str::to_string);
                self.apply_tweak_metric(kind, metric);
                if let Some(write_error) = write_error {
                    let state_text = available_display
                        .map(|display| format!(" Device reports {display}."))
                        .unwrap_or_else(|| {
                            format!(
                                " Device state unavailable: {}",
                                metric_error.as_deref().unwrap_or("unavailable")
                            )
                        });
                    self.set_status(StatusBanner::failure(format!(
                        "Failed to change {}: {write_error}.{state_text}",
                        kind.label()
                    )));
                } else if let Some(value) = available_value {
                    if tweak_value_matches_target(target, &value) {
                        self.set_status(StatusBanner::success(format!(
                            "{} set to {}.",
                            kind.label(),
                            value.display()
                        )));
                    } else {
                        self.set_status(StatusBanner::failure(format!(
                            "{} change was not applied: requested {} but device reports {}.",
                            kind.label(),
                            target.display(),
                            value.display()
                        )));
                    }
                } else {
                    self.set_status(StatusBanner::failure(format!(
                        "{} write succeeded, but the value could not be read: {}",
                        kind.label(),
                        metric_error.unwrap_or_else(|| "unavailable".to_string())
                    )));
                }
            }
        }
    }

    fn apply_tweaks_reset(&mut self, report: ResetTweaksReport) {
        self.optimize_tweaks = Some(report.tweaks.clone());
        let write_details = report
            .failures
            .iter()
            .map(|failure| format!("{}: {}", failure.kind.label(), failure.message))
            .collect::<Vec<_>>()
            .join("; ");
        let mut parts = Vec::new();
        if !write_details.is_empty() {
            parts.push(write_details);
        }
        if let Some(error) = &report.reread_error {
            parts.push(format!("re-read failed: {error}"));
        }
        let details = parts.join("; ");
        let disconnect = matches!(report.reread_error, Some(AdbError::Disconnected { .. }));
        if disconnect {
            self.handle_device_disconnect_message(format!(
                "Reset tweaks completed with failures: {details}. Returning to the device picker."
            ));
        } else if report.all_succeeded() {
            self.set_status(StatusBanner::success("Tweaks reset to defaults."));
        } else {
            self.set_status(StatusBanner::failure(format!(
                "Reset tweaks completed with failures: {details}"
            )));
        }
    }

    fn apply_preset_report(&mut self, report: PresetApplyReport) {
        let PresetApplyReport {
            category,
            results,
            inventory,
            refresh_error,
            abort_error,
        } = report;
        if let Some(inventory) = inventory {
            self.set_apps_inventory(inventory);
        } else if let Some(mut inventory) = self.apps_inventory.take() {
            for result in &results {
                if matches!(result.outcome, PresetOutcome::Success) {
                    let package = result.package.to_string();
                    inventory.system_apps.retain(|entry| entry != &package);
                    if !inventory.restorable.contains(&package) {
                        inventory.restorable.push(package);
                    }
                }
            }
            inventory.restorable.sort();
            inventory.restorable.dedup();
            self.set_apps_inventory(inventory);
        }
        if let Some(error) = &refresh_error {
            self.apps_error = Some(format!(
                "Refreshing the app list after preset apply failed: {error}"
            ));
        }
        if self.screen == Screen::MiuiPreview {
            let preview = self
                .apps_inventory
                .as_ref()
                .map(|inventory| miui::preview_category(category, inventory));
            self.miui_preview = preview;
            self.clamp_miui_preview_selection();
        }
        let details = results
            .iter()
            .map(|result| match &result.outcome {
                PresetOutcome::Success => {
                    format!("{}: debloated", result.package)
                }
                PresetOutcome::Failed(message) => {
                    format!("{}: failed: {message}", result.package)
                }
                PresetOutcome::Skipped(reason) => {
                    format!("{}: skipped ({reason})", result.package)
                }
                PresetOutcome::NotAttempted => {
                    format!("{}: not attempted", result.package)
                }
            })
            .collect::<Vec<_>>()
            .join("; ");
        let successes = results
            .iter()
            .filter(|r| matches!(r.outcome, PresetOutcome::Success))
            .count();
        let failures = results
            .iter()
            .filter(|r| matches!(r.outcome, PresetOutcome::Failed(_)))
            .count();
        let base = format!(
            "Preset {}: {} succeeded, {} failed. {}",
            category.label(),
            successes,
            failures,
            details
        );
        if let Some(error) = abort_error {
            if matches!(error, AdbError::Disconnected { .. }) {
                self.handle_device_disconnect_message(format!(
                    "{base}. Apply stopped: {error}. Returning to the device picker."
                ));
            } else {
                self.set_status(StatusBanner::failure(format!(
                    "{base}. Apply stopped: {error}"
                )));
            }
            return;
        }
        if let Some(error) = refresh_error {
            if matches!(error, AdbError::Disconnected { .. }) {
                self.handle_device_disconnect_message(format!(
                    "{base}. Refreshing the app list failed: {error}. Returning to the device picker."
                ));
            } else {
                self.set_status(StatusBanner::failure(format!(
                    "{base}. Refreshing the app list failed: {error}"
                )));
            }
            return;
        }
        if failures == 0 {
            self.set_status(StatusBanner::success(base));
        } else {
            self.set_status(StatusBanner::failure(base));
        }
    }

    fn set_apps_inventory(&mut self, inventory: AppInventory) {
        self.apps_inventory = Some(inventory);
        self.apps_error = None;
        self.refresh_apps_view();
    }

    fn refresh_apps_view(&mut self) {
        self.apps_view = match &self.apps_inventory {
            Some(inventory) => apps::filter_apps(inventory, &self.apps_filter),
            None => FilterResult::EmptyInventory,
        };
        let count = self.apps_view.apps().len();
        if count == 0 {
            self.apps_selection = 0;
        } else if self.apps_selection >= count {
            self.apps_selection = count - 1;
        }
    }

    fn clamp_optimize_selection(&mut self) {
        let max = TweakKind::ALL.len().saturating_sub(1);
        if self.optimize_selection > max {
            self.optimize_selection = max;
        }
    }

    fn clamp_miui_preview_selection(&mut self) {
        let Some(preview) = self.miui_preview.as_ref() else {
            self.miui_preview_selection = 0;
            return;
        };
        let count = preview.rows.len();
        if count == 0 {
            self.miui_preview_selection = 0;
        } else if self.miui_preview_selection >= count {
            self.miui_preview_selection = count - 1;
        }
    }

    fn apply_tweak_metric(&mut self, kind: TweakKind, metric: Metric<TweakValue>) {
        if let Some(tweaks) = self.optimize_tweaks.as_mut() {
            set_tweak_field(tweaks, kind, metric);
        } else {
            let mut tweaks = Tweaks {
                window_animation_scale: Metric::Unavailable("not loaded".to_string()),
                transition_animation_scale: Metric::Unavailable("not loaded".to_string()),
                animator_duration_scale: Metric::Unavailable("not loaded".to_string()),
                stay_awake_while_charging: Metric::Unavailable("not loaded".to_string()),
                dont_keep_activities: Metric::Unavailable("not loaded".to_string()),
            };
            set_tweak_field(&mut tweaks, kind, metric);
            self.optimize_tweaks = Some(tweaks);
        }
    }

    // ------------------------------------------------------------------
    // Key handling
    // ------------------------------------------------------------------

    fn open_confirm(&mut self, dialog: ConfirmDialog) {
        self.confirm = Some(dialog);
        self.confirm_scroll = 0;
    }

    fn close_confirm(&mut self) {
        self.confirm = None;
        self.confirm_scroll = 0;
    }

    fn confirm_scroll_max(&self) -> usize {
        self.confirm
            .as_ref()
            .map(|dialog| {
                crate::ui::confirm_scroll_max(dialog, self.viewport_width, self.viewport_height)
            })
            .unwrap_or(0)
    }

    fn handle_confirm_key(&mut self, key: Key) {
        match key {
            Key::Up | Key::Char('k') => {
                self.confirm_scroll = self.confirm_scroll.saturating_sub(1);
            }
            Key::Down | Key::Char('j') => {
                let max = self.confirm_scroll_max();
                self.confirm_scroll = (self.confirm_scroll + 1).min(max);
            }
            Key::Left => {
                if let Some(dialog) = self.confirm.as_mut() {
                    dialog.focused = ConfirmButton::Cancel;
                }
            }
            Key::Right => {
                if let Some(dialog) = self.confirm.as_mut() {
                    dialog.focused = ConfirmButton::Confirm;
                }
            }
            Key::Tab => {
                if let Some(dialog) = self.confirm.as_mut() {
                    dialog.toggle_focus();
                }
            }
            Key::Esc => {
                self.close_confirm();
            }
            Key::Enter => {
                let Some(dialog) = self.confirm.as_ref() else {
                    return;
                };
                if dialog.focused == ConfirmButton::Cancel {
                    self.close_confirm();
                } else {
                    let action = dialog.action.clone();
                    self.close_confirm();
                    self.execute_confirmed(action);
                }
            }
            _ => {}
        }
    }

    fn handle_help_key(&mut self, key: Key) {
        let max = self.help_scroll_max();
        let page = self.overlay_content_height();
        match key {
            Key::Up | Key::Char('k') => {
                self.help_scroll = self.help_scroll.saturating_sub(1);
            }
            Key::Down | Key::Char('j') => {
                self.help_scroll = (self.help_scroll + 1).min(max);
            }
            Key::PageUp => {
                self.help_scroll = self.help_scroll.saturating_sub(page);
            }
            Key::PageDown => {
                self.help_scroll = (self.help_scroll + page).min(max);
            }
            Key::Esc | Key::Enter | Key::Char('?') => {
                self.help_open = false;
                self.help_scroll = 0;
            }
            Key::Char('q') => self.should_quit = true,
            _ => {}
        }
    }

    fn handle_history_key(&mut self, key: Key) {
        let max = self.history_scroll_max();
        let page = self.overlay_content_height();
        match key {
            Key::Up | Key::Char('k') => {
                self.history_scroll = self.history_scroll.saturating_sub(1);
            }
            Key::Down | Key::Char('j') => {
                self.history_scroll = (self.history_scroll + 1).min(max);
            }
            Key::PageUp => {
                self.history_scroll = self.history_scroll.saturating_sub(page);
            }
            Key::PageDown => {
                self.history_scroll = (self.history_scroll + page).min(max);
            }
            Key::Esc | Key::Enter | Key::Char('s') => {
                self.history_open = false;
                self.history_scroll = 0;
            }
            Key::Char('q') => self.should_quit = true,
            _ => {}
        }
    }

    fn handle_search_key(&mut self, key: Key) {
        match key {
            Key::Esc | Key::Enter => {
                self.apps_editing_search = false;
            }
            Key::Backspace => {
                self.apps_filter.query.pop();
                self.apps_selection = 0;
                self.refresh_apps_view();
            }
            Key::Char(ch) => {
                self.apps_filter.query.push(ch);
                self.apps_selection = 0;
                self.refresh_apps_view();
            }
            _ => {}
        }
    }

    fn handle_picker_key(&mut self, key: Key) {
        let len = self.picker_devices.len();
        match key {
            Key::Up | Key::Char('k') => {
                if self.picker_selection > 0 {
                    self.picker_selection -= 1;
                }
            }
            Key::Down | Key::Char('j') => {
                if self.picker_selection + 1 < len {
                    self.picker_selection += 1;
                }
            }
            Key::Enter => {
                let Some(device) = self.picker_devices.get(self.picker_selection).cloned() else {
                    return;
                };
                if device.is_selectable() {
                    self.select_device(device);
                }
            }
            Key::Char('R') => self.dispatch_devices_refresh(true),
            _ => {}
        }
    }

    fn cycle_tab(&mut self, key: Key) {
        let tabs = self.available_tabs();
        if tabs.is_empty() {
            return;
        }
        let current = self
            .active_tab()
            .and_then(|active| tabs.iter().position(|tab| *tab == active))
            .unwrap_or(0);
        let next = match key {
            Key::Tab => (current + 1) % tabs.len(),
            Key::BackTab => (current + tabs.len() - 1) % tabs.len(),
            _ => return,
        };
        self.miui_preview = None;
        self.miui_preview_selection = 0;
        self.open_tab(tabs[next]);
    }

    fn open_tab(&mut self, tab: Tab) {
        if self.selected.is_none() {
            return;
        }
        match tab {
            Tab::Apps => {
                self.screen = Screen::Apps;
                self.apps_editing_search = false;
                if self.apps_inventory.is_none() && self.apps_error.is_none() {
                    self.refresh_apps();
                }
            }
            Tab::Optimize => {
                self.screen = Screen::Optimize;
                self.clamp_optimize_selection();
                if self.optimize_stats.is_none()
                    && self.optimize_tweaks.is_none()
                    && self.optimize_error.is_none()
                {
                    self.refresh_optimize();
                }
            }
            Tab::Miui => {
                let Some(rom) = self.rom_info.as_ref() else {
                    return;
                };
                if !rom.is_xiaomi() {
                    return;
                }
                let actions_enabled = rom.actions_enabled();
                self.screen = Screen::Miui;
                self.miui_preview = None;
                self.miui_preview_selection = 0;
                let max = PresetCategory::ALL.len();
                if self.miui_selection > max {
                    self.miui_selection = max;
                }
                if actions_enabled {
                    if self.miui_optimization.is_none() && self.miui_error.is_none() {
                        self.refresh_miui();
                    }
                } else {
                    self.miui_error = None;
                }
            }
        }
    }

    fn handle_apps_key(&mut self, key: Key) {
        let len = self.apps_view.apps().len();
        match key {
            Key::Up | Key::Char('k') => {
                if self.apps_selection > 0 {
                    self.apps_selection -= 1;
                }
            }
            Key::Down | Key::Char('j') => {
                if self.apps_selection + 1 < len {
                    self.apps_selection += 1;
                }
            }
            Key::Char('/') => {
                self.apps_editing_search = true;
            }
            Key::Char('t') => {
                self.apps_filter.type_filter = self.apps_filter.type_filter.next();
                self.apps_selection = 0;
                self.refresh_apps_view();
            }
            Key::Char('u') => self.request_app_action(false),
            Key::Char('r') => self.request_app_action(true),
            Key::Char('R') => self.refresh_apps(),
            Key::Char('d') => self.change_device(),
            _ => {}
        }
    }

    fn request_app_action(&mut self, restore: bool) {
        let Some(entry) = self.selected_app().cloned() else {
            return;
        };
        let Some(serial) = self.selected_serial().map(str::to_string) else {
            return;
        };
        if restore {
            if entry.kind == apps::AppKind::Restorable {
                self.open_confirm(Self::dialog_restore(&serial, &entry.package));
            }
            return;
        }
        let dialog = match entry.kind {
            apps::AppKind::User => Self::dialog_uninstall(&serial, &entry.package),
            apps::AppKind::System => Self::dialog_debloat(&serial, &entry.package),
            apps::AppKind::Restorable => return,
        };
        self.open_confirm(dialog);
    }

    fn handle_optimize_key(&mut self, key: Key) {
        let len = TweakKind::ALL.len();
        match key {
            Key::Up | Key::Char('k') => {
                if self.optimize_selection > 0 {
                    self.optimize_selection -= 1;
                }
            }
            Key::Down | Key::Char('j') => {
                if self.optimize_selection + 1 < len {
                    self.optimize_selection += 1;
                }
            }
            Key::Char('c') => {
                if let Some(serial) = self.selected_serial().map(str::to_string) {
                    self.open_confirm(Self::dialog_trim(&serial));
                }
            }
            Key::Char('b') => {
                if let Some(serial) = self.selected_serial().map(str::to_string) {
                    self.open_confirm(Self::dialog_stop_background(&serial));
                }
            }
            Key::Char('x') => {
                if let Some(serial) = self.selected_serial().map(str::to_string) {
                    self.open_confirm(Self::dialog_reset_tweaks(&serial));
                }
            }
            Key::Enter => self.request_tweak_change(),
            Key::Char('R') => self.refresh_optimize(),
            Key::Esc => self.open_tab(Tab::Apps),
            Key::Char('d') => self.change_device(),
            _ => {}
        }
    }

    fn request_tweak_change(&mut self) {
        let Some(kind) = self.optimize_selected_tweak() else {
            return;
        };
        let Some(serial) = self.selected_serial().map(str::to_string) else {
            return;
        };
        let Some(value) = self
            .optimize_tweaks
            .as_ref()
            .and_then(|tweaks| tweaks.get(kind).available())
        else {
            return;
        };
        let target = match (kind.is_animation_scale(), value) {
            (true, TweakValue::AnimationScale(current)) => {
                TweakTarget::AnimationScale(next_animation_scale(*current))
            }
            (false, TweakValue::On) => TweakTarget::Toggle(false),
            (false, TweakValue::Off) => TweakTarget::Toggle(true),
            _ => return,
        };
        self.open_confirm(Self::dialog_tweak(&serial, kind, target));
    }

    fn handle_miui_key(&mut self, key: Key) {
        let len = 1 + PresetCategory::ALL.len();
        match key {
            Key::Up | Key::Char('k') => {
                if self.miui_selection > 0 {
                    self.miui_selection -= 1;
                }
            }
            Key::Down | Key::Char('j') => {
                if self.miui_selection + 1 < len {
                    self.miui_selection += 1;
                }
            }
            Key::Enter => {
                if !self.miui_actions_enabled() {
                    return;
                }
                if self.miui_selection == 0 {
                    let next = match self.miui_optimization.as_ref() {
                        Some(Metric::Available(OptimizationValue::Enabled)) => {
                            Some(OptimizationValue::Disabled)
                        }
                        Some(Metric::Available(OptimizationValue::Disabled)) => {
                            Some(OptimizationValue::Enabled)
                        }
                        _ => None,
                    };
                    let (Some(value), Some(serial)) =
                        (next, self.selected_serial().map(str::to_string))
                    else {
                        return;
                    };
                    self.open_confirm(Self::dialog_miui_optimization(&serial, value));
                } else if let Some(category) = self.miui_selected_category() {
                    let empty = AppInventory::default();
                    let inventory = self.apps_inventory.as_ref().unwrap_or(&empty);
                    self.miui_preview = Some(miui::preview_category(category, inventory));
                    self.miui_preview_selection = 0;
                    self.screen = Screen::MiuiPreview;
                }
            }
            Key::Char('R') => {
                if self.miui_actions_enabled() {
                    self.refresh_miui();
                }
            }
            Key::Esc => self.open_tab(Tab::Apps),
            Key::Char('d') => self.change_device(),
            _ => {}
        }
    }

    fn handle_miui_preview_key(&mut self, key: Key) {
        let len = self
            .miui_preview
            .as_ref()
            .map(|preview| preview.rows.len())
            .unwrap_or(0);
        match key {
            Key::Up | Key::Char('k') => {
                if self.miui_preview_selection > 0 {
                    self.miui_preview_selection -= 1;
                }
            }
            Key::Down | Key::Char('j') => {
                if self.miui_preview_selection + 1 < len {
                    self.miui_preview_selection += 1;
                }
            }
            Key::Enter => {
                if !self.miui_actions_enabled() {
                    return;
                }
                let Some(preview) = self.miui_preview.as_ref() else {
                    return;
                };
                if !preview.apply_available() {
                    return;
                }
                let category = preview.category;
                let packages: Vec<String> = preview
                    .packages_to_debloat()
                    .into_iter()
                    .map(str::to_string)
                    .collect();
                let Some(serial) = self.selected_serial().map(str::to_string) else {
                    return;
                };
                self.open_confirm(Self::dialog_apply_preset(&serial, category, &packages));
            }
            Key::Char('R') => {
                if self.miui_actions_enabled() {
                    self.refresh_miui();
                }
            }
            Key::Esc => {
                self.miui_preview = None;
                self.miui_preview_selection = 0;
                self.screen = Screen::Miui;
            }
            Key::Char('d') => self.change_device(),
            _ => {}
        }
    }

    // ------------------------------------------------------------------
    // Confirmed action execution
    // ------------------------------------------------------------------

    fn execute_confirmed(&mut self, action: ConfirmAction) {
        let Some(selected) = self.selected.clone() else {
            self.set_status(StatusBanner::failure("No device is selected."));
            return;
        };
        let serial = selected.serial;
        let user_id = selected.user_id;
        match action {
            ConfirmAction::UninstallUserApp { package } => {
                let Some(inventory) = self.apps_inventory.clone() else {
                    self.set_status(StatusBanner::failure("App inventory is not loaded."));
                    return;
                };
                let target = format!("{package} on {serial}");
                self.dispatch("Uninstalling app", target, move |runner, _tx| {
                    let outcome = match apps::uninstall_user_app(
                        runner.as_ref(),
                        &serial,
                        user_id,
                        &inventory,
                        &package,
                    ) {
                        Ok(()) => AppMutationOutcome::Succeeded {
                            refresh: apps::fetch_inventory(runner.as_ref(), &serial, user_id),
                        },
                        Err(err) => AppMutationOutcome::Failed(err),
                    };
                    WorkerOutcome::AppMutation {
                        success_message: format!("Uninstalled {package}."),
                        failure_context: format!("Failed to uninstall {package}"),
                        outcome,
                    }
                });
            }
            ConfirmAction::DebloatSystemApp { package } => {
                let Some(inventory) = self.apps_inventory.clone() else {
                    self.set_status(StatusBanner::failure("App inventory is not loaded."));
                    return;
                };
                let target = format!("{package} on {serial}");
                self.dispatch("Debloating system app", target, move |runner, _tx| {
                    let outcome = match apps::debloat_system_app(
                        runner.as_ref(),
                        &serial,
                        user_id,
                        &inventory,
                        &package,
                    ) {
                        Ok(()) => AppMutationOutcome::Succeeded {
                            refresh: apps::fetch_inventory(runner.as_ref(), &serial, user_id),
                        },
                        Err(err) => AppMutationOutcome::Failed(err),
                    };
                    WorkerOutcome::AppMutation {
                        success_message: format!(
                            "Debloated {package} for this user; it can be restored from Apps."
                        ),
                        failure_context: format!("Failed to debloat {package}"),
                        outcome,
                    }
                });
            }
            ConfirmAction::RestoreSystemApp { package } => {
                let Some(inventory) = self.apps_inventory.clone() else {
                    self.set_status(StatusBanner::failure("App inventory is not loaded."));
                    return;
                };
                let target = format!("{package} on {serial}");
                self.dispatch("Restoring app", target, move |runner, _tx| {
                    let outcome = match apps::restore_system_app(
                        runner.as_ref(),
                        &serial,
                        user_id,
                        &inventory,
                        &package,
                    ) {
                        Ok(()) => AppMutationOutcome::Succeeded {
                            refresh: apps::fetch_inventory(runner.as_ref(), &serial, user_id),
                        },
                        Err(err) => AppMutationOutcome::Failed(err),
                    };
                    WorkerOutcome::AppMutation {
                        success_message: format!("Restored {package}."),
                        failure_context: format!("Failed to restore {package}"),
                        outcome,
                    }
                });
            }
            ConfirmAction::TrimCaches => {
                self.dispatch("Trimming app caches", serial.clone(), move |runner, _tx| {
                    let outcome = match optimize::trim_caches(runner.as_ref(), &serial) {
                        Ok(()) => TrimCachesOutcome::Succeeded {
                            stats: optimize::read_device_stats(runner.as_ref(), &serial),
                        },
                        Err(err) => TrimCachesOutcome::Failed(err),
                    };
                    WorkerOutcome::TrimCaches(outcome)
                });
            }
            ConfirmAction::StopBackgroundApps => {
                self.dispatch(
                    "Stopping background apps",
                    serial.clone(),
                    move |runner, _tx| {
                        WorkerOutcome::StopBackgroundApps(optimize::stop_background_apps(
                            runner.as_ref(),
                            &serial,
                        ))
                    },
                );
            }
            ConfirmAction::ChangeTweak { kind, target } => {
                let busy_target = format!("{} -> {} on {serial}", kind.key(), target.display());
                self.dispatch(
                    format!("Changing {}", kind.label()),
                    busy_target,
                    move |runner, _tx| {
                        let runner = runner.as_ref();
                        let write_result = match target {
                            TweakTarget::AnimationScale(scale) => {
                                optimize::set_animation_scale(runner, &serial, kind, scale)
                            }
                            TweakTarget::Toggle(enabled) => match kind {
                                TweakKind::StayAwakeWhileCharging => {
                                    optimize::set_stay_awake_while_charging(
                                        runner, &serial, enabled,
                                    )
                                }
                                TweakKind::DontKeepActivities => {
                                    optimize::set_dont_keep_activities(runner, &serial, enabled)
                                }
                                _ => Err(AdbError::Parse {
                                    what: format!("toggle tweak {}", kind.key()),
                                    output: kind.key().to_string(),
                                }),
                            },
                        };
                        match write_result {
                            Err(
                                err @ (AdbError::Disconnected { .. } | AdbError::AdbMissing(_)),
                            ) => {
                                let write_error = err.to_string();
                                WorkerOutcome::TweakChanged {
                                    kind,
                                    target,
                                    write_error: Some(write_error),
                                    refreshed: Err(err),
                                }
                            }
                            other => {
                                let write_error = other.err().map(|err| err.to_string());
                                let refreshed = optimize::read_tweak(runner, &serial, kind);
                                WorkerOutcome::TweakChanged {
                                    kind,
                                    target,
                                    write_error,
                                    refreshed,
                                }
                            }
                        }
                    },
                );
            }
            ConfirmAction::ResetTweaks => {
                self.dispatch(
                    "Resetting tweaks",
                    format!("all managed tweaks on {serial}"),
                    move |runner, _tx| {
                        WorkerOutcome::TweaksReset(optimize::reset_tweaks(runner.as_ref(), &serial))
                    },
                );
            }
            ConfirmAction::ToggleMiuiOptimization { value } => {
                self.dispatch(
                    "Changing MIUI Optimization",
                    format!(
                        "{} -> {} on {serial}",
                        miui::OPTIMIZATION_KEY,
                        value.label()
                    ),
                    move |runner, _tx| {
                        WorkerOutcome::MiuiOptimizationChanged(miui::change_optimization(
                            runner.as_ref(),
                            &serial,
                            value,
                        ))
                    },
                );
            }
            ConfirmAction::ApplyPreset { category, packages } => {
                let inventory = self.apps_inventory.clone().unwrap_or_default();
                let busy_target = format!(
                    "{} ({} packages) on {serial}",
                    category.label(),
                    packages.len()
                );
                self.dispatch(
                    format!("Applying MIUI preset {}", category.label()),
                    busy_target,
                    move |runner, tx| {
                        let mut on_progress = |progress: &PresetProgress| {
                            let _ = tx.send(WorkerMessage::Progress(progress.clone()));
                        };
                        let report = miui::apply_preset(
                            runner.as_ref(),
                            &serial,
                            user_id,
                            category,
                            &inventory,
                            &mut on_progress,
                        );
                        WorkerOutcome::PresetApplied(report)
                    },
                );
            }
        }
    }
}

fn tweak_value_matches_target(target: TweakTarget, value: &TweakValue) -> bool {
    match (target, value) {
        (TweakTarget::AnimationScale(scale), TweakValue::AnimationScale(actual)) => {
            (scale.value() - actual).abs() < 1e-9
        }
        (TweakTarget::Toggle(expected), value) => value.as_bool() == Some(expected),
        _ => false,
    }
}

fn next_animation_scale(current: f64) -> AnimationScale {
    if (current - 0.0).abs() < 1e-9 {
        AnimationScale::Half
    } else if (current - 0.5).abs() < 1e-9 {
        AnimationScale::One
    } else {
        AnimationScale::Off
    }
}

fn set_tweak_field(tweaks: &mut Tweaks, kind: TweakKind, metric: Metric<TweakValue>) {
    match kind {
        TweakKind::WindowAnimationScale => tweaks.window_animation_scale = metric,
        TweakKind::TransitionAnimationScale => tweaks.transition_animation_scale = metric,
        TweakKind::AnimatorDurationScale => tweaks.animator_duration_scale = metric,
        TweakKind::StayAwakeWhileCharging => tweaks.stay_awake_while_charging = metric,
        TweakKind::DontKeepActivities => tweaks.dont_keep_activities = metric,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adb::CommandOutput;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    struct TestRunner {
        devices: String,
        rom: String,
        calls: Mutex<Vec<Vec<String>>>,
        settings: Mutex<HashMap<String, String>>,
    }

    impl TestRunner {
        fn new(rom: &str, devices: &str) -> Self {
            let mut settings = HashMap::new();
            settings.insert("window_animation_scale".to_string(), "1".to_string());
            settings.insert("transition_animation_scale".to_string(), "1".to_string());
            settings.insert("animator_duration_scale".to_string(), "1".to_string());
            settings.insert("stay_on_while_plugged_in".to_string(), "1".to_string());
            settings.insert("always_finish_activities".to_string(), "0".to_string());
            Self {
                devices: devices.to_string(),
                rom: rom.to_string(),
                calls: Mutex::new(Vec::new()),
                settings: Mutex::new(settings),
            }
        }

        fn miui() -> Self {
            Self::new(
                "[ro.miui.ui.version.name]: [V14.0.2.0.TMMMIXM]\n[ro.miui.build.region]: [global]\n",
                "List of devices attached\nSER1 device model:Poco_M5s\nSER2 unauthorized model:Other\n",
            )
        }

        fn non_xiaomi() -> Self {
            Self::new(
                "[ro.build.version.release]: [14]\n",
                "List of devices attached\nNONXIAOMI device model:Pixel\n",
            )
        }

        fn calls(&self) -> Vec<Vec<String>> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl AdbRunner for TestRunner {
        fn run(&self, argv: &[String], _timeout: Duration) -> Result<CommandOutput, AdbError> {
            self.calls.lock().unwrap().push(argv.to_vec());
            if argv == ["devices", "-l"] {
                return Ok(CommandOutput::success(self.devices.clone()));
            }
            let shell_start = argv
                .iter()
                .position(|arg| arg == "shell")
                .map(|index| index + 1)
                .unwrap_or(argv.len());
            let shell = &argv[shell_start.min(argv.len())..];
            let parts: Vec<&str> = shell.iter().map(String::as_str).collect();
            let out = match parts.as_slice() {
                ["am", "get-current-user"] => "0".to_string(),
                ["getprop"] => self.rom.clone(),
                ["pm", "list", "packages", "--user", "0", "-3"] => {
                    "package:com.example.app\npackage:com.example.chrome\n".to_string()
                }
                ["pm", "list", "packages", "--user", "0", "-s"] => {
                    "package:com.miui.securitycenter\npackage:com.example.system\n".to_string()
                }
                ["pm", "list", "packages", "--user", "0", "-s", "-u"] => {
                    "package:com.miui.securitycenter\npackage:com.example.system\npackage:com.example.debloated\n".to_string()
                }
                ["df", "-k", "/data"] => {
                    "Filesystem 1K-blocks Used Available Use% Mounted on\n/dev/block/dm-1 1000000 400000 600000 40% /data\n".to_string()
                }
                ["cat", "/proc/meminfo"] => {
                    "MemTotal: 8000000 kB\nMemAvailable: 3000000 kB\n".to_string()
                }
                ["settings", "get", "global", key] => self
                    .settings
                    .lock()
                    .unwrap()
                    .get(*key)
                    .cloned()
                    .unwrap_or_default(),
                ["settings", "put", "global", key, value] => {
                    self.settings
                        .lock()
                        .unwrap()
                        .insert((*key).to_string(), (*value).to_string());
                    String::new()
                }
                ["settings", "get", "secure", "miui_optimization"] => {
                    self.settings
                        .lock()
                        .unwrap()
                        .get("miui_optimization")
                        .cloned()
                        .unwrap_or_else(|| "1".to_string())
                }
                _ => String::new(),
            };
            Ok(CommandOutput::success(out))
        }
    }

    fn wait_idle(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app.poll();
            if !app.is_busy() {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for app idle");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn app_with(runner: TestRunner) -> App {
        let mut app = App::new(Arc::new(runner));
        wait_idle(&mut app);
        app
    }

    fn select_first(app: &mut App) {
        app.handle_key(Key::Enter);
        wait_idle(app);
    }

    #[test]
    fn starts_on_picker_and_only_authorized_devices_are_selectable() {
        let mut app = app_with(TestRunner::miui());
        assert_eq!(app.screen(), Screen::Picker);
        assert_eq!(app.picker_devices().len(), 2);
        assert_eq!(app.picker_selection(), 0);
        assert!(app.picker_guidance().is_none());

        // Unauthorized second device shows guidance and cannot be selected.
        app.handle_key(Key::Down);
        assert_eq!(app.picker_selection(), 1);
        assert_eq!(app.picker_guidance(), Some(device::UNAUTHORIZED_GUIDANCE));
        app.handle_key(Key::Enter);
        assert!(!app.is_busy());
        assert_eq!(app.screen(), Screen::Picker);
        assert!(app.selected_device().is_none());

        app.handle_key(Key::Up);
        app.handle_key(Key::Up);
        assert_eq!(app.picker_selection(), 0);
        app.handle_key(Key::Enter);
        assert_eq!(app.screen(), Screen::Picker);
        wait_idle(&mut app);
        assert_eq!(app.screen(), Screen::Apps);
        assert_eq!(app.selected_serial(), Some("SER1"));
        assert_eq!(app.available_tabs().len(), 3);
        assert!(app.available_tabs().contains(&Tab::Miui));
    }

    #[test]
    fn non_xiaomi_has_no_miui_section() {
        let mut app = app_with(TestRunner::non_xiaomi());
        select_first(&mut app);
        assert_eq!(app.screen(), Screen::Apps);
        assert_eq!(app.available_tabs(), vec![Tab::Apps, Tab::Optimize]);
        assert!(app.rom_info().is_some_and(|rom| !rom.is_xiaomi()));
        // Tab cycles only the available tabs; MIUI cannot open.
        app.handle_key(Key::Tab);
        wait_idle(&mut app);
        assert_eq!(app.screen(), Screen::Optimize);
        app.handle_key(Key::Tab);
        wait_idle(&mut app);
        assert_eq!(app.screen(), Screen::Apps);
        app.handle_key(Key::BackTab);
        wait_idle(&mut app);
        assert_eq!(app.screen(), Screen::Optimize);
        assert!(!app.key_hints_text().contains("MIUI"));
    }

    #[test]
    fn tab_switch_keeps_selected_device() {
        let mut app = app_with(TestRunner::miui());
        select_first(&mut app);
        assert_eq!(app.screen(), Screen::Apps);
        app.handle_key(Key::Tab);
        wait_idle(&mut app);
        assert_eq!(app.screen(), Screen::Optimize);
        app.handle_key(Key::BackTab);
        wait_idle(&mut app);
        assert_eq!(app.screen(), Screen::Apps);
        assert_eq!(app.selected_serial(), Some("SER1"));
    }

    #[test]
    fn apps_search_edit_mode_type_cycle_and_clamping() {
        let mut app = app_with(TestRunner::miui());
        select_first(&mut app);
        assert_eq!(app.screen(), Screen::Apps);
        assert_eq!(app.apps_matches().len(), 5);
        assert_eq!(app.apps_type_filter(), TypeFilter::All);

        app.handle_key(Key::Char('t'));
        assert_eq!(app.apps_type_filter(), TypeFilter::User);
        assert_eq!(app.apps_matches().len(), 2);
        app.handle_key(Key::Char('t'));
        assert_eq!(app.apps_type_filter(), TypeFilter::System);
        app.handle_key(Key::Char('t'));
        assert_eq!(app.apps_type_filter(), TypeFilter::Restorable);
        assert_eq!(app.apps_matches().len(), 1);
        app.handle_key(Key::Char('t'));
        assert_eq!(app.apps_type_filter(), TypeFilter::All);

        app.handle_key(Key::Char('/'));
        assert!(app.apps_editing_search());
        // Typing q/t/u/r does not quit, cycle filters, or open dialogs.
        for ch in "chrome".chars() {
            app.handle_key(Key::Char(ch));
        }
        assert!(!app.should_quit());
        assert_eq!(app.apps_query(), "chrome");
        assert_eq!(app.apps_matches().len(), 1);
        assert!(app.confirmation().is_none());
        app.handle_key(Key::Backspace);
        assert_eq!(app.apps_query(), "chrom");
        // Esc exits edit mode without leaving the Apps screen.
        app.handle_key(Key::Esc);
        assert!(!app.apps_editing_search());
        assert_eq!(app.screen(), Screen::Apps);
        app.handle_key(Key::Enter);
        assert!(!app.apps_editing_search());
        app.handle_key(Key::Char('/'));
        app.handle_key(Key::Char('z'));
        app.handle_key(Key::Char('z'));
        app.handle_key(Key::Enter);
        assert!(matches!(
            app.apps_filter_result(),
            FilterResult::NoMatches { total_inventory: 5 }
        ));
    }

    #[test]
    fn dialog_builders_have_safe_defaults_and_required_content() {
        let uninstall = App::dialog_uninstall("SER1", "com.example.app");
        assert_eq!(uninstall.focused, ConfirmButton::Cancel);
        assert!(uninstall.irreversible);
        assert_eq!(uninstall.device_serial, "SER1");
        assert!(uninstall.target.contains("com.example.app"));
        assert!(uninstall.consequence.contains("data"));
        assert!(uninstall.consequence.contains("cannot be undone"));

        let debloat = App::dialog_debloat("SER1", "com.miui.securitycenter");
        assert!(!debloat.irreversible);
        assert!(debloat.consequence.contains("this user only"));
        assert!(debloat.consequence.contains("restored"));
        assert!(debloat.consequence.contains("Apps"));

        let tweak = App::dialog_tweak(
            "SER1",
            TweakKind::DontKeepActivities,
            TweakTarget::Toggle(true),
        );
        assert!(tweak.consequence.contains("unsaved screen state"));
        assert!(tweak.consequence.contains("discarded"));
        assert!(tweak.target.contains("always_finish_activities"));

        let reset = App::dialog_reset_tweaks("SER1");
        assert!(reset.consequence.contains("defaults"));
        assert!(
            reset
                .consequence
                .contains("MIUI Optimization is not changed")
        );

        let miui = App::dialog_miui_optimization("SER1", OptimizationValue::Disabled);
        assert!(miui.target.contains("miui_optimization"));
        assert!(miui.target.contains("disabled"));
        assert!(miui.consequence.contains("reboot"));
        assert!(
            miui.consequence
                .contains("USB debugging (Security settings)")
        );
        assert_eq!(miui.focused, ConfirmButton::Cancel);

        let packages = vec![
            "com.xiaomi.mipicks".to_string(),
            "com.xiaomi.glgm".to_string(),
        ];
        let preset = App::dialog_apply_preset("SER1", PresetCategory::GetAppsPromos, &packages);
        assert_eq!(preset.packages, packages);
        for package in &packages {
            assert!(preset.target.contains(package));
        }
        assert!(preset.consequence.contains("this user only"));
        assert!(preset.consequence.contains("restored"));
    }

    #[test]
    fn confirmation_toggles_focus_and_cancel_sends_nothing() {
        let runner = Arc::new(TestRunner::miui());
        let runner_dyn: Arc<dyn AdbRunner> = runner.clone();
        let mut app = App::new(runner_dyn);
        wait_idle(&mut app);
        select_first(&mut app);
        // Select the user app (first entry in filtered list).
        assert_eq!(app.selected_app().unwrap().package, "com.example.app");
        app.handle_key(Key::Char('u'));
        let dialog = app.confirmation().expect("uninstall dialog");
        assert_eq!(dialog.focused, ConfirmButton::Cancel);
        assert!(matches!(
            dialog.action,
            ConfirmAction::UninstallUserApp { .. }
        ));
        let before = runner.calls().len();
        app.handle_key(Key::Right);
        assert_eq!(app.confirmation().unwrap().focused, ConfirmButton::Confirm);
        app.handle_key(Key::Left);
        assert_eq!(app.confirmation().unwrap().focused, ConfirmButton::Cancel);
        app.handle_key(Key::Esc);
        assert!(app.confirmation().is_none());
        assert!(!app.is_busy());
        assert_eq!(runner.calls().len(), before);

        // Default focused Cancel: Enter closes without command.
        app.handle_key(Key::Char('u'));
        app.handle_key(Key::Enter);
        assert!(app.confirmation().is_none());
        assert!(!app.is_busy());
        assert_eq!(runner.calls().len(), before);

        // Tab switches to Confirm and Enter dispatches the mutation.
        app.handle_key(Key::Char('u'));
        app.handle_key(Key::Tab);
        assert_eq!(app.confirmation().unwrap().focused, ConfirmButton::Confirm);
        app.handle_key(Key::Enter);
        assert!(app.is_busy());
        assert!(app.busy_text().unwrap().contains("com.example.app"));
        wait_idle(&mut app);
        assert_eq!(app.status().unwrap().kind, StatusKind::Success);
    }

    #[test]
    fn optimize_tweak_cycle_and_reset_confirmation() {
        let mut app = app_with(TestRunner::miui());
        select_first(&mut app);
        app.handle_key(Key::Tab);
        wait_idle(&mut app);
        assert_eq!(app.screen(), Screen::Optimize);
        assert!(app.optimize_stats().is_some());
        assert_eq!(
            app.optimize_selected_tweak(),
            Some(TweakKind::WindowAnimationScale)
        );

        // Window animation is 1x, so the next value is off (0x).
        app.handle_key(Key::Enter);
        let dialog = app.confirmation().unwrap();
        assert!(matches!(
            dialog.action,
            ConfirmAction::ChangeTweak {
                kind: TweakKind::WindowAnimationScale,
                target: TweakTarget::AnimationScale(AnimationScale::Off),
            }
        ));
        app.handle_key(Key::Esc);
        assert!(app.confirmation().is_none());

        // Toggle currently on -> offered change is off.
        for _ in 0..3 {
            app.handle_key(Key::Down);
        }
        assert_eq!(
            app.optimize_selected_tweak(),
            Some(TweakKind::StayAwakeWhileCharging)
        );
        app.handle_key(Key::Enter);
        assert!(matches!(
            app.confirmation().unwrap().action,
            ConfirmAction::ChangeTweak {
                kind: TweakKind::StayAwakeWhileCharging,
                target: TweakTarget::Toggle(false),
            }
        ));
        app.handle_key(Key::Esc);

        app.handle_key(Key::Char('x'));
        assert!(matches!(
            app.confirmation().unwrap().action,
            ConfirmAction::ResetTweaks
        ));
    }

    #[test]
    fn changing_device_clears_all_device_scoped_state() {
        let mut app = app_with(TestRunner::miui());
        select_first(&mut app);
        app.handle_key(Key::Char('/'));
        app.handle_key(Key::Char('c'));
        app.handle_key(Key::Enter);
        assert!(app.apps_inventory().is_some());
        assert_eq!(app.screen(), Screen::Apps);
        app.handle_key(Key::Char('d'));
        assert_eq!(app.screen(), Screen::Picker);
        assert!(app.selected_device().is_none());
        assert!(app.apps_inventory().is_none());
        assert!(app.rom_info().is_none());
        assert_eq!(app.apps_query(), "");
        wait_idle(&mut app);
        assert_eq!(app.picker_devices().len(), 2);
    }

    #[test]
    fn busy_blocks_second_actions_and_quit_until_finished() {
        let mut app = app_with(TestRunner::miui());
        select_first(&mut app);
        app.handle_key(Key::Tab);
        wait_idle(&mut app);
        app.handle_key(Key::Char('c')); // trim confirmation
        app.handle_key(Key::Tab);
        app.handle_key(Key::Enter);
        assert!(app.is_busy());
        let busy_before = app.busy_text().unwrap().to_string();
        // While busy, hotkeys are ignored and quit is blocked with a notice.
        app.handle_key(Key::Char('b'));
        assert!(app.confirmation().is_none());
        assert_eq!(app.busy_text(), Some(busy_before.as_str()));
        app.handle_key(Key::Char('q'));
        assert!(!app.should_quit());
        assert!(
            app.status()
                .unwrap()
                .message
                .contains("waiting for action to finish")
        );
        wait_idle(&mut app);
        app.handle_key(Key::Char('q'));
        assert!(app.should_quit());
    }

    #[test]
    fn picker_without_selected_device_cannot_open_apps_optimize_or_miui() {
        let runner = Arc::new(TestRunner::miui());
        let dyn_runner: Arc<dyn AdbRunner> = runner.clone();
        let mut app = App::new(dyn_runner);
        wait_idle(&mut app);
        assert_eq!(app.screen(), Screen::Picker);
        let calls_before = runner.calls().len();

        for key in [
            Key::Char('a'),
            Key::Char('o'),
            Key::Char('m'),
            Key::Char('u'),
            Key::Char('r'),
            Key::Char('c'),
            Key::Char('b'),
            Key::Char('x'),
        ] {
            app.handle_key(key);
            assert_eq!(app.screen(), Screen::Picker);
            assert!(app.selected_device().is_none());
            assert!(app.confirmation().is_none());
        }

        // Attempting Enter on the unauthorized second device also cannot open
        // any device screen or start an action.
        app.handle_key(Key::Down);
        app.handle_key(Key::Enter);
        assert!(!app.is_busy());
        assert_eq!(app.screen(), Screen::Picker);
        assert!(app.selected_device().is_none());
        assert!(app.apps_inventory().is_none());
        assert!(app.optimize_stats().is_none());
        assert!(app.optimize_tweaks().is_none());
        assert!(app.miui_optimization().is_none());
        app.handle_key(Key::Char('R'));
        wait_idle(&mut app);
        assert_eq!(app.screen(), Screen::Picker);
        assert!(app.selected_device().is_none());
        for call in &runner.calls()[calls_before..] {
            assert_eq!(
                call,
                &vec!["devices".to_string(), "-l".to_string()],
                "unexpected device command before selection: {call:?}"
            );
        }
    }

    #[test]
    fn history_is_bounded_to_200_entries_newest_last() {
        let mut app = app_with(TestRunner::miui());
        assert!(app.history().is_empty());
        for index in 0..(HISTORY_LIMIT + 5) {
            app.set_status(StatusBanner::info(format!("entry {index}")));
        }
        assert_eq!(app.history().len(), HISTORY_LIMIT);
        assert_eq!(app.history()[0].message, "entry 5");
        let newest = format!("entry {}", HISTORY_LIMIT + 4);
        assert_eq!(app.history()[HISTORY_LIMIT - 1].message, newest);
        assert_eq!(
            app.status().map(|banner| banner.message.as_str()),
            Some(newest.as_str())
        );
    }

    #[test]
    fn hyperos_miui_panel_is_read_only_and_sends_no_commands_on_actions() {
        let runner = TestRunner::new(
            "[ro.mi.os.version.name]: [1.0.3.0.UNLMIXM]\n[ro.miui.ui.version.name]: [V14.0]\n[ro.miui.region]: [global]\n",
            "List of devices attached\nHYPER device model:Xiaomi\n",
        );
        let runner = Arc::new(runner);
        let runner_dyn: Arc<dyn AdbRunner> = runner.clone();
        let mut app = App::new(runner_dyn);
        wait_idle(&mut app);
        select_first(&mut app);
        assert_eq!(app.rom_info().unwrap().kind, miui::RomKind::HyperOs);
        assert!(app.miui_read_only());
        assert!(app.miui_notice().is_some());
        app.handle_key(Key::Tab);
        wait_idle(&mut app);
        app.handle_key(Key::Tab);
        wait_idle(&mut app);
        assert_eq!(app.screen(), Screen::Miui);
        assert!(!app.is_busy());
        let calls_before = runner.calls().len();
        app.handle_key(Key::Enter); // optimization row: disabled
        assert!(app.confirmation().is_none());
        app.handle_key(Key::Down); // category row
        app.handle_key(Key::Enter); // preview disabled
        assert_eq!(app.screen(), Screen::Miui);
        assert!(app.confirmation().is_none());
        app.handle_key(Key::Char('R'));
        assert!(!app.is_busy());
        assert_eq!(runner.calls().len(), calls_before);
        assert!(!app.key_hints_text().contains("Enter"));
    }
}
