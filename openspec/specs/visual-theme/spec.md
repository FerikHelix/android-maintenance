# visual-theme Specification

## Purpose

Defines one cohesive semantic ANSI/256-color visual system with clear focus, selection, status, badge, and dialog styling so the TUI has a polished, readable hierarchy without requiring truecolor.

## Requirements

### Requirement: Semantic ANSI/256 palette
All UI styling SHALL come from a centralized semantic theme using ANSI or 256-color indexed values, with no truecolor/RGB requirement. The theme SHALL define roles for at least accent/title, muted text, panel border, focused border, selection, success, warning, error, info, and badge text, and widgets SHALL use those roles consistently.

#### Scenario: Selection and titles use theme roles
- **WHEN** a title, focused border, and selected row are rendered
- **THEN** each uses its semantic theme style rather than ad-hoc colors

#### Scenario: No truecolor requirement
- **WHEN** the theme's defined colors are inspected
- **THEN** every defined color is an ANSI named or 256-index value, not an RGB value

### Requirement: Focus and selection cues beyond color
Focus and selection SHALL be distinguishable without relying on color alone: the selected row SHALL carry a leading marker and emphasis, the active tab SHALL be visibly marked, the focused confirmation button SHALL be visibly marked, and focused borders SHALL differ from inactive borders by style as well as color.

#### Scenario: Selected row has marker and emphasis
- **WHEN** a list row is selected
- **THEN** it shows a leading selection glyph and bold/highlighted styling distinct from unselected rows

#### Scenario: Active tab is marked
- **WHEN** a tab is active
- **THEN** the tab bar marks that tab distinctly from inactive tabs

#### Scenario: Focused dialog button is visible
- **WHEN** a confirmation dialog is open
- **THEN** the focused button is visibly distinguished and Cancel remains the default focus

### Requirement: Semantic badges and markers
Status results, device states, app kinds, MIUI preview states, tweak availability, and MIUI availability SHALL use consistent glyph-plus-label badges with semantic colors (success/green, warning/yellow, error/red, muted/unavailable) while preserving their existing text labels.

#### Scenario: Status kind badges
- **WHEN** success, failure, or info statuses are rendered
- **THEN** each shows its labeled badge with distinct semantic styling

#### Scenario: App kind and preview state badges
- **WHEN** app entries or MIUI preview rows are rendered
- **THEN** their user/system/restorable kinds or will-debloat/already-debloated/not-on-device states show distinct labeled styling

#### Scenario: Unavailable values are marked
- **WHEN** a metric, tweak, or MIUI value is unavailable or an error is shown
- **THEN** it is rendered with an unavailable/error marker plus its error detail rather than normal-value styling

### Requirement: Styled modal dialogs and overlays
Confirmation dialogs, Help, History, the terminal-too-small screen, and startup ADB-error presentation SHALL render with cleared backdrops, bordered title/chrome, and theme styling. Confirmation dialogs SHALL preserve their existing safety content, including the action, device serial, target, consequence, irreversible warning, package list scrolling, and Cancel-default button hierarchy.

#### Scenario: Confirmation dialog overlay styling
- **WHEN** a confirmation dialog opens over any screen
- **THEN** the dialog renders on a cleared bordered overlay with its title, required content, and focused button clearly visible

#### Scenario: Help and History overlays
- **WHEN** the Help or History overlay is open
- **THEN** it renders with bordered title chrome and readable theme text distinct from the underlying screen

### Requirement: Readability without color
Errors, warnings, irreversible-action notices, and unavailable states SHALL remain understandable as plain text with labels or glyphs if all colors are ignored; no safety-critical information SHALL be conveyed by color alone.

#### Scenario: Irreversible warning is textual
- **WHEN** the uninstall confirmation dialog is rendered in monochrome
- **THEN** the warning text still states that the app and its data are removed and cannot be undone

#### Scenario: Error remains legible in monochrome
- **WHEN** an error or unavailable state is rendered with styling removed
- **THEN** the error label and detail text remain present and readable
