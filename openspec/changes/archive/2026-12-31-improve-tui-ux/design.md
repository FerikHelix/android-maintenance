# Design

## Context

See `proposal.md` for motivation and scope. The current implementation (`src/ui.rs`, `src/app.rs`, tests) renders plain full-width text lines with a Main list between the picker and the Apps/Optimize/MIUI views. The domain layers (`adb`, `device`, `apps`, `optimize`, `miui`) and the worker/channel action model stay as-is. The app must remain usable at 60x16, keyboard-first, and ANSI/256-color safe.

## Goals / Non-Goals

**Goals:**

- Give the app a consistent shell: top bar, device-aware tab bar, bordered content panels, structured footer, styled modal overlays.
- Add in-app Help (`?`), session Status history (`s`), animated busy spinner, and preset progress bar.
- Centralize visual styling in one semantic ANSI/256 theme with color-independent focus/selection/status cues.
- Keep all existing safety and device behavior unchanged and keep 60x16 layouts usable.

**Non-Goals:**

- Mouse input, command palette, multiple themes, persistent config, truecolor themes, or any new ADB command.
- Persisting history across restarts or redesigning device/domain module behavior.

## Decisions

### Theme module: `src/theme.rs`

- Add `src/theme.rs` (exported from `src/lib.rs`) containing a `Theme` value type with semantic style roles: `accent`/title, `muted`, `border`, `border_focus`, `selection`, `success`, `warning`, `error`, `info`, `badge_*`, `dialog_border`, `title`. Colors use ANSI named values or `Color::Indexed` only (no `Color::Rgb`); e.g. accent cyan, muted dark gray/indexed gray, selection blue background + white bold, success green, warning yellow, error red, info cyan, focus border cyan, inactive border indexed gray.
- `ui.rs` obtains all styles from the theme helpers. Add a unit test asserting every defined theme color is ANSI named or indexed (never RGB), and UI tests asserting selected row/active tab/focused border/status badges use the expected style roles via `TestBackend` cell styles.
- Badges are rendered as styled glyph+label spans (e.g. `● device`, `! unauthorized`, `✓ success`, `✕ failed`, `▸ selected`, `[user]`, `[system]`, `[restorable]`) preserving all existing text labels so color-blind or 16-color terminals still read them.

### Application shell layout (`src/ui.rs`, `src/app.rs`)

- **Screen model:** remove `Screen::Main` and `MainSection`; `Screen` becomes `Picker`, `Apps`, `Optimize`, `Miui`, `MiuiPreview`. Selecting an authorized device sets `Screen::Apps`. `available_tabs()` returns Apps, Optimize, and Miui only when `rom_info.is_xiaomi()`. `Tab`/`BackTab` on normal shell screens cycle available tabs; switching tabs while in `MiuiPreview` closes the preview and switches; per-tab cursor/filter/tweak/selection state stays in existing App fields.
- **Key enum:** add `Key::BackTab`, `Key::PageUp`, `Key::PageDown`; `main.rs` maps `KeyCode::BackTab`, `KeyCode::PageUp`, `KeyCode::PageDown` (key press only).
- **Shell composition (render order):**
  1. If area < 60x16: existing terminal-too-small message (styled).
  2. Picker: top bar (app identity + "Device picker"), bordered `Devices` panel body, footer. No tab bar.
  3. Shell screens: top bar (1 line: app name, `● <serial> (<model>)`, ROM badge `MIUI V14 · global` / `HyperOS ...` or nothing for non-Xiaomi, active tab title; serial kept fully visible at 60 cols, secondary fields truncated with `…`), tab bar (1 line: `[ Apps ] [ Optimize ] [ MIUI ]` with active tab styled/marked; MIUI only for Xiaomi), bordered content panel with title, footer. Panel body fills remaining height after footer; inner list uses selection-aware windowing (existing `visible_window` helper generalized) so selected row/key value is always visible at 60x16.
  4. Overlays: confirmation dialog, Help, History, drawn last over a cleared backdrop. Gating ensures confirm and help/history do not overlap.
- **Footer:** build lines from (a) latest status compact line(s) with kind badge; if wrapped text exceeds the compact area, show first line(s) + `… s: history` instead of silent truncation; (b) busy line wrapped fully: spinner + action/target, plus progress bar/count/current package for preset apply; (c) key-hint toolbar packing `app.key_hints()` with key badges (`[q] Quit` style styled spans) and wrapping to available width. Reserve footer height dynamically; content panel gets remaining height with minimum 1 body line, and windowing keeps selection visible. Status compact area uses at most 2 lines when height ≥ 20, 1 line at 16–19 rows to preserve the panel.
- **Content panels:** keep existing semantic content strings (package names, kinds, tweak labels/values, guidance, errors) inside panel bodies so domain behavior and tests remain meaningful; restyle rows with selection marker (`▸`), badges, and muted/error styles. Loading state shown when busy and the view has no data yet (spinner + "Loading …"); empty inventory vs no matches rendered as centered/labeled empty states; errors show `! error detail` plus retry hint. Device picker rows show state badge (`●` authorized, `!` unauthorized/offline, `✕` no permissions, `?` unknown), muted non-selectable rows, guidance callout inside the panel, empty/error states.
- **Confirmation dialogs:** keep `ConfirmDialog` data and behavior (Cancel default, Left/Right/Tab focus, Esc cancel, package scrolling, safety text, irreversible warning). Render with cleared backdrop, rounded border, title, labeled sections, package scroll indicator, and focused button styling (`[ Cancel ]`/`[ Confirm ]` or `> Cancel <`-style marked). All existing 60x16 visibility guarantees remain (action/device/target/consequence/warning/buttons pinned or scrollable; package list scrollable with Up/Down/j/k). Add PageUp/PageDown optional only if trivial; otherwise keep current keys.

### Guidance and feedback (`src/app.rs`, `src/ui.rs`, `src/theme.rs`)

- **Help overlay:** `App` gains `help_open: bool`, `help_scroll: usize`. `?` on normal picker/shell screens (not busy, not confirm, not Apps search edit, not other overlay) opens Help; Up/Down/j/k/PageUp/PageDown scroll; `?`/Esc/Enter close; `q` quits. Help content is static UI text grouped by context (Global, Picker, Tabs, Apps, Optimize, MIUI, Confirmation, History) plus safety notes (irreversible uninstall, restorable debloat/MIUI presets, MIUI Optimization reboot + USB debugging (Security settings) requirement, no automatic reboot). Search edit treats `?` as a query character; busy/confirm ignores it.
- **Status history:** `App` keeps `history: Vec<StatusBanner>` (max 200, newest last) appended through one status-setting helper whenever a status banner is set (including refresh/action outcomes, errors, disconnect info). Latest `status` stays as-is. `s` on normal screens opens History if history is non-empty (no-op if empty), blocked/gated during busy, confirm, search edit. Overlay renders all entries with kind badge (`✓ SUCCESS`, `✕ FAILURE`, `• INFO`) and full wrapped message, newest at bottom; Up/Down/j/k/PageUp/PageDown scroll, Esc/s/Enter close, `q` quits. History survives tab switches and device changes for the session. This replaces the old single-entry status-detail overlay; keep `s` in key hints and README. Add `App::history()` getter.
- **Overlay scroll clamping:** `App` stores the current viewport size (`set_viewport(width, height)`, called by `main.rs` after terminal creation and on resize events; UI test helper sets it too). Pure helpers (e.g. in `ui.rs` or a small `text`/layout helper) compute wrapped line counts for Help and History at the current viewport so Up/Down/Page scroll offsets clamp exactly and cannot overshoot (also resolves the previously open scroll-bound MINOR). Tests cover repeated Down/Up at 60x16.
- **Busy spinner/progress:** replace `busy` string state with structured `BusyState { label, target, progress: Option<PresetProgressInfo>, tick: u64 }` (or equivalent) while keeping `busy_text()` available/composed for existing callers. `App::poll()` increments `tick` while busy so an animated spinner frame (`⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏` indexed by tick % 10) advances; expose `busy_spinner()` and `busy_progress()` getters (or render from a `BusySnapshot`). Existing `PresetProgress` worker messages update `progress` (category label, index, total, package); the footer renders a progress bar (e.g. 10-cell `█`/`░` bar), `n/total`, category, and current package; after completion the busy state clears as today. Keep busy text wrapping so 60-column lines show action/target/current package; add tests that poll twice and observe spinner change and progress updates.

### Tests, docs, screenshot

- Update `tests/ui.rs` and `tests/flows.rs` (and app unit tests) for removed Main/sections, tab navigation (`Tab`/`BackTab`), `?`/`s` overlays and gating, history accumulation/persistence, spinner/progress, new shell layout at 60x16, panel borders/titles, picker badges/guidance, theme style assertions, and all existing safety/confirmation/preset/HyperOS flows. Keep existing safety assertions and do not drop 60x16/truncation/QA coverage; update text matching where chrome changed.
- Update `main.rs` key mapping and unit tests (`BackTab`, `PageUp`, `PageDown`, key map test incl. Shift-Tab); update pty smoke check.
- Update `README.md` key table/behavior for tabs, `?` Help, `s` History, `Tab`/`Shift-Tab`, `PageUp`/`PageDown`, and regenerate `docs/screenshot.png` from the redesigned UI using the PTY/fake-ADB capture approach already used.
- No new Cargo dependencies; `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo build --release` must stay clean.

## Risks / Trade-offs

- [Removing Main breaks existing App public API and many tests] → Update all callers/tests in the same wave; keep domain/worker behavior untouched so flows still verify the same device commands and safety gates.
- [60x16 gets crowded with top bar, tab bar, borders, status, busy, and hints] → Dynamic footer heights (compact status at 16 rows), panel windowing, wrapped busy line, and UI tests at 60x16 for every tab and both overlays.
- [Key conflicts] → Tab keeps switching dialog buttons in confirmations; `?`/`s` are gated during search editing/confirm/busy; BackTab only cycles tabs on normal shell screens; document and test all gating.
- [Overlay scroll overshoot] → Viewport-aware line-count helper clamps offsets in App; tests with repeated Down/Up at 60x16.
- [Test assertions couple to text layout] → Keep existing content labels/messages; update tests to locate content in the new panel/overlay output; assert behaviors rather than brittle exact columns where possible.
- [ANSI/256 colors differ across terminals] → Color is never the only cue (markers + labels + bold/reverse); theme test forbids RGB; labels always present.
- [Terminal glyph coverage] → Use common Unicode/ASCII glyphs and keep text labels; tests do not depend on a specific font.

## Open Questions

None.
