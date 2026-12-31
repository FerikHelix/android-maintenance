# device-optimization Specification

## Purpose

Lets the user see the phone's storage and memory use, reclaim space and background resources, and change a small set of reversible device settings while always seeing their current values.

## Requirements

### Requirement: Storage and memory overview
The system SHALL display the selected device's internal storage (total, used, available) and RAM (total, used, available) from device-reported data, and SHALL provide a refresh action. When a value cannot be read, the screen SHALL mark it unavailable and show the error instead of showing a fabricated value.

#### Scenario: Overview displays device values
- **WHEN** the user opens the optimize screen on a connected device that reports storage and memory data
- **THEN** storage and RAM totals, used amounts, and available amounts are shown with units

#### Scenario: Refresh updates values
- **WHEN** the user refreshes the overview after storage use changed on the phone
- **THEN** the displayed values are replaced with the newly read values

#### Scenario: Value unavailable
- **WHEN** the device output for storage or memory cannot be read or parsed
- **THEN** that value is shown as unavailable with an error note and the rest of the screen stays usable

### Requirement: Trim app caches
The system SHALL offer a trim-caches action that asks the device to free cached data across apps after a confirmation explains that cached files are removed while app data and settings are kept. On completion the app SHALL report the result and refresh the storage overview.

#### Scenario: Confirmed cache trim
- **WHEN** the user confirms trimming app caches
- **THEN** the app runs Android's cache trimming on the selected device, reports the result, and refreshes the storage overview

#### Scenario: Cancelled cache trim
- **WHEN** the user dismisses the cache trim confirmation
- **THEN** no trim command is sent and the overview is unchanged

#### Scenario: Cache trim fails
- **WHEN** the device rejects or fails the cache trim
- **THEN** the app reports the failure with the device's message and leaves the overview as it was

### Requirement: Stop background apps
The system SHALL offer an action to stop background apps on the selected device after a confirmation explains that background processes are ended, which may make open apps reload. The action SHALL NOT clear app data, uninstall apps, or stop the system. The result SHALL be reported.

#### Scenario: Confirmed stop background apps
- **WHEN** the user confirms stopping background apps
- **THEN** the app asks the device to kill background processes only and reports success or the device's failure message

#### Scenario: Cancelled stop background apps
- **WHEN** the user dismisses the stop-background-apps confirmation
- **THEN** no command is sent to the device

### Requirement: Animation scale tweaks
The system SHALL show the current window, transition, and animator animation scale values from the device and SHALL let the user change each to off (0x), 0.5x, or 1x (default). Changes require confirmation, take effect on the device, and are reflected after being re-read from the device. The default reset value is 1x for each.

#### Scenario: Current animation values shown
- **WHEN** the user opens the tweaks view
- **THEN** window, transition, and animator scale values read from the device are shown

#### Scenario: Change animation scale
- **WHEN** the user confirms setting the window animation scale to 0.5x
- **THEN** the app sends that value to the device, re-reads it, and displays 0.5x

#### Scenario: Animation setting unreadable
- **WHEN** the device does not report one of the animation scale values
- **THEN** that tweak is shown as unavailable with an error note and cannot be edited

### Requirement: Stay-awake-while-charging toggle
The system SHALL show whether the device stays awake while charging and SHALL let the user toggle it after confirmation. The default reset value is off.

#### Scenario: Enable stay awake
- **WHEN** the user confirms enabling stay awake while charging
- **THEN** the setting is applied on the device, re-read, and displayed as on

#### Scenario: Disable stay awake
- **WHEN** stay awake is on and the user confirms turning it off
- **THEN** the setting is applied on the device, re-read, and displayed as off

### Requirement: Don't-keep-activities toggle
The system SHALL show whether the device destroys activities as soon as the user leaves them and SHALL let the user toggle it after a confirmation warning that leaving an app may discard its unsaved screen state. The default reset value is off.

#### Scenario: Enable don't keep activities
- **WHEN** the user confirms enabling don't keep activities
- **THEN** the setting is applied on the device, re-read, and displayed as on

#### Scenario: Disable don't keep activities
- **WHEN** don't keep activities is on and the user confirms turning it off
- **THEN** the setting is applied on the device, re-read, and displayed as off

### Requirement: Reset tweaks to defaults
The system SHALL offer a reset-tweaks action that, after one confirmation, restores every managed tweak to its default: all three animation scales to 1x, stay awake while charging off, and don't keep activities off. MIUI Optimization is not part of this reset and SHALL NOT be changed by it. The result SHALL report each tweak that failed rather than claiming full success, and the displayed values SHALL be re-read from the device.

#### Scenario: Successful reset
- **WHEN** the user confirms resetting tweaks and the device accepts all values
- **THEN** all managed tweaks show their default values after being re-read

#### Scenario: Partial reset failure
- **WHEN** resetting some tweaks fails on the device while others succeed
- **THEN** the app reports which tweaks failed and shows the actual re-read value for each tweak

#### Scenario: Cancelled reset
- **WHEN** the user dismisses the reset confirmation
- **THEN** no setting is changed on the device
