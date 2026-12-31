# Spec Delta

## REMOVED Requirements

- Screen navigation and key hints

## ADDED Requirements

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

## MODIFIED Requirements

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
