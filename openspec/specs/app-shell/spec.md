# app-shell Specification

## Purpose

Provides a persistent panel-based terminal application shell with a context top bar, device-aware tabs, bordered content areas, and a structured footer so every maintenance view is reachable, legible, and stable down to the 60x16 minimum.

## Requirements

### Requirement: Top bar context and serial visibility
After an authorized device is selected, shell screens SHALL render a one-line top bar containing app identity, the selected device serial (and model when known), the detected ROM label when available, and the active tab/view. The selected serial SHALL remain fully visible at the 60-column minimum; other fields MAY truncate.

#### Scenario: Top bar shows device context
- **WHEN** the user selects an authorized device with a known model and MIUI ROM
- **THEN** the top bar shows the serial, model, MIUI label/version, and active tab

#### Scenario: Serial remains visible at minimum width
- **WHEN** the terminal is 60 columns wide on any shell screen
- **THEN** the selected device serial is fully visible in the top bar even if secondary fields truncate

#### Scenario: Non-Xiaomi context
- **WHEN** the selected device is non-Xiaomi
- **THEN** the top bar shows the device serial/model and no MIUI or HyperOS badge

### Requirement: Device-aware tab navigation
After selecting an authorized device the app SHALL open a tabbed shell on the Apps tab with a tab bar listing Apps, Optimize, and MIUI only for Xiaomi MIUI/HyperOS devices. Tab and Shift-Tab SHALL cycle available tabs on normal shell screens; switching tabs SHALL preserve the selected device, loaded data, and per-tab cursor/filter state. Changing device SHALL return to the picker.

#### Scenario: Selecting a device opens the shell
- **WHEN** the user selects an authorized device in the picker
- **THEN** the Apps tab opens with the tab bar and its key hints

#### Scenario: Cycling tabs forward and backward
- **WHEN** the user presses Tab or Shift-Tab on a normal shell screen
- **THEN** the next or previous available tab opens with the same device selected

#### Scenario: MIUI preview closes on tab switch
- **WHEN** the MIUI category preview is open and the user switches tabs
- **THEN** the preview closes and the destination tab is shown

#### Scenario: Non-Xiaomi tab bar
- **WHEN** the selected device is non-Xiaomi
- **THEN** the tab bar lists Apps and Optimize only, and the MIUI tab is unreachable

#### Scenario: Per-tab state is preserved
- **WHEN** the user switches from Apps to another tab and back
- **THEN** the Apps search query, type filter, and selected row are unchanged

### Requirement: Bordered content panels and selection
Each tab's content and the device picker SHALL render inside a bordered panel with a title identifying the view. The selected row SHALL show a leading selection marker plus focus styling, and the focused or active border SHALL differ from inactive borders. Lists SHALL window around the selection at 60x16 so the selected row and its key values stay visible.

#### Scenario: Tab content renders in a titled panel
- **WHEN** any shell tab or the device picker is displayed
- **THEN** its content is enclosed in a bordered panel with a title naming the view

#### Scenario: Selected row is marked
- **WHEN** a list has a selected row
- **THEN** that row shows a leading selection marker and focus styling distinct from unselected rows

#### Scenario: Selection stays visible at 60x16
- **WHEN** the Optimize list is open at 60x16 and the last tweak is selected
- **THEN** the selected tweak row and its value are visible within the panel

### Requirement: Structured empty, loading, and error states
Panels SHALL render explicit loading, empty, and error states inside the panel with a distinct marker and actionable text instead of blank content. Loading SHALL show the busy/spinner label when data is not yet available; empty inventory versus no filter matches SHALL stay distinct; errors SHALL include the error detail and a retry hint.

#### Scenario: Loading state before data
- **WHEN** a tab or the picker is loading its initial data while a request is running
- **THEN** the panel shows a spinner/loading label with the pending action

#### Scenario: Empty versus no matches
- **WHEN** the Apps inventory is empty or the active filter matches nothing
- **THEN** the panel shows the corresponding distinct empty-state message

#### Scenario: Error with retry hint
- **WHEN** loading a view fails
- **THEN** the panel shows the error detail and how to retry (for example press R)

### Requirement: Structured footer
Shell and picker screens SHALL render a footer containing the latest status line with a kind badge, a busy/progress line while an action runs, and a context key-hint toolbar listing valid keys only. When the latest status exceeds the compact area, the footer SHALL show a visible history affordance (`s`) instead of silently truncating; the footer SHALL NOT hide the selected content row at 60x16.

#### Scenario: Footer regions are present
- **WHEN** a shell screen has a status, running action, and available keys
- **THEN** the footer shows the status line, busy line, and key-hint toolbar in distinct regions

#### Scenario: Long status points to history
- **WHEN** the latest status does not fit the compact status area
- **THEN** the footer shows a visible indicator that the full text is available via `s`

#### Scenario: Footer does not hide selection
- **WHEN** a multi-line status and key hints are shown at 60x16
- **THEN** the selected row of the active panel remains visible

### Requirement: Device picker panel
The device picker SHALL render a bordered Devices panel listing each reported device with its serial, model when known, and a state badge (authorized, unauthorized, offline, no permissions, unknown). Non-authorized devices SHALL be visually muted, the selected device's state guidance SHALL appear as a callout, and empty-list instructions or query errors SHALL render inside the panel.

#### Scenario: Picker lists devices with badges
- **WHEN** ADB reports multiple devices in different states
- **THEN** each row shows serial, model if known, and a state badge, with non-authorized rows muted

#### Scenario: Picker guidance callout
- **WHEN** the selected device is unauthorized
- **THEN** the panel shows the RSA authorization guidance callout and the device cannot be opened

#### Scenario: Picker empty state
- **WHEN** ADB reports no devices
- **THEN** the panel shows the connect-phone/USB-debugging instructions with a refresh hint

### Requirement: Shell layout at minimum size
At 60x16 the top bar, tab bar, panel border/title, selected content row, and footer SHALL all fit without panic or an unusable zero-height content area. Resizing below 60x16 SHALL show the terminal-too-small message and resizing back SHALL restore the same active tab and selection.

#### Scenario: Minimum size shell remains usable
- **WHEN** any shell screen is rendered at 60x16
- **THEN** the top bar, tab bar, titled panel with its selected row, and footer are all visible

#### Scenario: Resize back restores context
- **WHEN** the terminal is resized below 60x16 and then back above it
- **THEN** the same tab and row selection are shown again
