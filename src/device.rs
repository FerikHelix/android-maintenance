//! Device enumeration, ADB state reporting, and device-scoped command helpers.

use crate::adb::{AdbError, AdbRunner, READ_TIMEOUT, format_argv};

/// Guidance shown when ADB reports no connected devices.
pub const EMPTY_DEVICES_TEXT: &str =
    "No devices connected. Connect a phone over USB and enable USB debugging.";
/// Guidance shown for an unauthorized device.
pub const UNAUTHORIZED_GUIDANCE: &str =
    "Accept the USB debugging RSA authorization prompt on the phone.";
/// Guidance shown for an offline device.
pub const OFFLINE_GUIDANCE: &str = "Reconnect the USB cable to bring the device online.";
/// Guidance shown when adb lacks permission to access the device.
pub const NO_PERMISSIONS_GUIDANCE: &str =
    "Reconnect the USB cable and check USB permissions on this computer.";
/// Guidance shown for an unrecognized ADB state.
pub const UNKNOWN_STATE_GUIDANCE: &str =
    "Unrecognized ADB state; reconnect the USB cable and refresh.";

/// Connection state reported by `adb devices -l`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceState {
    /// Authorized and ready for commands (`device`).
    Device,
    /// Waiting for the user to accept the RSA prompt (`unauthorized`).
    Unauthorized,
    /// Device is present but offline.
    Offline,
    /// Host lacks permission to access the device (`no permissions`).
    NoPermissions,
    /// Any other state reported by ADB.
    Unknown(String),
}

impl DeviceState {
    /// Raw state label suitable for display.
    pub fn label(&self) -> &str {
        match self {
            DeviceState::Device => "device",
            DeviceState::Unauthorized => "unauthorized",
            DeviceState::Offline => "offline",
            DeviceState::NoPermissions => "no permissions",
            DeviceState::Unknown(state) => state.as_str(),
        }
    }

    /// Only authorized devices may be selected as the command target.
    pub fn is_selectable(&self) -> bool {
        matches!(self, DeviceState::Device)
    }

    /// Per-state guidance for the device picker.
    pub fn guidance(&self) -> Option<&'static str> {
        match self {
            DeviceState::Device => None,
            DeviceState::Unauthorized => Some(UNAUTHORIZED_GUIDANCE),
            DeviceState::Offline => Some(OFFLINE_GUIDANCE),
            DeviceState::NoPermissions => Some(NO_PERMISSIONS_GUIDANCE),
            DeviceState::Unknown(_) => Some(UNKNOWN_STATE_GUIDANCE),
        }
    }
}

/// One device reported by `adb devices -l`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub serial: String,
    pub state: DeviceState,
    pub model: Option<String>,
}

impl Device {
    /// Whether this device can be selected as the command target.
    pub fn is_selectable(&self) -> bool {
        self.state.is_selectable()
    }

    /// Guidance for this device's state, if any.
    pub fn guidance(&self) -> Option<&'static str> {
        self.state.guidance()
    }
}

/// Argument vector for listing devices: `adb devices -l`.
pub fn devices_argv() -> Vec<String> {
    vec!["devices".to_string(), "-l".to_string()]
}

/// Build a device-scoped shell argument vector: `-s <serial> shell <args...>`.
pub fn device_shell_argv<S: AsRef<str>>(serial: &str, shell_args: &[S]) -> Vec<String> {
    let mut argv = vec!["-s".to_string(), serial.to_string(), "shell".to_string()];
    argv.extend(shell_args.iter().map(|arg| arg.as_ref().to_string()));
    argv
}

/// Argument vector for reading the current Android user id.
pub fn current_user_argv(serial: &str) -> Vec<String> {
    device_shell_argv(serial, &["am", "get-current-user"])
}

/// Parse `adb devices -l` output into devices.
///
/// Header lines, daemon startup notices, and blank lines are ignored. Any
/// other non-empty line must contain at least a serial and a state.
pub fn parse_devices(output: &str) -> Result<Vec<Device>, AdbError> {
    let mut devices = Vec::new();
    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.is_empty()
            || line.starts_with('*')
            || line.eq_ignore_ascii_case("List of devices attached")
        {
            continue;
        }

        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 2 {
            return Err(AdbError::Parse {
                what: format!("adb devices -l line missing state: `{line}`"),
                output: output.to_string(),
            });
        }

        let serial = tokens[0];
        let (state, extras_start) = if tokens[1] == "no" && tokens.get(2) == Some(&"permissions") {
            (DeviceState::NoPermissions, 3)
        } else {
            let state = match tokens[1] {
                "device" => DeviceState::Device,
                "unauthorized" => DeviceState::Unauthorized,
                "offline" => DeviceState::Offline,
                other => DeviceState::Unknown(other.to_string()),
            };
            (state, 2)
        };

        let mut model = None;
        for token in &tokens[extras_start.min(tokens.len())..] {
            if let Some((key, value)) = token.split_once(':')
                && key == "model"
                && !value.is_empty()
            {
                model = Some(value.to_string());
                break;
            }
        }

        devices.push(Device {
            serial: serial.to_string(),
            state,
            model,
        });
    }
    Ok(devices)
}

/// List connected devices by running `adb devices -l`.
pub fn list_devices(runner: &dyn AdbRunner) -> Result<Vec<Device>, AdbError> {
    let argv = devices_argv();
    let output = runner.run(&argv, READ_TIMEOUT)?;
    if !output.is_success() {
        return Err(AdbError::CommandFailed {
            command: format_argv(&argv),
            exit: output.exit_code,
            stderr: output.stderr,
        });
    }
    parse_devices(&output.stdout)
}

/// Resolve the current Android user id for the selected device.
///
/// Falls back to user `0` only when `am get-current-user` is unsupported.
/// Disconnect errors and all other failures are propagated.
pub fn resolve_current_user(runner: &dyn AdbRunner, serial: &str) -> Result<u32, AdbError> {
    let argv = current_user_argv(serial);
    let output = runner.run(&argv, READ_TIMEOUT)?;
    if !output.is_success() {
        if let Some(err) = output.disconnect_error(serial) {
            return Err(err);
        }
        if is_unsupported_current_user(&output) {
            return Ok(0);
        }
        return Err(AdbError::CommandFailed {
            command: format_argv(&argv),
            exit: output.exit_code,
            stderr: output.stderr,
        });
    }

    let trimmed = output.stdout.trim();
    trimmed.parse::<u32>().map_err(|_| AdbError::Parse {
        what: "current user id".to_string(),
        output: output.stdout.clone(),
    })
}

fn is_unsupported_current_user(output: &crate::adb::CommandOutput) -> bool {
    let text = format!("{}\n{}", output.stdout, output.stderr).to_ascii_lowercase();
    text.contains("unknown command")
        || text.contains("unknown service")
        || text.contains("unsupported")
        || text.contains("not supported")
}
