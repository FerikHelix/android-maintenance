# Tasks

**Baseline:** not started

## 1. Semantic theme foundation

> depends: none | files: src/theme.rs, src/lib.rs | parallel: no

- [x] 1.1 Implement `src/theme.rs` with a centralized semantic ANSI/256 `Theme` (accent/title, muted, border, border_focus, selection, success, warning, error, info, badge styles, dialog border) using only ANSI named or indexed colors (no RGB), and export it from `src/lib.rs`; verify unit tests assert the roles are distinct/usable, no theme color is RGB, and `cargo test theme`, `cargo fmt --check`, and `cargo clippy --all-targets -- -D warnings` pass

## 2. App shell, tabs, panels, picker, footer, and theme adoption

> depends: 1 | files: src/app.rs, src/ui.rs, src/main.rs, tests/flows.rs, tests/ui.rs | parallel: no

- [x] 2.1 Update the controller for the tabbed shell: remove `Screen::Main`/`MainSection`, keep `Picker/Apps/Optimize/Miui/MiuiPreview`, select-device opens `Apps`, expose available tabs based on ROM info, implement `Tab`/`BackTab` tab cycling (closing MIUI preview on switch, preserving per-tab state), add `Key::BackTab`/`PageUp`/`PageDown` and map them in `src/main.rs`, update `key_hints`, and update existing app/flows tests from Main navigation to tabs; verify `cargo test app` and `cargo test flows` pass plus map-key tests for Shift-Tab/PageUp/PageDown
- [x] 2.2 Rewrite rendering in `src/ui.rs` for the app shell using the theme: top bar (app identity, serial always fully visible at 60 columns, model/ROM badge, active tab), tab bar with active marker, bordered titled content panels with focus border and selection markers, selection-aware windowing at 60x16, styled Device picker panel with state badges/muted non-authorized rows/guidance callout/empty+error states, structured loading/empty/no-match/error states in panels, semantic badges for app kinds/preview states/tweak availability, structured footer (compact latest status with `s` indicator on overflow, busy line, styled key-hint toolbar), and cleared-backdrop themed confirmation dialogs preserving all safety content and package scrolling; verify `tests/ui.rs` (updated plus new assertions for top bar serial at 60 cols, tabs/non-Xiaomi tabs, panel borders/titles, selection marker/style, picker badges/guidance, status overflow indicator, loading/empty/error states, theme style roles, and 60x16 usability) passes with `cargo test ui`
- [x] 2.3 Run shell-level integration verification: pty smoke test with a fake `ADB` script shows the tabbed shell rendering (top bar/tab bar/panel/footer), no panic, and clean terminal restore; verify `cargo build --release`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and the full `cargo test` suite pass

## 3. Help overlay, session history, spinner, and preset progress

> depends: 2 | files: src/app.rs, src/ui.rs, tests/flows.rs, tests/ui.rs | parallel: no

- [x] 3.1 Implement the `?` Help overlay: App state for open/scroll, gated key handling (opens on normal picker/shell screens, typed as query text while editing search, ignored while busy/confirmation/other overlay, scroll via Up/Down/j/k/PageUp/PageDown clamped to viewport, closes on `?`/Esc/Enter, `q` quits), grouped key reference and safety notes content, bordered scrollable overlay rendering, and `? Help` key hint; verify UI/flow tests at 60x16 open help, find key groups and safety notes, scroll to the bottom, close to the same screen, and enforce search/busy/confirm gating
- [x] 3.2 Implement persistent session Status history replacing the single status-detail overlay: centralize status setting to append to a bounded (200) in-memory `history` (newest last, surviving tab/device switches), `s` opens History when non-empty (gated like Help; no-op when empty), overlay shows kind badges and full wrapped entries opening at the newest entry with Up/Down/j/k/PageUp/PageDown scrolling clamped to the viewport and Esc/s/Enter close, keep latest-status compact line with `s` affordance, expose history getter and update key hints; verify tests cover accumulation across actions, full long MIUI hint/preset results readable at 60x16, repeated Down/Up without overshoot, persistence across tab/device changes, and gating; run `cargo test flows` and `cargo test ui`
- [x] 3.3 Implement busy spinner and preset progress bar: structured busy state (label, target, optional preset progress, spinner tick), `App::poll` advances spinner frames while busy, preset progress events update index/total/current package, preserve `busy_text()` and add spinner/progress getters, render animated spinner plus fully wrapped busy line and a progress bar with category, `n/total`, and current package in the footer, clearing on completion; verify tests prove spinner frames change across polls, preset progress updates per package and shows `2/5` + package + bar at 60 columns, busy line remains fully visible, and completion clears busy while results remain in History; run `cargo test` and `cargo clippy --all-targets -- -D warnings`

## 4. Documentation, screenshot, and final verification

> depends: 3 | files: README.md, docs/screenshot.png | parallel: no

- [x] 4.1 Update `README.md` for the redesigned UI: tab navigation (`Tab`/`Shift-Tab`), `?` Help, `s` History, `PageUp`/`PageDown` scrolling, remove Main-view references, keep key reference/safety/rollback/MIUI notes concise and accurate; verify every documented key exists in `src/app.rs` handlers/key hints and documented cargo commands succeed as written
- [x] 4.2 Regenerate `docs/screenshot.png` from the redesigned app shell using the PTY + fake ADB capture method, and run the pty smoke check; verify the image is readable/non-empty and the smoke run shows no panic with clean terminal restore
- [x] 4.3 Run final verification: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (full suite), and `cargo build --release` all pass, and every tracked task except the Review gate is checked

## 5. Review gate

> depends: all | files: review.md | parallel: no

- [x] 5.1 Review the change following `openspec instructions review --change "improve-tui-ux" --json` and verify review.md has verdict PASS or PASS WITH ACCEPTED RISK (tier M approval is not required)

## Workflow follow-up

- After the review gate passes, archive the change with `openspec archive improve-tui-ux` when the user asks.
- Push the updated README/screenshot and optionally publish a new GitHub release when the user asks.
