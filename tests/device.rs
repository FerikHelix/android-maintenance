mod support;

use android_maintenance::adb::{AdbError, AdbRunner, CommandOutput, READ_TIMEOUT};
use android_maintenance::device::{
    Device, DeviceState, EMPTY_DEVICES_TEXT, NO_PERMISSIONS_GUIDANCE, OFFLINE_GUIDANCE,
    UNAUTHORIZED_GUIDANCE, UNKNOWN_STATE_GUIDANCE, current_user_argv, device_shell_argv,
    devices_argv, list_devices, parse_devices, resolve_current_user,
};
use std::sync::Mutex;
use std::time::Duration;
use support::FakeAdb;

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

const SAMPLE_OUTPUT: &str = "List of devices attached\r\n\
* daemon not running; starting now at tcp:5037\r\n\
* daemon started successfully\r\n\
R58M12345AB            device product:beyond1lte model:SM_G973F device:beyond1lte transport_id:1\r\n\
YQ123456               unauthorized transport_id:2\r\n\
emulator-5554          offline\r\n\
????????????           no permissions (user in plugdev group; are your udev rules wrong?); see [http://developer.android.com/tools/device.html]\r\n\
tvbox                  recovery transport_id:3\r\n\
\r\n";

#[test]
fn parse_devices_handles_states_extras_crlf_and_multiple_devices() {
    let devices = parse_devices(SAMPLE_OUTPUT).unwrap();
    assert_eq!(
        devices,
        vec![
            Device {
                serial: "R58M12345AB".to_string(),
                state: DeviceState::Device,
                model: Some("SM_G973F".to_string()),
            },
            Device {
                serial: "YQ123456".to_string(),
                state: DeviceState::Unauthorized,
                model: None,
            },
            Device {
                serial: "emulator-5554".to_string(),
                state: DeviceState::Offline,
                model: None,
            },
            Device {
                serial: "????????????".to_string(),
                state: DeviceState::NoPermissions,
                model: None,
            },
            Device {
                serial: "tvbox".to_string(),
                state: DeviceState::Unknown("recovery".to_string()),
                model: None,
            },
        ]
    );

    assert!(devices[0].is_selectable());
    assert!(!devices[1].is_selectable());
    assert!(!devices[2].is_selectable());
    assert!(!devices[3].is_selectable());
    assert!(!devices[4].is_selectable());

    assert_eq!(devices[0].state.label(), "device");
    assert_eq!(devices[1].state.label(), "unauthorized");
    assert_eq!(devices[2].state.label(), "offline");
    assert_eq!(devices[3].state.label(), "no permissions");
    assert_eq!(devices[4].state.label(), "recovery");
}

#[test]
fn only_authorized_devices_are_selectable() {
    let devices = parse_devices(
        "List of devices attached\n\
         AAA device\n\
         BBB unauthorized\n\
         CCC offline\n\
         DDD no permissions (missing udev rules)\n\
         EEE sideload\n",
    )
    .unwrap();
    let selectable: Vec<&str> = devices
        .iter()
        .filter(|device| device.is_selectable())
        .map(|device| device.serial.as_str())
        .collect();
    assert_eq!(selectable, vec!["AAA"]);
    assert_eq!(devices[0].state, DeviceState::Device);
    assert_eq!(devices[1].state, DeviceState::Unauthorized);
    assert_eq!(devices[2].state, DeviceState::Offline);
    assert_eq!(devices[3].state, DeviceState::NoPermissions);
    assert_eq!(
        devices[4].state,
        DeviceState::Unknown("sideload".to_string())
    );
}

#[test]
fn state_guidance_and_empty_text_match_spec() {
    assert_eq!(DeviceState::Device.guidance(), None);
    assert_eq!(
        DeviceState::Unauthorized.guidance(),
        Some(UNAUTHORIZED_GUIDANCE)
    );
    assert_eq!(DeviceState::Offline.guidance(), Some(OFFLINE_GUIDANCE));
    assert_eq!(
        DeviceState::NoPermissions.guidance(),
        Some(NO_PERMISSIONS_GUIDANCE)
    );
    assert_eq!(
        DeviceState::Unknown("weird".to_string()).guidance(),
        Some(UNKNOWN_STATE_GUIDANCE)
    );

    assert!(UNAUTHORIZED_GUIDANCE.contains("RSA"));
    assert!(UNAUTHORIZED_GUIDANCE.contains("phone"));
    assert!(OFFLINE_GUIDANCE.contains("Reconnect the USB"));
    assert!(NO_PERMISSIONS_GUIDANCE.contains("Reconnect the USB"));
    assert!(EMPTY_DEVICES_TEXT.contains("USB"));
    assert!(EMPTY_DEVICES_TEXT.contains("USB debugging"));
}

#[test]
fn parse_devices_empty_output_is_empty_list() {
    assert_eq!(parse_devices("").unwrap(), Vec::new());
    assert_eq!(
        parse_devices(
            "List of devices attached\n\
             * daemon not running; starting now at tcp:5037\n\
             * daemon started successfully\n"
        )
        .unwrap(),
        Vec::new()
    );
}

#[test]
fn parse_devices_malformed_line_returns_parse_error_with_context() {
    let output = "List of devices attached\nonly-serial-without-state\n";
    let err = parse_devices(output).unwrap_err();
    match err {
        AdbError::Parse {
            what,
            output: captured,
        } => {
            assert!(what.contains("only-serial-without-state"), "what: {what}");
            assert!(what.contains("missing state"), "what: {what}");
            assert_eq!(captured, output);
        }
        other => panic!("expected Parse, got {other:?}"),
    }
}

#[test]
fn parse_devices_ignores_unknown_extra_keys_and_finds_model_after_others() {
    let devices = parse_devices(
        "List of devices attached\n\
         SER1 device product:foo transport_id:4 model:Pixel_7\n\
         SER2 device transport_id:5\n",
    )
    .unwrap();
    assert_eq!(devices[0].model.as_deref(), Some("Pixel_7"));
    assert_eq!(devices[1].model, None);
}

#[test]
fn list_devices_uses_devices_dash_l_and_parses_output() {
    let fake = FakeAdb::with_responses([Ok(CommandOutput::success(SAMPLE_OUTPUT))]);
    let devices = list_devices(&fake).unwrap();
    assert_eq!(devices.len(), 5);
    assert_eq!(fake.recorded_calls(), vec![devices_argv()]);
    assert_eq!(devices_argv(), argv(&["devices", "-l"]));
}

#[test]
fn list_devices_propagates_command_failure_and_runner_errors() {
    let fake = FakeAdb::with_responses([Ok(CommandOutput {
        exit_code: 2,
        stdout: "partial".to_string(),
        stderr: "adb server failed".to_string(),
    })]);
    let err = list_devices(&fake).unwrap_err();
    assert_eq!(
        err,
        AdbError::CommandFailed {
            command: "devices -l".to_string(),
            exit: 2,
            stderr: "adb server failed".to_string(),
        }
    );

    let timeout = AdbError::Timeout {
        command: "devices -l".to_string(),
        timeout: READ_TIMEOUT,
    };
    let fake = FakeAdb::with_responses([Err(timeout.clone())]);
    assert_eq!(list_devices(&fake).unwrap_err(), timeout);
}

struct CaptureRunner {
    stdout: String,
    timeout: Mutex<Option<Duration>>,
}

impl CaptureRunner {
    fn new(stdout: &str) -> Self {
        Self {
            stdout: stdout.to_string(),
            timeout: Mutex::new(None),
        }
    }
}

impl AdbRunner for CaptureRunner {
    fn run(&self, _argv: &[String], timeout: Duration) -> Result<CommandOutput, AdbError> {
        *self.timeout.lock().unwrap() = Some(timeout);
        Ok(CommandOutput::success(self.stdout.clone()))
    }
}

#[test]
fn list_devices_and_current_user_use_read_timeout() {
    let runner = CaptureRunner::new("List of devices attached\n");
    list_devices(&runner).unwrap();
    assert_eq!(*runner.timeout.lock().unwrap(), Some(READ_TIMEOUT));

    let runner = CaptureRunner::new("10\n");
    assert_eq!(resolve_current_user(&runner, "SER1").unwrap(), 10);
    assert_eq!(*runner.timeout.lock().unwrap(), Some(READ_TIMEOUT));
}

#[test]
fn resolve_current_user_parses_resolved_user_and_pins_serial() {
    let fake = FakeAdb::with_responses([Ok(CommandOutput::success("10\n"))]);
    assert_eq!(resolve_current_user(&fake, "R58M123").unwrap(), 10);
    assert_eq!(
        fake.recorded_calls(),
        vec![argv(&["-s", "R58M123", "shell", "am", "get-current-user"])]
    );
    assert_eq!(
        current_user_argv("R58M123"),
        argv(&["-s", "R58M123", "shell", "am", "get-current-user"])
    );
}

#[test]
fn resolve_current_user_falls_back_to_zero_only_when_unsupported() {
    let unknown_command = FakeAdb::with_responses([Ok(CommandOutput {
        exit_code: 1,
        stdout: "Error: Unknown command: get-current-user\n".to_string(),
        stderr: String::new(),
    })]);
    assert_eq!(resolve_current_user(&unknown_command, "SER1").unwrap(), 0);
    assert_eq!(unknown_command.recorded_calls().len(), 1);

    let unknown_service =
        FakeAdb::with_responses([Ok(CommandOutput::failure(1, "Unknown service: activity\n"))]);
    assert_eq!(resolve_current_user(&unknown_service, "SER1").unwrap(), 0);
    assert_eq!(unknown_service.recorded_calls().len(), 1);

    let unsupported = FakeAdb::with_responses([Ok(CommandOutput::failure(
        1,
        "am get-current-user is not supported on this build\n",
    ))]);
    assert_eq!(resolve_current_user(&unsupported, "SER1").unwrap(), 0);
}

#[test]
fn resolve_current_user_propagates_other_failures_and_disconnect() {
    let fake = FakeAdb::with_responses([Ok(CommandOutput::failure(
        1,
        "java.lang.SecurityException: shell does not have permission\n",
    ))]);
    let err = resolve_current_user(&fake, "SER1").unwrap_err();
    assert_eq!(
        err,
        AdbError::CommandFailed {
            command: "-s SER1 shell am get-current-user".to_string(),
            exit: 1,
            stderr: "java.lang.SecurityException: shell does not have permission\n".to_string(),
        }
    );
    assert_eq!(
        fake.recorded_calls(),
        vec![argv(&["-s", "SER1", "shell", "am", "get-current-user"])]
    );

    let fake = FakeAdb::with_responses([Ok(CommandOutput::failure(
        1,
        "adb: error: device 'SER1' not found\n",
    ))]);
    assert_eq!(
        resolve_current_user(&fake, "SER1").unwrap_err(),
        AdbError::Disconnected {
            serial: "SER1".to_string()
        }
    );
}

#[test]
fn resolve_current_user_rejects_unparseable_output() {
    let fake = FakeAdb::with_responses([Ok(CommandOutput::success("not-a-number\n"))]);
    match resolve_current_user(&fake, "SER1").unwrap_err() {
        AdbError::Parse { what, output } => {
            assert_eq!(what, "current user id");
            assert_eq!(output, "not-a-number\n");
        }
        other => panic!("expected Parse, got {other:?}"),
    }
}

#[test]
fn device_shell_argv_prepends_serial_and_shell() {
    assert_eq!(
        device_shell_argv("SER123", &["pm", "list", "packages"]),
        argv(&["-s", "SER123", "shell", "pm", "list", "packages"])
    );
    let owned = vec!["settings".to_string(), "get".to_string()];
    assert_eq!(
        device_shell_argv("SER123", &owned),
        argv(&["-s", "SER123", "shell", "settings", "get"])
    );
}
