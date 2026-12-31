# tui-experience Specification

## Purpose

Defines how the user moves through the terminal interface, confirms device-changing actions, and sees progress, results, and errors consistently.

## Requirements

### Requirement: Startup at device picker
The app SHALL open on the device picker and SHALL NOT send any device-mutating command before the user has selected an authorized device and later confirmed that action.

#### Scenario: App start
- **WHEN** the app launches
- **THEN** the device picker is the first interactive screen and no mutating ADB command has been sent

#### Scenario: No selection yet
- **WHEN** no device is selected
- **THEN** app management, optimization, and MIUI screens are not reachable

### Requirement: Screen navigation and key hints
The app SHALL provide the device picker, a main view with app management, optimization/tweaks, and (for Xiaomi MIUI/HyperOS devices) MIUI sections, and dialogs, navigable by keyboard with visible key hints on each screen. Back/cancel SHALL return to the previous screen or close the dialog without losing the selected device, and quit SHALL exit the app.

#### Scenario: Open a section from the main view
- **WHEN** the user selects the app management, optimize, or MIUI section from the main view
- **THEN** that section opens with its list and a hint line showing the keys available there

#### Scenario: Back keeps selection
- **WHEN** the user goes back to the main view from a section
- **THEN** the previously selected device remains selected

#### Scenario: Quit from a normal screen
- **WHEN** the user presses the quit key while no action is running
- **THEN** the app exits cleanly and restores the terminal

### Requirement: Confirmation before device mutation
Every action that changes device state SHALL require explicit confirmation in a dialog that names the action, the target device, the affected target (package, package list, or setting), and the consequence. The dialog SHALL open with cancel as the safe choice; dismissing it with cancel or escape SHALL send no mutating command. Irreversible actions SHALL state that they cannot be undone.

#### Scenario: Confirm a mutating action
- **WHEN** the user chooses a mutating action and then explicitly confirms in its dialog
- **THEN** the action runs with the named device and target

#### Scenario: Cancel a mutating action
- **WHEN** the confirmation dialog is open and the user chooses cancel or presses escape
- **THEN** the dialog closes and no device-mutating command is sent

#### Scenario: Irreversible action warning
- **WHEN** the confirmation dialog is for uninstalling a user app
- **THEN** the dialog text states that the app and its data will be removed and cannot be undone by the app

### Requirement: One action at a time with progress
While a device-changing action is running, the app SHALL show a busy line naming the action and its target with an animated spinner; for a category preset apply it SHALL show a progress bar with completed/total count and the package currently being processed. It SHALL NOT start a second device-changing action until the first finishes and SHALL keep the terminal responsive to redraws and resizes.

#### Scenario: Second action blocked while busy
- **WHEN** an action is running and the user attempts another mutating action
- **THEN** the second action is not started and the busy indicator remains visible

#### Scenario: Preset progress bar
- **WHEN** a category preset apply is processing package n of total
- **THEN** the busy line shows the category, a progress bar, n/total, and the current package

#### Scenario: Progress ends
- **WHEN** the running action finishes, whether it succeeded or failed
- **THEN** the busy indicator clears and the result is shown

### Requirement: Result and error reporting
After each action the app SHALL show an explicit success or failure result on the status line, record it in session History, and keep the full text available there. Failures SHALL include the device's or command's error detail and SHALL leave the app usable on the same screen; the app SHALL NEVER report success for a failed command.

#### Scenario: Command failure shown
- **WHEN** an ADB command exits non-zero
- **THEN** a failure message with the error detail is shown and the app remains on the current screen accepting input

#### Scenario: Unparseable device output
- **WHEN** device output needed for a screen cannot be parsed
- **THEN** an error is shown for that data and the app does not crash or substitute placeholder values as if they were real

#### Scenario: Full detail available in History
- **WHEN** a result or failure is longer than the compact status line
- **THEN** the status line points to `s` and the complete text is readable in History

### Requirement: Resize and small terminal handling
The app SHALL redraw correctly when the terminal is resized and, when the window is too small to display usable content, SHALL show a message that the terminal is too small instead of panicking or drawing corrupted layout.

#### Scenario: Terminal resized larger
- **WHEN** the terminal is resized while any screen is open
- **THEN** the screen redraws to fit the new dimensions without losing the current selection state

#### Scenario: Terminal too small
- **WHEN** the terminal is resized below the minimum usable size
- **THEN** the app shows a too-small message and recovers the normal screen when resized back

### Requirement: Quit during running action
The app SHALL prevent quitting while a device-changing action is running and SHALL tell the user that the action must finish first.

#### Scenario: Quit pressed during action
- **WHEN** the user presses the quit key while an action is running
- **THEN** the app stays open, shows that it is waiting for the action to finish, and quits only after a later quit request once the action has finished

### Requirement: Tabbed shell navigation and key hints
The app SHALL provide the device picker and a tabbed shell with Apps, Optimize, and (for Xiaomi MIUI/HyperOS devices) a MIUI tab, plus Help and History overlays and confirmation dialogs, navigable by keyboard with visible key hints. Selecting an authorized device SHALL open the Apps tab. Tab/Shift-Tab SHALL cycle available tabs. Back/cancel SHALL close dialogs or overlays without losing the selected device, and quit SHALL exit the app.

#### Scenario: Selecting a device opens the shell
- **WHEN** the user selects an authorized device in the picker
- **THEN** the tabbed shell opens on the Apps tab with its list and a key-hint toolbar showing the keys available there

#### Scenario: Cycling tabs
- **WHEN** the user presses Tab or Shift-Tab on a normal shell screen
- **THEN** the next or previous available tab opens with the same device selected and that tab's key hints

#### Scenario: Back keeps selection
- **WHEN** the user closes a Help or History overlay or cancels a confirmation dialog
- **THEN** the previously open tab and the selected device remain active

#### Scenario: Quit from a normal screen
- **WHEN** the user presses the quit key while no action is running and no overlay is open
- **THEN** the app exits cleanly and restores the terminal
