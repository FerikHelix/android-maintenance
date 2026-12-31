# Proposal

**Tier:** M - UI/UX redesign inside the existing application boundary; no new device commands, permissions, or data flows.

## Why

The current TUI works but looks and behaves like a plain command output wrapper: every screen is full-width text lines with no borders or visual hierarchy, navigation is a separate one-off Main list instead of persistent tabs, dialogs and status messages are utilitarian, there is no in-app help, no result history, and no progress bar for multi-package actions. Auditing the UI showed weak scanability and discoverability for destructive and Xiaomi-specific features. This change gives the app a structured terminal UI feel without changing any device behavior.

## What Changes

- Replace the text-list layout and Main screen with a persistent **app shell**:
  - top bar showing app identity, selected device serial/model (serial always visible), ROM badge, and active tab;
  - device-aware tab bar: Apps, Optimize, and MIUI only for Xiaomi MIUI/HyperOS devices; selecting a device opens the Apps tab; `Tab`/`Shift-Tab` cycle tabs and each tab keeps its own state;
  - bordered, titled content panels with focus styling and windowed selection;
  - structured footer: latest status line, busy/progress line, and key-hint toolbar;
  - redesigned Device picker panel with state badges, guidance callout, and structured empty/error/loading states.
- Add a centralized **semantic ANSI/256-color theme** with consistent focus, selection, border, status, and badge styling (no truecolor requirement; focus/selection remain distinguishable without color alone).
- Add **guidance and feedback**:
  - `?` opens a scrollable Help overlay with context keys and safety notes;
  - `s` opens a scrollable session Status history (all success/failure/info results and errors, full text, no silent truncation) rather than only the latest status detail;
  - busy actions show an animated spinner, and MIUI category preset apply shows a progress bar with `n/total` and the current package.
- Update UI/UX tests, README key reference/behavior notes, and replace `docs/screenshot.png` with the redesigned UI.
- Remove the old Main screen; all existing device operations, confirmation rules, serial pinning, HyperOS gating, error handling, and rollback behavior remain unchanged.

## Capabilities

### New Capabilities

- `app-shell`: persistent top bar, device-aware tab navigation, bordered content panels, structured footer, Device picker panel, and 60x16 layout behavior.
- `visual-theme`: semantic ANSI/256 palette, focus/selection styling, semantic badges/markers, modal dialog styling, and non-color-only cues.
- `guidance-feedback`: scrollable Help overlay (`?`), persistent session Status history (`s`), animated busy spinner, and preset progress bar.

### Modified Capabilities

- `tui-experience`: screen navigation and key hints change from a Main list/section flow to a tabbed shell with Help/History overlays; progress and result reporting requirements gain progress indicators and persistent history.
- `miui-tools`: the MIUI availability requirement changes from a section in the main view to an MIUI tab shown only on Xiaomi MIUI/HyperOS devices.

## Non-Goals

- No changes to ADB device commands, device-side behavior, permissions, safety confirmation logic, serial pinning, or rollback rules.
- No mouse support, command palette, multiple selectable themes, persistent config files, or truecolor gradients.
- No persistence of status history across app restarts.
- No GUI toolkit or web UI; the app remains a keyboard-first terminal TUI.
- No new device operations, bulk selection, or support below the 60x16 minimum size.

## Impact

- New `src/theme.rs` (and `src/lib.rs` module entry); substantial rewrite of `src/ui.rs`.
- `src/app.rs`: remove Main screen/MainSection, add tab navigation (`BackTab`), Help/History overlay state and history buffer, spinner/progress state and getters, updated key hints and dialogs; existing domain/worker logic preserved.
- `src/main.rs`: map `BackTab` (`Shift-Tab`).
- Tests: update `tests/ui.rs` and `tests/flows.rs` (and app unit tests) for the new shell/navigation/overlays/theme; add 60x16, help/history, progress, and theme-style tests.
- Docs: update `README.md` key reference/behavior and regenerate `docs/screenshot.png`.
- No new runtime dependencies; domain modules (`adb`, `device`, `apps`, `optimize`, `miui`) keep their behavior and public APIs unless a tiny additive getter is needed.

## Decisions

| Question | Chosen | Turned down | Decided by |
|---|---|---|---|
| UI structure | App shell with top bar, device-aware tab bar, bordered panels, and structured footer; picker as bordered Devices panel | Polish current line-list layout; desktop-like sidebar/split panes | user |
| Navigation model | Selecting a device opens the Apps tab; `Tab`/`Shift-Tab` cycle Apps, Optimize, and MIUI (MIUI only on Xiaomi); remove the Main screen; `d` returns to picker | Keeping Main as a home screen with sections; left sidebar | assumed |
| Help and history | `?` scrollable Help overlay with keys and safety notes; `s` scrollable session Status history of all results/errors (in-memory, bounded at 200 entries, accessible on normal screens) | Footer hints only; latest-status detail only | user (core UX) + assumed details |
| Progress feedback | Animated spinner for every busy action; MIUI preset apply additionally shows a progress bar with `n/total` and current package, staying visible at 60 columns | Wrapped busy text only; percentage without bar | user + assumed |
| Visual theme | One semantic ANSI/256 palette with glyph+color badges, focus/selection rules, and styled dialogs/overlays; no truecolor requirement | Multiple switchable themes; truecolor gradients | user |
| Mouse and command palette | Out of scope for this change | Core + mouse; core + command palette | user selected the core UX bundle only |
| Minimum terminal size | Keep 60x16; top bar always keeps selected serial visible and panels/footer adapt/window cleanly | Raising the minimum size | assumed |
| Docs/screenshot | Update README keys/behavior and replace `docs/screenshot.png` with the redesigned UI | Leaving docs/screenshot unchanged | assumed |
