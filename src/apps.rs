//! App management domain: inventory, filtering, and package mutations.

use std::collections::BTreeSet;

use crate::adb::{AdbError, AdbRunner, CommandOutput, MUTATION_TIMEOUT, READ_TIMEOUT, format_argv};

/// The kind of an app entry in the inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppKind {
    User,
    System,
    Restorable,
}

impl AppKind {
    /// User-facing type label.
    pub fn label(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::System => "system",
            Self::Restorable => "restorable",
        }
    }
}

/// The type criterion of the app filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TypeFilter {
    #[default]
    All,
    User,
    System,
    Restorable,
}

impl TypeFilter {
    /// User-facing label for the active filter.
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::User => "user",
            Self::System => "system",
            Self::Restorable => "restorable",
        }
    }

    /// Cycle to the next filter type (all -> user -> system -> restorable -> all).
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::User,
            Self::User => Self::System,
            Self::System => Self::Restorable,
            Self::Restorable => Self::All,
        }
    }

    /// Whether an inventory entry of `kind` satisfies this filter.
    pub fn matches(self, kind: AppKind) -> bool {
        match self {
            Self::All => true,
            Self::User => kind == AppKind::User,
            Self::System => kind == AppKind::System,
            Self::Restorable => kind == AppKind::Restorable,
        }
    }
}

/// A package in the app inventory with its type label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    pub package: String,
    pub kind: AppKind,
}

/// Combined search-text and type filter for the app list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppFilter {
    pub query: String,
    pub type_filter: TypeFilter,
}

impl AppFilter {
    pub fn new(query: impl Into<String>, type_filter: TypeFilter) -> Self {
        Self {
            query: query.into(),
            type_filter,
        }
    }
}

/// Result of applying a filter to an inventory. Distinguishes an inventory
/// with no apps at all from a non-empty inventory that matched nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterResult {
    EmptyInventory,
    NoMatches {
        total_inventory: usize,
    },
    Matches {
        apps: Vec<AppEntry>,
        total_inventory: usize,
    },
}

impl FilterResult {
    /// The matching apps, empty when nothing matched or the inventory is empty.
    pub fn apps(&self) -> &[AppEntry] {
        match self {
            Self::Matches { apps, .. } => apps,
            Self::EmptyInventory | Self::NoMatches { .. } => &[],
        }
    }

    /// Number of apps matching the active filter.
    pub fn matched_count(&self) -> usize {
        self.apps().len()
    }

    /// Total number of apps in the underlying inventory.
    pub fn total_inventory(&self) -> usize {
        match self {
            Self::EmptyInventory => 0,
            Self::NoMatches { total_inventory }
            | Self::Matches {
                total_inventory, ..
            } => *total_inventory,
        }
    }

    /// Whether the inventory itself contained no apps.
    pub fn is_empty_inventory(&self) -> bool {
        matches!(self, Self::EmptyInventory)
    }
}

/// Typed inventory fetched from the device.
///
/// `restorable` is the uninstalled system package list minus the active system
/// package list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppInventory {
    pub user_apps: Vec<String>,
    pub system_apps: Vec<String>,
    pub restorable: Vec<String>,
}

impl AppInventory {
    /// All inventory entries in user, system, restorable order.
    pub fn entries(&self) -> Vec<AppEntry> {
        let mut entries = Vec::with_capacity(self.total_count());
        entries.extend(self.user_apps.iter().cloned().map(|package| AppEntry {
            package,
            kind: AppKind::User,
        }));
        entries.extend(self.system_apps.iter().cloned().map(|package| AppEntry {
            package,
            kind: AppKind::System,
        }));
        entries.extend(self.restorable.iter().cloned().map(|package| AppEntry {
            package,
            kind: AppKind::Restorable,
        }));
        entries
    }

    /// Total number of inventory entries.
    pub fn total_count(&self) -> usize {
        self.user_apps.len() + self.system_apps.len() + self.restorable.len()
    }

    pub fn is_empty(&self) -> bool {
        self.total_count() == 0
    }

    pub fn contains_user_app(&self, package: &str) -> bool {
        self.user_apps.iter().any(|entry| entry == package)
    }

    pub fn contains_active_system(&self, package: &str) -> bool {
        self.system_apps.iter().any(|entry| entry == package)
    }

    pub fn contains_restorable(&self, package: &str) -> bool {
        self.restorable.iter().any(|entry| entry == package)
    }
}

/// Apply the combined search and type filter to an inventory.
pub fn filter_apps(inventory: &AppInventory, filter: &AppFilter) -> FilterResult {
    let entries = inventory.entries();
    let total_inventory = entries.len();
    if total_inventory == 0 {
        return FilterResult::EmptyInventory;
    }
    let query = filter.query.trim().to_lowercase();
    let apps: Vec<AppEntry> = entries
        .into_iter()
        .filter(|entry| filter.type_filter.matches(entry.kind))
        .filter(|entry| query.is_empty() || entry.package.to_lowercase().contains(&query))
        .collect();
    if apps.is_empty() {
        FilterResult::NoMatches { total_inventory }
    } else {
        FilterResult::Matches {
            apps,
            total_inventory,
        }
    }
}

fn device_shell_argv(serial: &str, args: &[&str]) -> Vec<String> {
    let mut argv = Vec::with_capacity(3 + args.len());
    argv.push("-s".to_string());
    argv.push(serial.to_string());
    argv.push("shell".to_string());
    argv.extend(args.iter().map(|arg| (*arg).to_string()));
    argv
}

/// Device-scoped argv for listing active user-installed packages.
pub fn active_user_apps_argv(serial: &str, user_id: u32) -> Vec<String> {
    let user = user_id.to_string();
    device_shell_argv(serial, &["pm", "list", "packages", "--user", &user, "-3"])
}

/// Device-scoped argv for listing active system packages.
pub fn active_system_apps_argv(serial: &str, user_id: u32) -> Vec<String> {
    let user = user_id.to_string();
    device_shell_argv(serial, &["pm", "list", "packages", "--user", &user, "-s"])
}

/// Device-scoped argv for listing system packages not installed for the user,
/// including OEM-disabled packages and packages debloated for this user.
pub fn uninstalled_system_packages_argv(serial: &str, user_id: u32) -> Vec<String> {
    let user = user_id.to_string();
    device_shell_argv(
        serial,
        &["pm", "list", "packages", "--user", &user, "-s", "-u"],
    )
}

/// Device-scoped argv for uninstalling a user-installed app for one user.
pub fn user_uninstall_argv(serial: &str, user_id: u32, package: &str) -> Vec<String> {
    let user = user_id.to_string();
    device_shell_argv(serial, &["pm", "uninstall", "--user", &user, package])
}

/// Device-scoped argv for debloating a system app for one user only.
pub fn system_debloat_argv(serial: &str, user_id: u32, package: &str) -> Vec<String> {
    let user = user_id.to_string();
    device_shell_argv(serial, &["pm", "uninstall", "--user", &user, package])
}

/// Device-scoped argv for restoring an existing system package for one user.
pub fn restore_argv(serial: &str, user_id: u32, package: &str) -> Vec<String> {
    let user = user_id.to_string();
    device_shell_argv(
        serial,
        &[
            "cmd",
            "package",
            "install-existing",
            "--user",
            &user,
            package,
        ],
    )
}

/// Validate an Android package name: dot-separated non-empty segments, each
/// starting with an ASCII letter followed by ASCII alphanumerics or `_`.
fn is_valid_package_name(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    name.split('.').all(|segment| {
        let mut chars = segment.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        first.is_ascii_alphabetic() && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    })
}

/// Parse `pm list packages` output into sorted, deduplicated package names.
///
/// Blank lines (including CRLF line endings) are ignored. Any other non-empty
/// line that does not start with `package:` or whose package name is not valid
/// Android package syntax is a parse error.
pub fn parse_package_list(output: &str) -> Result<Vec<String>, AdbError> {
    let mut packages = Vec::new();
    for raw_line in output.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let Some(name) = line.strip_prefix("package:") else {
            return Err(AdbError::Parse {
                what: "package list".to_string(),
                output: output.to_string(),
            });
        };
        if !is_valid_package_name(name) {
            return Err(AdbError::Parse {
                what: "package list".to_string(),
                output: output.to_string(),
            });
        }
        packages.push(name.to_string());
    }
    packages.sort();
    packages.dedup();
    Ok(packages)
}

fn run_package_listing(
    runner: &dyn AdbRunner,
    argv: &[String],
    serial: &str,
) -> Result<Vec<String>, AdbError> {
    let output = runner.run(argv, READ_TIMEOUT)?;
    if let Some(err) = output.disconnect_error(serial) {
        return Err(err);
    }
    output.ensure_success(argv, serial)?;
    parse_package_list(&output.stdout)
}

/// Fetch the complete inventory for `user_id` on the selected device.
///
/// Runs the user-app, active-system, and uninstalled-system listing commands
/// and computes the restorable set as uninstalled system minus active system.
pub fn fetch_inventory(
    runner: &dyn AdbRunner,
    serial: &str,
    user_id: u32,
) -> Result<AppInventory, AdbError> {
    let user_apps = run_package_listing(runner, &active_user_apps_argv(serial, user_id), serial)?;
    let system_apps =
        run_package_listing(runner, &active_system_apps_argv(serial, user_id), serial)?;
    let uninstalled_system = run_package_listing(
        runner,
        &uninstalled_system_packages_argv(serial, user_id),
        serial,
    )?;

    let active_system: BTreeSet<&str> = system_apps.iter().map(String::as_str).collect();
    let restorable = uninstalled_system
        .into_iter()
        .filter(|package| !active_system.contains(package.as_str()))
        .collect();

    Ok(AppInventory {
        user_apps,
        system_apps,
        restorable,
    })
}

fn line_has_failure_marker(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("package ")
        || lower.starts_with("package:")
        || lower.starts_with("success")
    {
        return false;
    }
    if lower.starts_with("failure") || lower.starts_with("error") || lower.starts_with("exception")
    {
        return true;
    }
    if lower.contains("delete_failed") {
        return true;
    }
    lower.split_whitespace().any(|word| {
        let token = word.trim_matches(|ch: char| !ch.is_ascii_alphanumeric() && ch != '.');
        matches!(token, "failure" | "failed" | "error" | "exception")
            || token.ends_with(".exception")
            || token.ends_with("exception")
    })
}

fn has_failure_marker(text: &str) -> bool {
    text.lines().any(line_has_failure_marker)
}

fn device_message(output: &CommandOutput) -> String {
    let stdout = output.stdout.trim();
    let stderr = output.stderr.trim();
    match (stdout.is_empty(), stderr.is_empty()) {
        (true, true) => String::new(),
        (false, true) => stdout.to_string(),
        (true, false) => stderr.to_string(),
        (false, false) => format!("{stdout}\n{stderr}"),
    }
}

/// Interpret a mutation command's output.
///
/// Success requires exit code 0 and no line-level failure marker (case-
/// insensitive `Failure`, `DELETE_FAILED`, `Error`, `Exception`, or a Java
/// exception class) in stdout or stderr. Disconnect stderr maps to
/// `Disconnected`; other failures map to `CommandFailed` carrying the device's
/// message.
pub fn ensure_mutation_success(
    argv: &[String],
    serial: &str,
    output: &CommandOutput,
) -> Result<(), AdbError> {
    if let Some(err) = output.disconnect_error(serial) {
        return Err(err);
    }
    let reported_failure = has_failure_marker(&output.stdout) || has_failure_marker(&output.stderr);
    if output.is_success() && !reported_failure {
        return Ok(());
    }
    Err(AdbError::CommandFailed {
        command: format_argv(argv),
        exit: output.exit_code,
        stderr: device_message(output),
    })
}

/// Run a mutating app command with the mutation timeout and check its result.
pub fn run_mutation(runner: &dyn AdbRunner, argv: &[String], serial: &str) -> Result<(), AdbError> {
    let output = runner.run(argv, MUTATION_TIMEOUT)?;
    ensure_mutation_success(argv, serial, &output)
}

fn refuse_mutation(argv: &[String], message: String) -> AdbError {
    AdbError::CommandFailed {
        command: format_argv(argv),
        exit: -1,
        stderr: message,
    }
}

/// Uninstall a user-installed app for one user after confirming it is listed as
/// an active user app in the inventory.
pub fn uninstall_user_app(
    runner: &dyn AdbRunner,
    serial: &str,
    user_id: u32,
    inventory: &AppInventory,
    package: &str,
) -> Result<(), AdbError> {
    let argv = user_uninstall_argv(serial, user_id, package);
    if !inventory.contains_user_app(package) {
        return Err(refuse_mutation(
            &argv,
            format!("refusing to uninstall `{package}`: it is not an active user app"),
        ));
    }
    run_mutation(runner, &argv, serial)
}

/// Debloat a system app for one user only after confirming it is listed as an
/// active system app in the inventory.
pub fn debloat_system_app(
    runner: &dyn AdbRunner,
    serial: &str,
    user_id: u32,
    inventory: &AppInventory,
    package: &str,
) -> Result<(), AdbError> {
    let argv = system_debloat_argv(serial, user_id, package);
    if !inventory.contains_active_system(package) {
        return Err(refuse_mutation(
            &argv,
            format!("refusing to debloat `{package}`: it is not an active system app"),
        ));
    }
    run_mutation(runner, &argv, serial)
}

/// Restore a listed restorable system app for one user.
pub fn restore_system_app(
    runner: &dyn AdbRunner,
    serial: &str,
    user_id: u32,
    inventory: &AppInventory,
    package: &str,
) -> Result<(), AdbError> {
    let argv = restore_argv(serial, user_id, package);
    if !inventory.contains_restorable(package) {
        return Err(refuse_mutation(
            &argv,
            format!("refusing to restore `{package}`: it is not a restorable system app"),
        ));
    }
    run_mutation(runner, &argv, serial)
}

/// Debloat a curated system package for one user using the same per-user
/// command as app-management debloat. Intended for the MIUI preset module,
/// which only calls this for packages present in the active system inventory.
pub fn debloat_package(
    runner: &dyn AdbRunner,
    serial: &str,
    user_id: u32,
    package: &str,
) -> Result<(), AdbError> {
    let argv = system_debloat_argv(serial, user_id, package);
    run_mutation(runner, &argv, serial)
}
