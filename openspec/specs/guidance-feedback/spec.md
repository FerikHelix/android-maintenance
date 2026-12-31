# guidance-feedback Specification

## Purpose

Gives users in-app guidance, a persistent session history of results and errors, and clear animated progress feedback for running actions.

## Requirements

### Requirement: Help overlay
On normal shell or picker screens, `?` SHALL open a scrollable Help overlay listing keys grouped by context and safety notes (irreversible user uninstall, restorable debloat and MIUI presets, MIUI Optimization reboot and USB debugging security settings caveat, no automatic reboot). Up/Down or j/k and PageUp/PageDown SHALL scroll it; `?`, Esc, or Enter SHALL close it; `q` SHALL quit.

#### Scenario: Open and close help
- **WHEN** the user presses `?` on a normal screen
- **THEN** the Help overlay opens showing key groups and safety notes, and pressing Esc or `?` closes it back to the same screen

#### Scenario: Help scrolls at minimum size
- **WHEN** Help is open at 60x16 and the user pages or moves down
- **THEN** the remaining key groups and safety notes become readable

#### Scenario: Help does not break text input or safety modals
- **WHEN** the Apps search is being edited, a confirmation dialog is open, or an action is busy and the user presses `?`
- **THEN** the search receives the character in edit mode, and otherwise Help does not open

### Requirement: Persistent session status history
The app SHALL keep an in-memory session history of every status/result/error shown (bounded at 200 entries, newest last). `s` on normal screens SHALL open a History overlay showing every entry with its kind badge and full wrapped text, opening at the newest entry, with Up/Down or j/k and PageUp/PageDown scrolling and Esc/s/Enter closing. History SHALL persist across tab changes and device switches for the session.

#### Scenario: History accumulates results
- **WHEN** the user completes or fails several actions
- **THEN** History lists all their statuses with kind badges and no loss of earlier entries

#### Scenario: Long results are fully readable
- **WHEN** a long MIUI error or multi-package preset summary is opened in History at 60x16
- **THEN** scrolling reveals the complete text including error detail, USB-debugging hint, and every per-package result

#### Scenario: History survives navigation and clears per session
- **WHEN** the user switches tabs, changes device, or opens History again
- **THEN** earlier session entries remain until a new app start

#### Scenario: History key is gated
- **WHEN** the Apps search is being edited, a confirmation dialog is open, or an action is busy and the user presses `s`
- **THEN** the key is handled by search text input or ignored; otherwise `s` does nothing if no status exists yet

### Requirement: Animated busy spinner
While any action is running, the footer busy line SHALL show an animated spinner next to the action label and target, advancing its frame as the UI polls. The busy line SHALL wrap fully at 60 columns so the target/current package stays visible, and SHALL clear when the action finishes.

#### Scenario: Running action shows spinner and target
- **WHEN** an action is running
- **THEN** the busy line shows a spinner glyph, the action label, and its target, wrapped so the target is visible at 60 columns

#### Scenario: Spinner advances and clears
- **WHEN** the UI polls while an action is still running, and later the action completes
- **THEN** the spinner frame changes while busy and the busy line disappears with the result shown after completion

### Requirement: Preset apply progress bar
For a MIUI category preset apply, the busy line SHALL display a progress bar together with completed/total count and the current package as each package is processed. At 60 columns the category, count, progress bar, and current package SHALL remain readable, and after completion the busy line SHALL clear while the per-package results remain available in History.

#### Scenario: Progress updates per package
- **WHEN** a preset apply processes package 2 of 5
- **THEN** the busy line shows the category, a progress bar, `2/5`, and the current package name

#### Scenario: Progress clears and results remain
- **WHEN** the preset apply finishes
- **THEN** the busy line and progress bar clear and the full result summary is available in History
