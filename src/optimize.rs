//! Optimization domain: storage/memory overview, cleanup actions, and reversible
//! device tweaks.

use crate::adb::{AdbError, AdbRunner, CommandOutput, MUTATION_TIMEOUT, READ_TIMEOUT, format_argv};

/// A device-reported metric that may be available or unavailable with an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Metric<T> {
    Available(T),
    Unavailable(String),
}

impl<T> Metric<T> {
    /// Returns the metric value when available.
    pub fn available(&self) -> Option<&T> {
        match self {
            Metric::Available(value) => Some(value),
            Metric::Unavailable(_) => None,
        }
    }

    /// Returns the unavailable error message, if any.
    pub fn error(&self) -> Option<&str> {
        match self {
            Metric::Available(_) => None,
            Metric::Unavailable(error) => Some(error),
        }
    }

    /// Whether the metric has a parsed value.
    pub fn is_available(&self) -> bool {
        matches!(self, Metric::Available(_))
    }
}

/// Internal storage usage, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageStats {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
}

/// RAM usage, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryStats {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
}

/// Storage and memory overview, each independently available or unavailable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceStats {
    pub storage: Metric<StorageStats>,
    pub memory: Metric<MemoryStats>,
}

fn shell_argv(serial: &str, command: &[&str]) -> Vec<String> {
    let mut argv = vec!["-s".to_string(), serial.to_string(), "shell".to_string()];
    argv.extend(command.iter().map(|part| (*part).to_string()));
    argv
}

fn parse_error(what: impl Into<String>, output: &str) -> AdbError {
    AdbError::Parse {
        what: what.into(),
        output: output.to_string(),
    }
}

fn combined_output(output: &CommandOutput) -> String {
    match (output.stderr.trim(), output.stdout.trim()) {
        ("", "") => String::new(),
        ("", stdout) => stdout.to_string(),
        (stderr, "") => stderr.to_string(),
        (stderr, stdout) => format!("{stderr}\n{stdout}"),
    }
}

/// Builds the pinned argv for reading internal storage usage.
pub fn storage_argv(serial: &str) -> Vec<String> {
    shell_argv(serial, &["df", "-k", "/data"])
}

/// Builds the pinned argv for reading `/proc/meminfo`.
pub fn memory_argv(serial: &str) -> Vec<String> {
    shell_argv(serial, &["cat", "/proc/meminfo"])
}

fn kib_to_bytes(kib: u64, what: &str, output: &str) -> Result<u64, AdbError> {
    kib.checked_mul(1024)
        .ok_or_else(|| parse_error(what, output))
}

/// Parses `df -k /data` output into byte counts.
///
/// Finds the data row by its `/data` mount point, tolerating wrapped rows and
/// extra columns by reading the size columns closest to the mount point.
pub fn parse_storage(output: &str) -> Result<StorageStats, AdbError> {
    const WHAT: &str = "df -k /data output";
    let tokens: Vec<&str> = output.split_whitespace().collect();
    let Some(mount_index) = tokens.iter().rposition(|token| *token == "/data") else {
        return Err(parse_error(WHAT, output));
    };
    let numbers: Vec<u64> = tokens[..mount_index]
        .iter()
        .filter_map(|token| token.parse::<u64>().ok())
        .collect();
    if numbers.len() < 2 {
        return Err(parse_error(WHAT, output));
    }
    // Typical rows have total, used, available before the use percentage. If a
    // variant has only total and available (or extra leading numeric columns),
    // the last two/three numbers still identify total and available.
    let (total_blocks, available_blocks) = if numbers.len() >= 3 {
        (numbers[numbers.len() - 3], numbers[numbers.len() - 1])
    } else {
        (numbers[0], numbers[1])
    };
    if total_blocks == 0 || available_blocks > total_blocks {
        return Err(parse_error(WHAT, output));
    }
    let total_bytes = kib_to_bytes(total_blocks, WHAT, output)?;
    let used_bytes = kib_to_bytes(total_blocks - available_blocks, WHAT, output)?;
    let available_bytes = kib_to_bytes(available_blocks, WHAT, output)?;
    Ok(StorageStats {
        total_bytes,
        used_bytes,
        available_bytes,
    })
}

fn parse_meminfo_kb(rest: &str, output: &str) -> Result<u64, AdbError> {
    const WHAT: &str = "cat /proc/meminfo output";
    let Some(first) = rest.split_whitespace().next() else {
        return Err(parse_error(WHAT, output));
    };
    first.parse::<u64>().map_err(|_| parse_error(WHAT, output))
}

/// Parses `/proc/meminfo` output into byte counts from `MemTotal` and
/// `MemAvailable`.
pub fn parse_memory(output: &str) -> Result<MemoryStats, AdbError> {
    const WHAT: &str = "cat /proc/meminfo output";
    let mut total_kb = None;
    let mut available_kb = None;
    for line in output.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        match key.trim() {
            "MemTotal" => total_kb = Some(parse_meminfo_kb(rest, output)?),
            "MemAvailable" => available_kb = Some(parse_meminfo_kb(rest, output)?),
            _ => {}
        }
    }
    let (Some(total_kb), Some(available_kb)) = (total_kb, available_kb) else {
        return Err(parse_error(WHAT, output));
    };
    if total_kb == 0 || available_kb > total_kb {
        return Err(parse_error(WHAT, output));
    }
    let total_bytes = kib_to_bytes(total_kb, WHAT, output)?;
    let used_bytes = kib_to_bytes(total_kb - available_kb, WHAT, output)?;
    let available_bytes = kib_to_bytes(available_kb, WHAT, output)?;
    Ok(MemoryStats {
        total_bytes,
        used_bytes,
        available_bytes,
    })
}

/// Formats a byte count in binary units, e.g. `1.5 GB`.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit_index = 0;
    while value >= 1024.0 && unit_index < UNITS.len() - 1 {
        value /= 1024.0;
        unit_index += 1;
    }
    format!("{value:.1} {}", UNITS[unit_index])
}

fn read_metric<T>(
    runner: &dyn AdbRunner,
    serial: &str,
    argv: Vec<String>,
    parse: fn(&str) -> Result<T, AdbError>,
) -> Result<Metric<T>, AdbError> {
    let output = runner.run(&argv, READ_TIMEOUT)?;
    if let Some(err) = output.disconnect_error(serial) {
        return Err(err);
    }
    if !output.is_success() {
        let err = AdbError::CommandFailed {
            command: format_argv(&argv),
            exit: output.exit_code,
            stderr: combined_output(&output),
        };
        return Ok(Metric::Unavailable(err.to_string()));
    }
    match parse(&output.stdout) {
        Ok(value) => Ok(Metric::Available(value)),
        Err(err) => Ok(Metric::Unavailable(err.to_string())),
    }
}

/// Reads internal storage usage, marking it unavailable when its output is
/// missing, malformed, or the command fails without disconnecting.
pub fn read_storage(
    runner: &dyn AdbRunner,
    serial: &str,
) -> Result<Metric<StorageStats>, AdbError> {
    read_metric(runner, serial, storage_argv(serial), parse_storage)
}

/// Reads RAM usage, marking it unavailable when its output is missing,
/// malformed, or the command fails without disconnecting.
pub fn read_memory(runner: &dyn AdbRunner, serial: &str) -> Result<Metric<MemoryStats>, AdbError> {
    read_metric(runner, serial, memory_argv(serial), parse_memory)
}

/// Reads storage and memory, keeping each metric's availability independent.
pub fn read_device_stats(runner: &dyn AdbRunner, serial: &str) -> Result<DeviceStats, AdbError> {
    let storage = read_storage(runner, serial)?;
    let memory = read_memory(runner, serial)?;
    Ok(DeviceStats { storage, memory })
}

/// Reads storage and memory for a refresh, converting per-metric runner
/// errors (timeouts, missing adb) into unavailable metrics with the error while
/// preserving a disconnect so the caller can route back to the picker.
pub fn read_device_stats_lenient(
    runner: &dyn AdbRunner,
    serial: &str,
) -> Result<(DeviceStats, Option<AdbError>), AdbError> {
    let mut first_error = None;
    let storage = match read_storage(runner, serial) {
        Ok(metric) => metric,
        Err(err @ AdbError::Disconnected { .. }) => return Err(err),
        Err(err) => {
            first_error.get_or_insert(err.clone());
            Metric::Unavailable(err.to_string())
        }
    };
    let memory = match read_memory(runner, serial) {
        Ok(metric) => metric,
        Err(err @ AdbError::Disconnected { .. }) => return Err(err),
        Err(err) => {
            first_error.get_or_insert(err.clone());
            Metric::Unavailable(err.to_string())
        }
    };
    Ok((DeviceStats { storage, memory }, first_error))
}

/// Builds the pinned argv for trimming app caches.
pub fn trim_caches_argv(serial: &str) -> Vec<String> {
    shell_argv(serial, &["pm", "trim-caches", "999G"])
}

/// Builds the pinned argv for stopping background apps.
pub fn stop_background_apps_argv(serial: &str) -> Vec<String> {
    shell_argv(serial, &["am", "kill-all"])
}

fn contains_failure_marker(text: &str) -> bool {
    ["Failure", "Error", "Exception"]
        .iter()
        .any(|marker| text.contains(marker))
}

fn ensure_clean(argv: &[String], serial: &str, output: &CommandOutput) -> Result<(), AdbError> {
    if let Some(err) = output.disconnect_error(serial) {
        return Err(err);
    }
    if !output.is_success() {
        return Err(AdbError::CommandFailed {
            command: format_argv(argv),
            exit: output.exit_code,
            stderr: combined_output(output),
        });
    }
    let combined = combined_output(output);
    if contains_failure_marker(&combined) {
        return Err(AdbError::CommandFailed {
            command: format_argv(argv),
            exit: output.exit_code,
            stderr: combined,
        });
    }
    Ok(())
}

fn run_mutation(runner: &dyn AdbRunner, argv: &[String], serial: &str) -> Result<(), AdbError> {
    let output = runner.run(argv, MUTATION_TIMEOUT)?;
    ensure_clean(argv, serial, &output)
}

/// Trims cached data across apps on the device.
pub fn trim_caches(runner: &dyn AdbRunner, serial: &str) -> Result<(), AdbError> {
    let argv = trim_caches_argv(serial);
    run_mutation(runner, &argv, serial)
}

/// Stops background apps on the device.
pub fn stop_background_apps(runner: &dyn AdbRunner, serial: &str) -> Result<(), AdbError> {
    let argv = stop_background_apps_argv(serial);
    run_mutation(runner, &argv, serial)
}

/// One of the reversible tweaks managed by the optimize screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TweakKind {
    WindowAnimationScale,
    TransitionAnimationScale,
    AnimatorDurationScale,
    StayAwakeWhileCharging,
    DontKeepActivities,
}

impl TweakKind {
    /// All managed tweaks in the order they are read and reset.
    pub const ALL: [TweakKind; 5] = [
        TweakKind::WindowAnimationScale,
        TweakKind::TransitionAnimationScale,
        TweakKind::AnimatorDurationScale,
        TweakKind::StayAwakeWhileCharging,
        TweakKind::DontKeepActivities,
    ];

    /// The global settings key for this tweak.
    pub fn key(self) -> &'static str {
        match self {
            TweakKind::WindowAnimationScale => "window_animation_scale",
            TweakKind::TransitionAnimationScale => "transition_animation_scale",
            TweakKind::AnimatorDurationScale => "animator_duration_scale",
            TweakKind::StayAwakeWhileCharging => "stay_on_while_plugged_in",
            TweakKind::DontKeepActivities => "always_finish_activities",
        }
    }

    /// Human-readable name for the tweak.
    pub fn label(self) -> &'static str {
        match self {
            TweakKind::WindowAnimationScale => "Window animation scale",
            TweakKind::TransitionAnimationScale => "Transition animation scale",
            TweakKind::AnimatorDurationScale => "Animator duration scale",
            TweakKind::StayAwakeWhileCharging => "Stay awake while charging",
            TweakKind::DontKeepActivities => "Don't keep activities",
        }
    }

    /// Whether this tweak is one of the three animation scales.
    pub fn is_animation_scale(self) -> bool {
        matches!(
            self,
            TweakKind::WindowAnimationScale
                | TweakKind::TransitionAnimationScale
                | TweakKind::AnimatorDurationScale
        )
    }

    /// The default reset value shown in the UI.
    pub fn default_value(self) -> TweakValue {
        if self.is_animation_scale() {
            TweakValue::AnimationScale(1.0)
        } else {
            TweakValue::Off
        }
    }

    /// The raw settings value written by Reset tweaks.
    pub fn default_setting_value(self) -> &'static str {
        if self.is_animation_scale() { "1" } else { "0" }
    }
}

/// Allowed animation scale values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationScale {
    Off,
    Half,
    One,
}

impl AnimationScale {
    /// Allowed values in ascending order.
    pub const ALL: [AnimationScale; 3] = [
        AnimationScale::Off,
        AnimationScale::Half,
        AnimationScale::One,
    ];

    /// The value written to the device.
    pub fn setting_value(self) -> &'static str {
        match self {
            AnimationScale::Off => "0",
            AnimationScale::Half => "0.5",
            AnimationScale::One => "1",
        }
    }

    /// Numeric value of the scale.
    pub fn value(self) -> f64 {
        match self {
            AnimationScale::Off => 0.0,
            AnimationScale::Half => 0.5,
            AnimationScale::One => 1.0,
        }
    }

    /// Display label, e.g. `0.5x`.
    pub fn label(self) -> &'static str {
        match self {
            AnimationScale::Off => "0x",
            AnimationScale::Half => "0.5x",
            AnimationScale::One => "1x",
        }
    }

    /// Parses an allowed setting value.
    pub fn parse(input: &str) -> Option<Self> {
        let value = input.trim().parse::<f64>().ok()?;
        Self::ALL
            .into_iter()
            .find(|scale| (scale.value() - value).abs() < 1e-9)
    }
}

/// A parsed value of a device tweak.
#[derive(Debug, Clone, PartialEq)]
pub enum TweakValue {
    AnimationScale(f64),
    On,
    Off,
}

impl TweakValue {
    /// Human-readable value for display.
    pub fn display(&self) -> String {
        match self {
            TweakValue::AnimationScale(value) => {
                format!("{}x", format_number(*value))
            }
            TweakValue::On => "On".to_string(),
            TweakValue::Off => "Off".to_string(),
        }
    }

    /// The boolean state for the toggle tweaks.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            TweakValue::On => Some(true),
            TweakValue::Off => Some(false),
            TweakValue::AnimationScale(_) => None,
        }
    }

    /// The numeric scale for the animation tweaks.
    pub fn as_animation_scale(&self) -> Option<f64> {
        match self {
            TweakValue::AnimationScale(value) => Some(*value),
            TweakValue::On | TweakValue::Off => None,
        }
    }
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value}")
    }
}

/// The five managed tweaks with per-tweak availability.
#[derive(Debug, Clone, PartialEq)]
pub struct Tweaks {
    pub window_animation_scale: Metric<TweakValue>,
    pub transition_animation_scale: Metric<TweakValue>,
    pub animator_duration_scale: Metric<TweakValue>,
    pub stay_awake_while_charging: Metric<TweakValue>,
    pub dont_keep_activities: Metric<TweakValue>,
}

impl Tweaks {
    /// Gets a tweak's metric by kind.
    pub fn get(&self, kind: TweakKind) -> &Metric<TweakValue> {
        match kind {
            TweakKind::WindowAnimationScale => &self.window_animation_scale,
            TweakKind::TransitionAnimationScale => &self.transition_animation_scale,
            TweakKind::AnimatorDurationScale => &self.animator_duration_scale,
            TweakKind::StayAwakeWhileCharging => &self.stay_awake_while_charging,
            TweakKind::DontKeepActivities => &self.dont_keep_activities,
        }
    }

    /// All tweak entries in [`TweakKind::ALL`] order.
    pub fn entries(&self) -> [(TweakKind, &Metric<TweakValue>); 5] {
        [
            (
                TweakKind::WindowAnimationScale,
                &self.window_animation_scale,
            ),
            (
                TweakKind::TransitionAnimationScale,
                &self.transition_animation_scale,
            ),
            (
                TweakKind::AnimatorDurationScale,
                &self.animator_duration_scale,
            ),
            (
                TweakKind::StayAwakeWhileCharging,
                &self.stay_awake_while_charging,
            ),
            (TweakKind::DontKeepActivities, &self.dont_keep_activities),
        ]
    }
}

/// Builds the pinned argv for reading a tweak setting.
pub fn tweak_read_argv(serial: &str, kind: TweakKind) -> Vec<String> {
    shell_argv(serial, &["settings", "get", "global", kind.key()])
}

/// Builds the pinned argv for writing a tweak setting.
pub fn tweak_write_argv(serial: &str, kind: TweakKind, value: &str) -> Vec<String> {
    shell_argv(serial, &["settings", "put", "global", kind.key(), value])
}

/// Parses a `settings get global <key>` output value for the tweak.
pub fn parse_tweak_value(kind: TweakKind, output: &str) -> Result<TweakValue, AdbError> {
    let trimmed = output.trim();
    let what = format!("{} setting", kind.key());
    if kind.is_animation_scale() {
        let value = trimmed
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or_else(|| parse_error(what, output))?;
        Ok(TweakValue::AnimationScale(value))
    } else {
        let value = trimmed
            .parse::<i64>()
            .map_err(|_| parse_error(what, output))?;
        if value != 0 {
            Ok(TweakValue::On)
        } else {
            Ok(TweakValue::Off)
        }
    }
}

/// Reads and parses one tweak. Non-zero command failures and unparseable
/// values become an unavailable metric; disconnects and runner errors
/// propagate.
pub fn read_tweak(
    runner: &dyn AdbRunner,
    serial: &str,
    kind: TweakKind,
) -> Result<Metric<TweakValue>, AdbError> {
    let argv = tweak_read_argv(serial, kind);
    let output = runner.run(&argv, READ_TIMEOUT)?;
    if let Some(err) = output.disconnect_error(serial) {
        return Err(err);
    }
    if !output.is_success() {
        let err = AdbError::CommandFailed {
            command: format_argv(&argv),
            exit: output.exit_code,
            stderr: combined_output(&output),
        };
        return Ok(Metric::Unavailable(err.to_string()));
    }
    match parse_tweak_value(kind, &output.stdout) {
        Ok(value) => Ok(Metric::Available(value)),
        Err(err) => Ok(Metric::Unavailable(err.to_string())),
    }
}

/// Reads all five tweaks, keeping each tweak's availability independent.
pub fn read_tweaks(runner: &dyn AdbRunner, serial: &str) -> Result<Tweaks, AdbError> {
    let window_animation_scale = read_tweak(runner, serial, TweakKind::WindowAnimationScale)?;
    let transition_animation_scale =
        read_tweak(runner, serial, TweakKind::TransitionAnimationScale)?;
    let animator_duration_scale = read_tweak(runner, serial, TweakKind::AnimatorDurationScale)?;
    let stay_awake_while_charging = read_tweak(runner, serial, TweakKind::StayAwakeWhileCharging)?;
    let dont_keep_activities = read_tweak(runner, serial, TweakKind::DontKeepActivities)?;
    Ok(Tweaks {
        window_animation_scale,
        transition_animation_scale,
        animator_duration_scale,
        stay_awake_while_charging,
        dont_keep_activities,
    })
}

fn set_metric(tweaks: &mut Tweaks, kind: TweakKind, metric: Metric<TweakValue>) {
    match kind {
        TweakKind::WindowAnimationScale => tweaks.window_animation_scale = metric,
        TweakKind::TransitionAnimationScale => tweaks.transition_animation_scale = metric,
        TweakKind::AnimatorDurationScale => tweaks.animator_duration_scale = metric,
        TweakKind::StayAwakeWhileCharging => tweaks.stay_awake_while_charging = metric,
        TweakKind::DontKeepActivities => tweaks.dont_keep_activities = metric,
    }
}

fn empty_tweaks(error: &str) -> Tweaks {
    Tweaks {
        window_animation_scale: Metric::Unavailable(error.to_string()),
        transition_animation_scale: Metric::Unavailable(error.to_string()),
        animator_duration_scale: Metric::Unavailable(error.to_string()),
        stay_awake_while_charging: Metric::Unavailable(error.to_string()),
        dont_keep_activities: Metric::Unavailable(error.to_string()),
    }
}

/// Reads all five tweaks for a refresh, converting per-tweak runner errors
/// (timeouts, missing adb) into unavailable metrics with the error and
/// continuing with the remaining tweaks. Disconnects propagate.
pub fn read_tweaks_lenient(
    runner: &dyn AdbRunner,
    serial: &str,
) -> Result<(Tweaks, Option<AdbError>), AdbError> {
    let mut first_error = None;
    let mut tweaks = empty_tweaks("not read");
    for kind in TweakKind::ALL {
        match read_tweak(runner, serial, kind) {
            Ok(metric) => set_metric(&mut tweaks, kind, metric),
            Err(err @ AdbError::Disconnected { .. }) => return Err(err),
            Err(err) => {
                first_error.get_or_insert(err.clone());
                set_metric(&mut tweaks, kind, Metric::Unavailable(err.to_string()));
            }
        }
    }
    Ok((tweaks, first_error))
}

fn write_setting(
    runner: &dyn AdbRunner,
    serial: &str,
    kind: TweakKind,
    value: &str,
) -> Result<(), AdbError> {
    let argv = tweak_write_argv(serial, kind, value);
    run_mutation(runner, &argv, serial)
}

/// Sets one animation scale tweak to an allowed value.
pub fn set_animation_scale(
    runner: &dyn AdbRunner,
    serial: &str,
    kind: TweakKind,
    scale: AnimationScale,
) -> Result<(), AdbError> {
    if !kind.is_animation_scale() {
        return Err(AdbError::Parse {
            what: format!("animation scale tweak {}", kind.key()),
            output: kind.key().to_string(),
        });
    }
    write_setting(runner, serial, kind, scale.setting_value())
}

/// Enables or disables stay-awake-while-charging (writes `7` or `0`).
pub fn set_stay_awake_while_charging(
    runner: &dyn AdbRunner,
    serial: &str,
    enabled: bool,
) -> Result<(), AdbError> {
    let value = if enabled { "7" } else { "0" };
    write_setting(runner, serial, TweakKind::StayAwakeWhileCharging, value)
}

/// Enables or disables don't-keep-activities (writes `1` or `0`).
pub fn set_dont_keep_activities(
    runner: &dyn AdbRunner,
    serial: &str,
    enabled: bool,
) -> Result<(), AdbError> {
    let value = if enabled { "1" } else { "0" };
    write_setting(runner, serial, TweakKind::DontKeepActivities, value)
}

/// A per-tweak failure collected during reset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TweakFailure {
    pub kind: TweakKind,
    pub message: String,
}

/// Result of resetting tweaks: per-tweak write/verification failures, the
/// re-read values, and any runner error during the final re-read.
#[derive(Debug, Clone, PartialEq)]
pub struct ResetTweaksReport {
    pub failures: Vec<TweakFailure>,
    pub tweaks: Tweaks,
    pub reread_error: Option<AdbError>,
}

impl ResetTweaksReport {
    /// Whether every default write succeeded and re-read as the default.
    pub fn all_succeeded(&self) -> bool {
        self.failures.is_empty() && self.reread_error.is_none()
    }
}

/// Writes all tweak defaults sequentially, collecting per-tweak failures and
/// never stopping early except on a hard device error during writes, then
/// re-reads all five tweaks from the device.
///
/// A failed final re-read does not discard write failures: unreadable tweaks
/// are marked unavailable, the read error is recorded, and values that do not
/// match the defaults after a successful write are recorded as failures.
///
/// This only touches the five managed global settings and never emits any
/// `miui_optimization` command.
pub fn reset_tweaks(runner: &dyn AdbRunner, serial: &str) -> Result<ResetTweaksReport, AdbError> {
    let mut failures = Vec::new();
    for kind in TweakKind::ALL {
        match write_setting(runner, serial, kind, kind.default_setting_value()) {
            Ok(()) => {}
            Err(err @ (AdbError::Disconnected { .. } | AdbError::AdbMissing(_))) => {
                return Err(err);
            }
            Err(err) => failures.push(TweakFailure {
                kind,
                message: err.to_string(),
            }),
        }
    }

    let mut tweaks = empty_tweaks("not read");
    let mut reread_error = None;
    for kind in TweakKind::ALL {
        match read_tweak(runner, serial, kind) {
            Ok(metric) => set_metric(&mut tweaks, kind, metric),
            Err(err) => {
                let message = err.to_string();
                set_metric(&mut tweaks, kind, Metric::Unavailable(message.clone()));
                let hard = matches!(err, AdbError::Disconnected { .. } | AdbError::AdbMissing(_));
                if reread_error.is_none() {
                    reread_error = Some(err.clone());
                }
                if hard {
                    for remaining in TweakKind::ALL {
                        if matches!(tweaks.get(remaining), Metric::Unavailable(existing) if existing == "not read")
                        {
                            set_metric(
                                &mut tweaks,
                                remaining,
                                Metric::Unavailable(message.clone()),
                            );
                        }
                    }
                    break;
                }
            }
        }
    }

    for kind in TweakKind::ALL {
        if failures.iter().any(|failure| failure.kind == kind) {
            continue;
        }
        let default = kind.default_value();
        match tweaks.get(kind) {
            Metric::Available(value) => {
                if *value != default {
                    failures.push(TweakFailure {
                        kind,
                        message: format!(
                            "write was accepted but device reports {} instead of default {}",
                            value.display(),
                            default.display()
                        ),
                    });
                }
            }
            Metric::Unavailable(error) => failures.push(TweakFailure {
                kind,
                message: format!("could not verify reset value: {error}"),
            }),
        }
    }

    Ok(ResetTweaksReport {
        failures,
        tweaks,
        reread_error,
    })
}
