# miui-tools Specification

## Purpose

Adds Xiaomi MIUI-specific maintenance for Xiaomi, Redmi, and POCO phones on MIUI: ROM identification, the MIUI Optimization toggle, and curated reversible debloat presets, while detecting HyperOS and keeping MIUI-only actions disabled there.

## Requirements

### Requirement: Xiaomi ROM detection and labeling
The system SHALL classify a selected device as HyperOS when `ro.mi.os.version.name` or `ro.mi.os.version.code` is non-empty, otherwise as MIUI when `ro.miui.ui.version.name` or `ro.miui.ui.version.code` is non-empty, otherwise as non-Xiaomi. It SHALL display the detected MIUI or HyperOS version and the region from the first non-empty of `ro.miui.build.region`, `ro.miui.region`, and `ro.vendor.miui.region`, showing region as unknown when none is reported.

#### Scenario: MIUI device is detected
- **WHEN** the selected device reports a non-empty `ro.miui.ui.version.name` and no `ro.mi.os.version.*` property
- **THEN** the app labels the device as MIUI with that version and shows the reported region or unknown

#### Scenario: HyperOS takes precedence over MIUI properties
- **WHEN** the selected device reports both MIUI properties and `ro.mi.os.version.name`
- **THEN** the app labels the device as HyperOS with the HyperOS version, not MIUI

#### Scenario: Non-Xiaomi device
- **WHEN** the selected device reports none of the MIUI or HyperOS properties
- **THEN** the app classifies it as non-Xiaomi and offers no MIUI section

#### Scenario: Detection query fails
- **WHEN** reading the ROM properties fails on the selected device
- **THEN** the app shows the MIUI information as unavailable with the error and keeps the rest of the device session usable

### Requirement: MIUI panel availability and HyperOS gating
The main view SHALL include a MIUI section only for devices classified as MIUI or HyperOS. On MIUI the section SHALL offer the MIUI Optimization toggle and debloat presets. On HyperOS the section SHALL open a read-only panel showing the detected HyperOS version and explaining that MIUI-only actions are unavailable, and every MIUI-only action SHALL be disabled and send no device command.

#### Scenario: MIUI device opens the panel
- **WHEN** the user opens the MIUI section on a device classified as MIUI
- **THEN** the panel shows the MIUI version, region, the MIUI Optimization state, and the debloat preset categories

#### Scenario: HyperOS panel is read-only
- **WHEN** the user opens the MIUI section on a HyperOS device
- **THEN** the panel shows the HyperOS version and a notice that MIUI-only actions are unavailable, and selecting any MIUI action sends no command to the device

#### Scenario: Non-Xiaomi device main view
- **WHEN** the selected device is classified as non-Xiaomi
- **THEN** the main view does not list a MIUI section

### Requirement: MIUI Optimization current state
On a MIUI device the system SHALL read the current MIUI Optimization state from `settings get secure miui_optimization` when the panel opens and after every change, displaying enabled for `1` and disabled for `0`. An empty value, any other value, or a read failure SHALL make the state unavailable with the error shown, and the toggle SHALL NOT be editable in that state.

#### Scenario: Read enabled or disabled
- **WHEN** the device returns `1` or `0` for the setting
- **THEN** the panel shows the MIUI Optimization state as enabled or disabled respectively

#### Scenario: Unexpected or missing value
- **WHEN** the setting read returns an empty string, a non-0/1 value, or fails
- **THEN** the panel shows the state as unavailable with the error and does not allow changing it

### Requirement: MIUI Optimization confirmation and write
Changing MIUI Optimization SHALL require a confirmation dialog naming the device, the setting, the new state, and the consequences: the change affects MIUI system behavior, may require a reboot, and may require enabling USB debugging (Security settings) on the phone. On cancel no command is sent. On confirm the system SHALL write `settings put secure miui_optimization 0` or `1` and then re-read and display the device's value.

#### Scenario: Confirmed disable
- **WHEN** the user confirms disabling MIUI Optimization
- **THEN** the app writes `0`, re-reads the setting, and displays the value read back from the device

#### Scenario: Confirmed enable
- **WHEN** the user confirms enabling MIUI Optimization
- **THEN** the app writes `1`, re-reads the setting, and displays the value read back from the device

#### Scenario: Cancelled toggle
- **WHEN** the user dismisses the MIUI Optimization confirmation
- **THEN** no `settings put` command is sent and the displayed state is unchanged

### Requirement: MIUI Optimization failure handling and no reboot
When the device rejects the MIUI Optimization write, the system SHALL report the failure with the device's error message and a hint that the phone may require USB debugging (Security settings), and SHALL display the state re-read from the device rather than assuming success. The app SHALL NEVER send a reboot command on the user's behalf.

#### Scenario: Write rejected for permissions
- **WHEN** the device rejects `settings put secure miui_optimization` with a permission or security error
- **THEN** the app reports the failure with the device message and the USB debugging (Security settings) hint, and shows the re-read state

#### Scenario: No automatic reboot
- **WHEN** any MIUI Optimization change completes, successfully or not
- **THEN** no `reboot` command is sent to the device and the UI only notes that a reboot may be needed

### Requirement: Curated MIUI preset allowlist
The system SHALL provide built-in debloat preset categories named Ads & telemetry, GetApps & promos, and Optional stock apps. Each category SHALL contain only curated Xiaomi/MIUI package names from an in-repo allowlist, and core packages required for boot, home, security, or core Android (`com.miui.securitycenter`, `com.miui.home`, `com.android.*`) SHALL NEVER appear in any preset category.

#### Scenario: Categories are shown on MIUI
- **WHEN** the user views the MIUI debloat presets on a MIUI device
- **THEN** the three categories are listed with the number of curated packages present on the device

#### Scenario: Core packages are excluded
- **WHEN** the curated allowlist is inspected or a preview is generated on a device with core packages installed
- **THEN** no core package such as `com.miui.securitycenter`, `com.miui.home`, or any `com.android.*` package appears in any preset category or preview

### Requirement: Preset preview states
For a selected preset category the system SHALL show every curated package in that category with its state from the current inventory: installed and marked for debloat, already debloated/restorable and skipped, or not installed on the device and skipped. When no curated package in the category is installed, the apply action SHALL be unavailable and no confirmation SHALL open.

#### Scenario: Preview shows installed, restorable, and absent packages
- **WHEN** the user opens a category preview where one curated package is active, one is already debloated and restorable, and one is not present
- **THEN** the preview lists all three with the installed package marked for debloat, the restorable package marked already debloated and skipped, and the absent package marked not installed and skipped

#### Scenario: Nothing to debloat
- **WHEN** no curated package in the selected category is installed
- **THEN** the apply action is unavailable, no confirmation dialog opens, and no debloat command is sent

### Requirement: Preset confirmation and sequential debloat
Applying a category SHALL require one confirmation dialog naming the device, the category, every package that will be debloated, and that each is removed only for the current user and restorable from the app manager. Cancelling SHALL send no command. Confirming SHALL debloat each installed curated package individually and sequentially, SHALL skip already-debloated and absent packages, SHALL continue after a package failure, and SHALL send no reboot.

#### Scenario: Confirmed category apply
- **WHEN** the user confirms a category whose installed packages are `A` and `B`
- **THEN** the app issues the per-user debloat for `A` and `B` one package at a time, in order, and does not issue commands for skipped packages

#### Scenario: Cancelled category apply
- **WHEN** the user dismisses the category confirmation
- **THEN** no debloat command is sent for any package

#### Scenario: Failure of one package does not stop the rest
- **WHEN** debloating package `A` fails and package `B` succeeds
- **THEN** the app still debloats `B` and reports `A` as failed and `B` as succeeded

### Requirement: Preset result reporting and refresh
After applying a category the system SHALL show a per-package result summary with success, failure with the device's error message, or skipped reason, and SHALL refresh the app inventory so debloated packages appear in the restorable list while failed packages remain active.

#### Scenario: Successful packages become restorable
- **WHEN** a category apply succeeds for a package
- **THEN** the refreshed app inventory lists that package as restorable and the result summary reports it as succeeded

#### Scenario: Failed package remains active
- **WHEN** debloating a package fails
- **THEN** the result summary includes the package with the failure message and the refreshed inventory still lists it as an active system app

### Requirement: MIUI tab availability and HyperOS gating
The tab bar SHALL include a MIUI tab only for devices classified as MIUI or HyperOS. On MIUI the tab SHALL offer the MIUI Optimization toggle and debloat presets. On HyperOS the tab SHALL show a read-only panel showing the detected HyperOS version and explaining that MIUI-only actions are unavailable, and every MIUI-only action SHALL be disabled and send no device command.

#### Scenario: MIUI device opens the panel
- **WHEN** the user opens the MIUI tab on a device classified as MIUI
- **THEN** the panel shows the MIUI version, region, the MIUI Optimization state, and the debloat preset categories

#### Scenario: HyperOS panel is read-only
- **WHEN** the user opens the MIUI tab on a HyperOS device
- **THEN** the panel shows the HyperOS version and a notice that MIUI-only actions are unavailable, and selecting any MIUI action sends no command to the device

#### Scenario: Non-Xiaomi tab bar
- **WHEN** the selected device is classified as non-Xiaomi
- **THEN** the tab bar does not include a MIUI tab and the MIUI view is unreachable
