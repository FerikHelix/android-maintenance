//! Xiaomi MIUI domain: ROM detection, MIUI Optimization, and curated presets.

use std::collections::BTreeMap;

use crate::adb::{AdbError, AdbRunner, CommandOutput, MUTATION_TIMEOUT, READ_TIMEOUT, format_argv};
use crate::apps::{self, AppInventory};
use crate::device::device_shell_argv;
use crate::optimize::Metric;

/// MIUI Optimization secure settings key.
pub const OPTIMIZATION_KEY: &str = "miui_optimization";

/// Hint shown when the device rejects a MIUI Optimization write.
pub const USB_DEBUGGING_SECURITY_HINT: &str = "The phone may require enabling Developer options → \"USB debugging (Security settings)\" (a Xiaomi account may be required on some builds).";

/// Xiaomi ROM classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RomKind {
    /// MIUI with no HyperOS properties reported.
    Miui,
    /// HyperOS properties reported (takes precedence over MIUI properties).
    HyperOs,
    /// Neither MIUI nor HyperOS properties reported.
    NonXiaomi,
}

impl RomKind {
    /// User-facing label for the ROM kind.
    pub fn label(self) -> &'static str {
        match self {
            Self::Miui => "MIUI",
            Self::HyperOs => "HyperOS",
            Self::NonXiaomi => "Non-Xiaomi",
        }
    }

    /// Whether the device is a Xiaomi device running MIUI or HyperOS.
    pub fn is_xiaomi(self) -> bool {
        matches!(self, Self::Miui | Self::HyperOs)
    }

    /// Whether MIUI-only actions are enabled. HyperOS is read-only.
    pub fn actions_enabled(self) -> bool {
        matches!(self, Self::Miui)
    }
}

/// Detected Xiaomi ROM metadata for the selected device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RomInfo {
    pub kind: RomKind,
    pub version: String,
    pub region: String,
}

impl RomInfo {
    /// User-facing ROM label (`MIUI` or `HyperOS`).
    pub fn label(&self) -> &'static str {
        self.kind.label()
    }

    /// Whether the device is a Xiaomi device (MIUI or HyperOS).
    pub fn is_xiaomi(&self) -> bool {
        self.kind.is_xiaomi()
    }

    /// Whether MIUI-only actions are enabled for this device.
    pub fn actions_enabled(&self) -> bool {
        self.kind.actions_enabled()
    }
}

/// Builds the pinned argv for reading all device properties.
pub fn getprop_argv(serial: &str) -> Vec<String> {
    device_shell_argv(serial, &["getprop"])
}

/// Parses `getprop` `[key]: [value]` lines into a property map.
///
/// Lines that do not match the bracketed property format are ignored so
/// unrelated shell noise does not fail detection.
pub fn parse_getprop(output: &str) -> BTreeMap<String, String> {
    let mut props = BTreeMap::new();
    for raw_line in output.lines() {
        let line = raw_line.trim();
        let Some(rest) = line.strip_prefix('[') else {
            continue;
        };
        let Some(separator) = rest.find("]: [") else {
            continue;
        };
        let key = rest[..separator].trim();
        let value_part = &rest[separator + "]: [".len()..];
        let value = value_part.strip_suffix(']').unwrap_or(value_part).trim();
        props.insert(key.to_string(), value.to_string());
    }
    props
}

fn first_non_empty<'a>(props: &'a BTreeMap<String, String>, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| {
        props
            .get(*key)
            .map(String::as_str)
            .filter(|value| !value.is_empty())
    })
}

/// Parses `getprop` output into a ROM classification, version, and region.
///
/// HyperOS properties take precedence over MIUI properties. The version is the
/// raw name property, falling back to the code property, then `unknown`.
/// Region is the first non-empty region property, then `unknown`.
pub fn parse_rom_info(output: &str) -> RomInfo {
    let props = parse_getprop(output);
    let hyperos_name = first_non_empty(&props, &["ro.mi.os.version.name"]);
    let hyperos_code = first_non_empty(&props, &["ro.mi.os.version.code"]);
    let miui_name = first_non_empty(&props, &["ro.miui.ui.version.name"]);
    let miui_code = first_non_empty(&props, &["ro.miui.ui.version.code"]);

    let (kind, version) = if hyperos_name.is_some() || hyperos_code.is_some() {
        (
            RomKind::HyperOs,
            hyperos_name.or(hyperos_code).unwrap_or("unknown"),
        )
    } else if miui_name.is_some() || miui_code.is_some() {
        (RomKind::Miui, miui_name.or(miui_code).unwrap_or("unknown"))
    } else {
        (RomKind::NonXiaomi, "unknown")
    };

    let region = first_non_empty(
        &props,
        &[
            "ro.miui.build.region",
            "ro.miui.region",
            "ro.vendor.miui.region",
        ],
    )
    .unwrap_or("unknown");

    RomInfo {
        kind,
        version: version.to_string(),
        region: region.to_string(),
    }
}

/// Reads and classifies the ROM properties from the selected device.
///
/// Runner errors, disconnects, and non-zero exits return a typed error so the
/// controller can mark the MIUI information unavailable.
pub fn read_rom_info(runner: &dyn AdbRunner, serial: &str) -> Result<RomInfo, AdbError> {
    let argv = getprop_argv(serial);
    let output = runner.run(&argv, READ_TIMEOUT)?;
    if let Some(err) = output.disconnect_error(serial) {
        return Err(err);
    }
    output.ensure_success(&argv, serial)?;
    Ok(parse_rom_info(&output.stdout))
}

fn combined_output(output: &CommandOutput) -> String {
    let stdout = output.stdout.trim();
    let stderr = output.stderr.trim();
    match (stdout.is_empty(), stderr.is_empty()) {
        (true, true) => String::new(),
        (false, true) => stdout.to_string(),
        (true, false) => stderr.to_string(),
        (false, false) => format!("{stdout}\n{stderr}"),
    }
}

/// Parsed MIUI Optimization setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptimizationValue {
    Enabled,
    Disabled,
}

impl OptimizationValue {
    /// The raw setting value written to the device.
    pub fn setting_value(self) -> &'static str {
        match self {
            Self::Enabled => "1",
            Self::Disabled => "0",
        }
    }

    /// User-facing state label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Enabled => "enabled",
            Self::Disabled => "disabled",
        }
    }
}

/// Builds the pinned argv for reading MIUI Optimization.
pub fn optimization_read_argv(serial: &str) -> Vec<String> {
    device_shell_argv(serial, &["settings", "get", "secure", OPTIMIZATION_KEY])
}

/// Builds the pinned argv for writing MIUI Optimization.
pub fn optimization_write_argv(serial: &str, value: OptimizationValue) -> Vec<String> {
    device_shell_argv(
        serial,
        &[
            "settings",
            "put",
            "secure",
            OPTIMIZATION_KEY,
            value.setting_value(),
        ],
    )
}

/// Parses a `settings get secure miui_optimization` output value.
///
/// Only exactly `1` or `0` (after trimming) are valid.
pub fn parse_optimization_value(output: &str) -> Result<OptimizationValue, String> {
    match output.trim() {
        "1" => Ok(OptimizationValue::Enabled),
        "0" => Ok(OptimizationValue::Disabled),
        "" => Err("MIUI Optimization setting is empty".to_string()),
        other => Err(format!(
            "Unexpected MIUI Optimization value from device: {other:?}"
        )),
    }
}

/// Reads the current MIUI Optimization state.
///
/// Non-zero exits and unexpected values become `Metric::Unavailable` with the
/// error text; disconnects and runner errors propagate.
pub fn read_optimization(
    runner: &dyn AdbRunner,
    serial: &str,
) -> Result<Metric<OptimizationValue>, AdbError> {
    let argv = optimization_read_argv(serial);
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
    match parse_optimization_value(&output.stdout) {
        Ok(value) => Ok(Metric::Available(value)),
        Err(error) => Ok(Metric::Unavailable(error)),
    }
}

fn is_write_rejection(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "securityexception",
        "permission",
        "denial",
        "exception",
        "failure",
        "error",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

/// Result of writing MIUI Optimization and re-reading it from the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptimizationChange {
    pub requested: OptimizationValue,
    /// `None` when the write succeeded; otherwise the device message plus the
    /// USB debugging (Security settings) hint.
    pub write_error: Option<String>,
    /// The value re-read from the device after the write attempt.
    pub state: Metric<OptimizationValue>,
}

impl OptimizationChange {
    /// Whether the write command was accepted by the device.
    pub fn write_succeeded(&self) -> bool {
        self.write_error.is_none()
    }
}

/// Writes MIUI Optimization to the device and always re-reads the setting.
///
/// A rejected write (non-zero exit, a failure/security/permission marker in
/// the output, or a non-disconnect runner error such as a timeout) is returned
/// in `write_error` with the device message and the USB debugging (Security
/// settings) hint. The re-read happens after every write attempt. A failed
/// re-read becomes `Metric::Unavailable` with the read error; disconnects and
/// missing ADB propagate as `Err`.
pub fn change_optimization(
    runner: &dyn AdbRunner,
    serial: &str,
    value: OptimizationValue,
) -> Result<OptimizationChange, AdbError> {
    let argv = optimization_write_argv(serial, value);
    let write_error = match runner.run(&argv, MUTATION_TIMEOUT) {
        Ok(output) => {
            if let Some(err) = output.disconnect_error(serial) {
                return Err(err);
            }
            let message = combined_output(&output);
            let rejected = !output.is_success() || is_write_rejection(&message);
            if rejected {
                let detail = if message.is_empty() {
                    format!("write failed with exit code {}", output.exit_code)
                } else {
                    message
                };
                Some(format!("{detail}\nHint: {USB_DEBUGGING_SECURITY_HINT}"))
            } else {
                None
            }
        }
        Err(err @ (AdbError::Disconnected { .. } | AdbError::AdbMissing(_))) => return Err(err),
        Err(err) => Some(format!("{err}\nHint: {USB_DEBUGGING_SECURITY_HINT}")),
    };

    let state = match read_optimization(runner, serial) {
        Ok(state) => state,
        Err(err @ (AdbError::Disconnected { .. } | AdbError::AdbMissing(_))) => return Err(err),
        Err(err) => Metric::Unavailable(err.to_string()),
    };
    Ok(OptimizationChange {
        requested: value,
        write_error,
        state,
    })
}

/// A curated MIUI preset category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PresetCategory {
    AdsTelemetry,
    GetAppsPromos,
    OptionalStockApps,
}

impl PresetCategory {
    /// All categories in display order.
    pub const ALL: [PresetCategory; 3] = [
        PresetCategory::AdsTelemetry,
        PresetCategory::GetAppsPromos,
        PresetCategory::OptionalStockApps,
    ];

    /// Display name of the category.
    pub fn label(self) -> &'static str {
        match self {
            Self::AdsTelemetry => "Ads & telemetry",
            Self::GetAppsPromos => "GetApps & promos",
            Self::OptionalStockApps => "Optional stock apps",
        }
    }

    /// Curated entries in this category, in apply order.
    pub fn entries(self) -> &'static [PresetEntry] {
        match self {
            Self::AdsTelemetry => ADS_TELEMETRY,
            Self::GetAppsPromos => GETAPPS_PROMOS,
            Self::OptionalStockApps => OPTIONAL_STOCK_APPS,
        }
    }
}

/// One curated preset package and its human-readable label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresetEntry {
    pub package: &'static str,
    pub label: &'static str,
}

const ADS_TELEMETRY: &[PresetEntry] = &[
    PresetEntry {
        package: "com.miui.msa.global",
        label: "MSA (ads and tracking)",
    },
    PresetEntry {
        package: "com.miui.analytics",
        label: "MIUI Analytics",
    },
    PresetEntry {
        package: "com.miui.systemAdSolution",
        label: "MIUI system ad solution",
    },
];

const GETAPPS_PROMOS: &[PresetEntry] = &[
    PresetEntry {
        package: "com.xiaomi.mipicks",
        label: "GetApps",
    },
    PresetEntry {
        package: "com.xiaomi.glgm",
        label: "Games (Game Center)",
    },
    PresetEntry {
        package: "com.miui.android.fashiongallery",
        label: "Wallpaper Carousel",
    },
    PresetEntry {
        package: "com.miui.hybrid",
        label: "Quick Apps (Hybrid)",
    },
    PresetEntry {
        package: "com.miui.hybrid.accessory",
        label: "Quick Apps accessory",
    },
];

const OPTIONAL_STOCK_APPS: &[PresetEntry] = &[
    PresetEntry {
        package: "com.mi.globalbrowser",
        label: "Mi Browser",
    },
    PresetEntry {
        package: "com.miui.videoplayer",
        label: "Mi Video player",
    },
    PresetEntry {
        package: "com.miui.player",
        label: "Mi Music",
    },
    PresetEntry {
        package: "com.miui.fm",
        label: "Mi FM radio",
    },
    PresetEntry {
        package: "com.xiaomi.midrop",
        label: "Mi Drop / ShareMe",
    },
    PresetEntry {
        package: "com.xiaomi.scanner",
        label: "Mi Scanner",
    },
    PresetEntry {
        package: "com.miui.notes",
        label: "Mi Notes",
    },
    PresetEntry {
        package: "com.miui.weather2",
        label: "Mi Weather",
    },
];

/// All curated preset categories in display order.
pub fn categories() -> &'static [PresetCategory] {
    &PresetCategory::ALL
}

/// Curated entries of a category in apply order.
pub fn entries(category: PresetCategory) -> &'static [PresetEntry] {
    category.entries()
}

/// Package labels of a category in apply order.
pub fn labels(category: PresetCategory) -> Vec<&'static str> {
    category.entries().iter().map(|entry| entry.label).collect()
}

/// Display names of all preset categories in display order.
pub fn category_labels() -> Vec<&'static str> {
    categories()
        .iter()
        .map(|category| category.label())
        .collect()
}

/// Preview state of one curated package against the current inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewState {
    WillDebloat,
    AlreadyDebloated,
    NotOnDevice,
}

impl PreviewState {
    /// User-facing state label.
    pub fn label(self) -> &'static str {
        match self {
            Self::WillDebloat => "will debloat",
            Self::AlreadyDebloated => "already debloated (skipped)",
            Self::NotOnDevice => "not on this device (skipped)",
        }
    }

    /// Whether the package exists on the device in either active or
    /// restorable form.
    pub fn is_present(self) -> bool {
        !matches!(self, Self::NotOnDevice)
    }

    /// Whether applying the preset would debloat this package.
    pub fn will_debloat(self) -> bool {
        matches!(self, Self::WillDebloat)
    }
}

/// Preview row for one curated package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetPreviewRow {
    pub package: &'static str,
    pub label: &'static str,
    pub state: PreviewState,
}

/// Computed preview of a preset category against an inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryPreview {
    pub category: PresetCategory,
    pub rows: Vec<PresetPreviewRow>,
}

impl CategoryPreview {
    /// Number of curated packages present on the device (active or restorable).
    pub fn present_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|row| row.state.is_present())
            .count()
    }

    /// Number of curated packages that would be debloated.
    pub fn to_debloat_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|row| row.state.will_debloat())
            .count()
    }

    /// Number of curated packages already debloated/restorable.
    pub fn already_debloated_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|row| row.state == PreviewState::AlreadyDebloated)
            .count()
    }

    /// Whether the apply action is available (at least one package to debloat).
    pub fn apply_available(&self) -> bool {
        self.to_debloat_count() > 0
    }

    /// Packages that applying this category would debloat, in apply order.
    pub fn packages_to_debloat(&self) -> Vec<&'static str> {
        self.rows
            .iter()
            .filter(|row| row.state.will_debloat())
            .map(|row| row.package)
            .collect()
    }
}

/// Computes the preview for one category against the current inventory.
///
/// Active system packages are marked for debloat, restorable packages are
/// marked already debloated and skipped, and everything else is marked not on
/// this device and skipped.
pub fn preview_category(category: PresetCategory, inventory: &AppInventory) -> CategoryPreview {
    let rows = category
        .entries()
        .iter()
        .map(|entry| {
            let state = if inventory.contains_active_system(entry.package) {
                PreviewState::WillDebloat
            } else if inventory.contains_restorable(entry.package) {
                PreviewState::AlreadyDebloated
            } else {
                PreviewState::NotOnDevice
            };
            PresetPreviewRow {
                package: entry.package,
                label: entry.label,
                state,
            }
        })
        .collect();
    CategoryPreview { category, rows }
}

/// Computes previews for all curated categories in display order.
pub fn previews(inventory: &AppInventory) -> Vec<CategoryPreview> {
    categories()
        .iter()
        .map(|category| preview_category(*category, inventory))
        .collect()
}

/// Outcome of one curated package during preset apply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetOutcome {
    Success,
    Failed(String),
    Skipped(String),
    /// The package would have been debloated, but a hard error stopped the
    /// apply before it was attempted.
    NotAttempted,
}

/// Per-package result in a preset apply report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetPackageResult {
    pub package: &'static str,
    pub label: &'static str,
    pub outcome: PresetOutcome,
}

/// Progress event emitted before each package that will be debloated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetProgress {
    pub category: PresetCategory,
    pub package: &'static str,
    pub index: usize,
    pub total: usize,
    pub message: String,
}

/// Result of applying a preset category, including the refreshed inventory
/// when it could be read and any hard or refresh errors without discarding
/// per-package results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetApplyReport {
    pub category: PresetCategory,
    pub results: Vec<PresetPackageResult>,
    pub inventory: Option<AppInventory>,
    pub refresh_error: Option<AdbError>,
    pub abort_error: Option<AdbError>,
}

impl PresetApplyReport {
    /// Number of packages debloated successfully.
    pub fn success_count(&self) -> usize {
        self.results
            .iter()
            .filter(|result| matches!(result.outcome, PresetOutcome::Success))
            .count()
    }

    /// Number of packages whose debloat command failed.
    pub fn failure_count(&self) -> usize {
        self.results
            .iter()
            .filter(|result| matches!(result.outcome, PresetOutcome::Failed(_)))
            .count()
    }
}

fn package_failure_message(err: &AdbError) -> String {
    match err {
        AdbError::CommandFailed { stderr, .. } if !stderr.trim().is_empty() => {
            stderr.trim().to_string()
        }
        other => other.to_string(),
    }
}

/// Applies a curated preset category to the selected device.
///
/// Only packages that are active system apps in `current` are debloated, one
/// at a time in table order, using the existing per-user package debloat
/// command. Restorable and absent curated packages are recorded as skipped and
/// send no command. A package failure is recorded and the loop continues; a
/// disconnect or missing adb stops the loop but is returned in the report with
/// already completed results and remaining packages marked not attempted.
/// After the loop the app inventory is re-fetched; a refresh failure is
/// recorded in the report without discarding per-package results. No reboot
/// command is ever sent.
pub fn apply_preset<F>(
    runner: &dyn AdbRunner,
    serial: &str,
    user_id: u32,
    category: PresetCategory,
    current: &AppInventory,
    mut on_progress: F,
) -> PresetApplyReport
where
    F: FnMut(&PresetProgress),
{
    let preview = preview_category(category, current);
    let total = preview.to_debloat_count();
    let mut debloat_index = 0usize;
    let mut results = Vec::with_capacity(preview.rows.len());
    let mut abort_error = None;

    for (entry, row) in category.entries().iter().zip(preview.rows.iter()) {
        if abort_error.is_some() {
            let outcome = if row.state == PreviewState::WillDebloat {
                PresetOutcome::NotAttempted
            } else {
                PresetOutcome::Skipped(row.state.label().to_string())
            };
            results.push(PresetPackageResult {
                package: entry.package,
                label: entry.label,
                outcome,
            });
        } else if row.state == PreviewState::WillDebloat {
            debloat_index += 1;
            let progress = PresetProgress {
                category,
                package: entry.package,
                index: debloat_index,
                total,
                message: format!(
                    "Debloating {} ({}/{}): {}",
                    category.label(),
                    debloat_index,
                    total,
                    entry.package
                ),
            };
            on_progress(&progress);

            match apps::debloat_package(runner, serial, user_id, entry.package) {
                Ok(()) => results.push(PresetPackageResult {
                    package: entry.package,
                    label: entry.label,
                    outcome: PresetOutcome::Success,
                }),
                Err(err @ (AdbError::Disconnected { .. } | AdbError::AdbMissing(_))) => {
                    results.push(PresetPackageResult {
                        package: entry.package,
                        label: entry.label,
                        outcome: PresetOutcome::Failed(package_failure_message(&err)),
                    });
                    abort_error = Some(err);
                }
                Err(err) => results.push(PresetPackageResult {
                    package: entry.package,
                    label: entry.label,
                    outcome: PresetOutcome::Failed(package_failure_message(&err)),
                }),
            }
        } else {
            results.push(PresetPackageResult {
                package: entry.package,
                label: entry.label,
                outcome: PresetOutcome::Skipped(row.state.label().to_string()),
            });
        }
    }

    if abort_error.is_some() {
        return PresetApplyReport {
            category,
            results,
            inventory: None,
            refresh_error: None,
            abort_error,
        };
    }

    let (inventory, refresh_error) = match apps::fetch_inventory(runner, serial, user_id) {
        Ok(inventory) => (Some(inventory), None),
        Err(err) => (None, Some(err)),
    };
    PresetApplyReport {
        category,
        results,
        inventory,
        refresh_error,
        abort_error,
    }
}
