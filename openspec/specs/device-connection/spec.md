# device-connection Specification

## Purpose

Lets the user find a connected Android phone over USB, understand its ADB state, and pin every maintenance action to one explicitly chosen, authorized device.

## Requirements

### Requirement: ADB availability check
Before offering device operations, the system SHALL locate an `adb` executable by checking, in order, the `ADB` environment variable, `adb` on `PATH`, `$ANDROID_HOME/platform-tools/adb`, `$ANDROID_SDK_ROOT/platform-tools/adb`, and `$HOME/Android/Sdk/platform-tools/adb`. When none is found or the executable cannot run, the system SHALL show an actionable error naming Android SDK platform-tools and SHALL NOT crash.

#### Scenario: adb found on PATH
- **WHEN** the app starts and `adb` is executable on `PATH`
- **THEN** the app proceeds to list connected devices

#### Scenario: adb missing everywhere
- **WHEN** the app starts and no checked location contains an executable `adb`
- **THEN** the app shows an error explaining that Android SDK platform-tools is required and how to point the app at it

#### Scenario: ADB environment override
- **WHEN** the `ADB` environment variable points to an executable `adb`
- **THEN** the app uses that executable instead of other candidates

### Requirement: Device enumeration with states
The system SHALL list every device reported by ADB with its serial and connection state, including authorized (`device`), `unauthorized`, `offline`, and `no permissions`, and SHALL treat unrecognized states as unknown. Each state SHALL be displayed with guidance: accepting the RSA prompt on the phone for `unauthorized`, reconnecting USB for `offline` and `no permissions`, and enabling USB debugging when the list is empty.

#### Scenario: Several devices attached
- **WHEN** ADB reports two devices, one `device` and one `unauthorized`
- **THEN** the picker lists both serials with their states and only the authorized one is selectable

#### Scenario: No devices attached
- **WHEN** ADB reports no devices
- **THEN** the picker shows an empty state that tells the user to connect a phone over USB and enable USB debugging

#### Scenario: Unauthorized device guidance
- **WHEN** a device is listed as `unauthorized`
- **THEN** the picker explains that the RSA authorization prompt must be accepted on the phone and does not allow selecting that device

#### Scenario: Manual refresh
- **WHEN** the user triggers refresh in the picker
- **THEN** the app queries ADB again and replaces the displayed list with the latest device states

#### Scenario: ADB command fails during enumeration
- **WHEN** the device query exits non-zero or cannot be started
- **THEN** the picker shows the failure detail and keeps the app usable

### Requirement: Single selected target device
The user SHALL select exactly one authorized device from the picker. After selection, every ADB command the app runs SHALL target that device's serial, and the selected device's serial SHALL be visible on every subsequent screen. Changing devices SHALL clear device-scoped data from the previous device.

#### Scenario: Selecting a device
- **WHEN** the user selects an authorized device in the picker
- **THEN** the app opens the main view showing that device's serial and runs later commands against that serial

#### Scenario: Switching devices
- **WHEN** the user chooses to change the selected device
- **THEN** the picker is shown again, and after selecting a different device no app list, stats, or tweak values from the previous device remain displayed

### Requirement: Device disconnect handling
When the selected device becomes unavailable or disappears from ADB, the system SHALL report that the device was disconnected and SHALL NOT run the pending or retried device-mutating action against any other device. The user SHALL be able to return to the picker to refresh and choose a device again.

#### Scenario: Device disconnects during an action
- **WHEN** the selected device disappears while an action is running
- **THEN** the action is reported as failed because the device disconnected, and no other connected device is targeted

#### Scenario: Return to picker after disconnect
- **WHEN** the user returns to the picker after a disconnect
- **THEN** the device list is refreshed and the app waits for a new device selection
