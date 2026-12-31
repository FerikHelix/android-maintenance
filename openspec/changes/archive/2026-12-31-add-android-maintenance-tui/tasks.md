# Tasks

**Baseline:** no git

## 1. Project scaffolding and toolchain

> depends: none | files: Cargo.toml, Cargo.lock, .gitignore, src/lib.rs, src/main.rs, src/adb.rs, src/device.rs, src/apps.rs, src/optimize.rs, src/miui.rs, src/app.rs, src/ui.rs | parallel: no

- [x] 1.1 Install the Rust stable toolchain with rustup and verify `cargo --version` and `rustc --version` succeed
  - Evidence: `cargo --version` -> `cargo 1.101.0 (6b5fa4792 2026-12-16)`; `rustc --version` -> `rustc 1.101.0 (4fe83d837 2026-12-22)`; rustfmt 1.12.0 and clippy 0.1.101 also available
- [x] 1.2 Create the `android-maintenance` Cargo package with ratatui and crossterm dependencies (resolved with `cargo add`) and a `.gitignore` containing `/target`; verify `cargo fetch` succeeds
  - Evidence: Cargo.toml has `crossterm = "0.29.0"` and `ratatui = "0.30.2"`; `.gitignore` contains `/target`; `cargo fetch` exits 0
- [x] 1.3 Create `src/lib.rs` declaring the `adb`, `device`, `apps`, `optimize`, `miui`, `app`, and `ui` modules with placeholder files, plus a minimal `src/main.rs`; verify `cargo build`, `cargo test`, `cargo fmt --check`, and `cargo clippy -- -D warnings` all pass on the scaffold
  - Evidence: `cargo build`, `cargo test` (0 tests), `cargo fmt --check`, and `cargo clippy -- -D warnings` all exit 0

## 2. ADB command layer and test harness

> depends: 1 | files: src/adb.rs, tests/support/mod.rs, tests/adb_cli.rs | parallel: no

- [x] 2.1 Implement adb discovery in `src/adb.rs` in the spec order (ADB env var, PATH, ANDROID_HOME/platform-tools/adb, ANDROID_SDK_ROOT/platform-tools/adb, HOME/Android/Sdk/platform-tools/adb), validating with `adb version`, and return an actionable missing/invalid error; verify unit tests cover each lookup source plus the missing case and `cargo test adb` passes
  - Evidence: `cargo test adb` -> 9 passed covering ADB env, PATH, both SDK roots, ~/Android/Sdk, missing, and invalid candidates; `resolve_adb()` validates with `adb version`
- [x] 2.2 Define `AdbRunner: Send + Sync` with `run(&self, argv: &[String], timeout: Duration) -> Result<CommandOutput, AdbError>` and `StdAdbRunner` executing the resolved adb with timeout (kill on expiry) capturing stdout, stderr, and exit code; verify `tests/adb_cli.rs` with a temporary shell-script fake adb checks argv passing, stdout/stderr capture, non-zero exit passthrough, timeout kill, and missing-binary error
  - Evidence: `cargo test adb_cli` -> 8 passed, including argv, stdout/stderr, non-zero exit passthrough, timeout kill, and missing binary
- [x] 2.3 Add a reusable `FakeAdb` in `tests/support/mod.rs` (Send + Sync, handler/queue responses, thread-safe recorded argv log, optional blocking responses) and typed error helpers that map `device ... not found`, `no devices/emulators found`, and `device offline` to a disconnect error; verify its own test in `tests/adb_cli.rs` covers recorded argv, queued failures, blocking, and disconnect classification, and `cargo test adb_cli` passes
  - Evidence: `cargo test adb_cli` -> queued responses, recorded argv, blocking gate, and disconnect classification tests pass; `cargo clippy --all-targets -- -D warnings` clean

## 3. Device enumeration and selection data

> depends: 2 | files: src/device.rs, tests/device.rs | parallel: yes

- [x] 3.1 Implement `adb devices -l` command building and parsing into serial, state (`device`, `unauthorized`, `offline`, `no permissions`, unknown), and model, with selectable-only-for-authorized logic and the spec's per-state guidance/empty text; verify `tests/device.rs` covers each state, multiple devices, empty output, and malformed output, and `cargo test device` passes
  - Evidence: `cargo test --test device` -> 14 passed covering all states, multi-device, empty, malformed, model, guidance, and selectable-only-authorized
- [x] 3.2 Implement current-user resolution (`am get-current-user`, fallback to `0` only when unsupported) and the device-scoped argv helper that prepends `-s <serial>`; verify tests with `FakeAdb` assert the resolved user, fallback, and serial pinning on success, non-zero exit, and disconnect, and `cargo test device` passes
  - Evidence: `cargo test --test device` -> 14 passed including resolved user `10`, unsupported fallback to `0`, other-failure propagation, disconnect mapping, and `-s SER1 shell` argv

## 4. App management domain

> depends: 2 | files: src/apps.rs, tests/apps.rs | parallel: yes

- [x] 4.1 Implement inventory command builders and parsers for active user apps (`pm list packages --user <id> -3`), active system apps (`-s`), and restorable apps (`-s -u` minus active system packages), rejecting any non-empty line that is not `package:<name>`; verify `tests/apps.rs` covers sample outputs, overlap-diff restorable logic, and malformed lines, and `cargo test apps` passes
  - Evidence: `cargo test --test apps` -> 18 passed (inventory lists, restorable diff, malformed lines, argv/serial pinning, filtering, mutations/failures); `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` clean
- [x] 4.2 Implement the combined app filter (case-insensitive package substring plus type all/user/system/restorable) with match counts and a distinct no-matches-versus-empty-inventory result; verify unit tests cover combined criteria, case folding, and empty inventory, and `cargo test apps` passes
  - Evidence: `cargo test --test apps` -> 18 passed including combined search/type filters, `FilterResult::{EmptyInventory, NoMatches, Matches}` counts
- [x] 4.3 Implement mutation builders and result parsing for user-app uninstall (`pm uninstall --user <id>`), system debloat (same command restricted to system packages), and restore (`cmd package install-existing --user <id>`), reporting non-zero exits and `DELETE_FAILED_*` text as failures; verify `tests/apps.rs` with `FakeAdb` asserts exact argv, serial pinning, success, and failure paths, and `cargo test apps` passes
  - Evidence: `cargo test --test apps` -> 18 passed asserting exact argv, `-s` pinning, wrong-kind refusal without command, success, `DELETE_FAILED_*`/`Failure`/non-zero/disconnect failures

## 5. Optimization domain

> depends: 2 | files: src/optimize.rs, tests/optimize.rs | parallel: yes

- [x] 5.1 Implement storage (`df -k /data`) and memory (`cat /proc/meminfo`) read commands, parsers, and human-readable formatting, marking missing or unparseable metrics unavailable with the error; verify `tests/optimize.rs` covers typical and OEM-variant outputs plus malformed output, and `cargo test optimize` passes
  - Evidence: `cargo test --test optimize` -> 23 passed covering typical/wrapped/variant storage, meminfo, malformed output, `Metric::Unavailable`, and formatting
- [x] 5.2 Implement cleanup command wrappers for cache trim (`pm trim-caches 999G`) and stop background apps (`am kill-all`) with exit/output failure propagation; verify `tests/optimize.rs` with `FakeAdb` asserts argv, serial pinning, success, and failure, and `cargo test optimize` passes
  - Evidence: `cargo test --test optimize` -> 23 passed including exact argv `-s <serial> shell pm trim-caches 999G` / `am kill-all`, failure propagation, disconnect
- [x] 5.3 Implement tweak read/write commands and value parsing for the three animation scales, stay-awake-while-charging (`stay_on_while_plugged_in`, non-zero means on, write 7/0), and don't-keep-activities (`always_finish_activities`, write 1/0), with defaults (scales 1, others 0) and unavailable handling for unparseable or missing values; verify tests cover reads, writes, defaults, and unavailable values, and `cargo test optimize` passes
  - Evidence: `cargo test --test optimize` -> 23 passed covering reads/writes, defaults, `AnimationScale` values, per-tweak unavailable values, and serial pinning
- [x] 5.4 Implement reset-tweaks that writes all defaults, collects per-tweak failures instead of stopping or claiming full success, never touches `miui_optimization`, and re-reads all values from the device; verify `tests/optimize.rs` covers all-success, partial-failure, and re-read assertions with `FakeAdb`, and `cargo test optimize` passes
  - Evidence: `cargo test --test optimize` -> 23 passed including all-success reset, partial-failure collection, five-write order, re-read values, and asserted absence of `miui_optimization`; `cargo clippy --all-targets -- -D warnings` clean

## 6. Xiaomi MIUI domain

> depends: 2, 4 | files: src/miui.rs, tests/miui.rs | parallel: yes

- [x] 6.1 Implement Xiaomi ROM detection and parsing of `getprop` properties: HyperOS (`ro.mi.os.version.name`/`.code`) checked before MIUI (`ro.miui.ui.version.name`/`.code`), non-Xiaomi classification, version and region (first non-empty of `ro.miui.build.region`, `ro.miui.region`, `ro.vendor.miui.region`, else unknown), and read-failure unavailable state; verify `tests/miui.rs` covers MIUI-only, HyperOS-only, both present, neither, missing region, and failed query, and `cargo test miui` passes
  - Evidence: `cargo test --test miui` -> 17 passed including MIUI-only, HyperOS-only, both-present precedence, neither, region/version fallbacks, and read error propagation
- [x] 6.2 Implement MIUI Optimization read/parse (`settings get secure miui_optimization`: `1` enabled, `0` disabled, anything else/empty/failure unavailable) and write builder (`settings put secure miui_optimization 0|1`) with re-read after write and a permission/security rejection hint mentioning USB debugging (Security settings), never emitting any reboot command; verify `tests/miui.rs` with `FakeAdb` asserts exact argv, value parsing, permission failure hint, re-read, and absence of reboot, and `cargo test miui` passes
  - Evidence: `cargo test --test miui` -> 17 passed asserting `settings get/put secure miui_optimization 0|1`, value parsing/unavailable states, rejection hint containing "USB debugging (Security settings)", re-read after success and rejection, and no argv containing `reboot`
- [x] 6.3 Implement the curated preset table (Ads & telemetry, GetApps & promos, Optional stock apps with the packages from design.md), category listing with present counts, and preview computation marking each curated package active/will-debloat, restorable/already-debloated/skipped, or absent/skipped; verify `tests/miui.rs` asserts unique curated packages, forbids `com.miui.securitycenter`, `com.miui.home`, and `com.android.*`, covers all three preview states, zero-installed categories, and a device inventory with core packages installed, and `cargo test miui` passes
  - Evidence: `cargo test --test miui` -> 17 passed asserting curated table matches design, unique packages, forbidden core packages excluded even when installed, preview states/counts, zero-installed category
- [x] 6.4 Implement preset apply orchestration: only installed curated packages, one `pm uninstall --user <id> <pkg>` per package sequentially through the existing app debloat builder, skip restorable/absent packages with no command, continue after a failure, report per-package success/failure/skip with messages, emit current package/progress per package, re-fetch inventory at the end, and never emit reboot; verify `tests/miui.rs` with `FakeAdb` covers order, skips, partial failure, refreshed inventory, progress events, and exact argv, and `cargo test miui` passes and `cargo clippy -- -D warnings` is clean
  - Evidence: `cargo test --test miui` -> 17 passed covering apply order/skips/partial failure/timeout continuation/progress messages/refreshed inventory/exact argv and disconnect propagation; `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` clean

## 7. Application controller and flows

> depends: 2, 3, 4, 5, 6 | files: src/app.rs, tests/flows.rs | parallel: no

- [x] 7.1 Implement the `App` state model and pure key handling for picker, main, apps, optimize, and MIUI screens (including category preview): keyboard navigation, back preserving device selection, `/` search editing, `t` type cycling, refresh, MIUI entry present only for MIUI/HyperOS devices and unreachable for non-Xiaomi or before device selection, Enter handling on MIUI rows/previews, and clearing device-scoped state (including ROM/MIUI state) on device switch; verify unit tests in `src/app.rs` and `cargo test app` passes
  - Evidence: `cargo test app` -> 10 `app::tests` passed covering start-on-picker, authorization gating, search edit/type cycle/clamping, HyperOS/non-Xiaomi gating, device-switch clearing, confirmation defaults; `src/app.rs` exposes App/Key/Screen state and `key_hints()`
- [x] 7.2 Implement confirmation dialog state with Cancel focused by default, Esc/Cancel closing without side effects, and dialog content naming action, device serial, target, consequence, and irreversibility where applicable; include MIUI Optimization consequences (reboot may be needed, USB debugging (Security settings) may be required) and preset apply listing every package to debloat; keep all MIUI actions disabled on HyperOS so they never open a confirmation or send argv; verify `tests/flows.rs` with `FakeAdb` asserts every mutating action (including MIUI toggle and category apply) sends no argv on cancel and the expected argv only after explicit confirmation
  - Evidence: `cargo test flows` -> 23 passed including cancel-sends-no-argv and confirm-sends-expected-argv for uninstall, system debloat, restore, trim, stop background apps, tweak edit, reset, MIUI Optimization toggle, and category apply; dialog content/irreversible checks asserted
- [x] 7.3 Implement the action worker (thread plus channel), busy state, single-action-at-a-time gating, re-read-after-mutation merging, result/error reporting, quit blocking while busy, and disconnect handling that fails the action and routes to the refreshed picker without targeting another device; for preset apply propagate per-package progress (category + current package) into the busy state; verify `tests/flows.rs` with a blocking `FakeAdb` proves second mutations are ignored while busy, quit is blocked then allowed after completion, errors leave the screen usable, progress shows category and current package, and disconnect sends no command to another serial
  - Evidence: `cargo test flows` -> 23 passed, including `flows_busy_blocks_second_actions_and_quit_until_action_finishes` (blocking FakeAdb), progress text assertions (`Debloating ... (n/total): package`), and `flows_disconnect_during_action_routes_to_refreshed_picker_without_targeting_other_serial`
- [x] 7.4 Add end-to-end flow tests in `tests/flows.rs` covering selection, inventory filtering, uninstall/debloat/restore, stats refresh, cache trim, stop background apps, tweak edits, partial reset failure, device switch clearing, MIUI detection/version/region, MIUI Optimization read/cancel/confirm/permission-failure, category preview/apply cancel/partial failure, restorable visibility after preset apply, and HyperOS read-only gating, asserting all device argv is pinned to the selected serial; verify `cargo test flows` passes
  - Evidence: `cargo test flows` -> 23 passed covering all listed flows with serial-pinning assertions; full `cargo test` -> 122 passed across 8 test binaries; `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` clean; also fixed a pre-existing ETXTBSY test race in `tests/adb_cli.rs` (serialized temporary-script tests) and stress-ran it 30/30 clean

## 8. Terminal UI, entrypoint, and README

> depends: 7 | files: src/ui.rs, src/main.rs, tests/ui.rs, README.md | parallel: no

- [x] 8.1 Render every screen, confirmation dialog, busy indicator, result/error banner, and the terminal-too-small state from `App` state with ratatui, including per-screen key hints, persistent device serial header, main-view MIUI entry only when available, the MIUI panel with version/region/MIUI Optimization state and category list, category preview states and counts, HyperOS read-only notice with disabled actions, and MIUI confirm dialogs/result summaries; verify `tests/ui.rs` uses a ratatui `TestBackend` to assert each of these plus busy/result/error visibility, too-small message, and recovery after resize, and `cargo test ui` passes
  - Evidence: `cargo test --test ui` -> 14 passed on ratatui `TestBackend` covering all screens, hints, dialogs, busy/progress, banners/styles, too-small + resize recovery, ADB-missing output, and guard restore
- [x] 8.2 Wire the real entrypoint in `src/main.rs`: terminal raw-mode/alternate-screen guard with panic hook restore, crossterm event loop with poll timeout draining worker results/progress, resize redraws, and robustness to events while busy; verify `cargo build --release` succeeds, `tests/ui.rs` covers guard restore on error, and a pty smoke run with a fake `ADB` script via `script` shows no panic and clean terminal restore
  - Evidence: `cargo build --release` exits 0; `tests/ui.rs` `terminal_guard_restores_on_normal_exit_error_and_explicit_restore` passes; pty smoke via `script -qec` with fake `ADB` script exits 0 with `\x1b[?1049h`, `\x1b[?1049l`, `\x1b[?25h`, picker text, and 0 panics; missing-adb run exits 1 with actionable message
- [x] 8.3 Write `README.md` with prerequisites (Rust via rustup, Android SDK platform-tools, USB debugging, and for MIUI Optimization on Xiaomi phones: Developer options → "USB debugging (Security settings)", Xiaomi account on some builds, possible reboot needed), build/run commands, the complete key reference, safety confirmations, the curated MIUI preset categories and region/firmware variability caveat, and rollback steps for uninstalls, debloat, MIUI preset packages, MIUI Optimization (toggle back to enabled), and tweaks, plus a manual real-device smoke checklist (including Xiaomi MIUI detection and HyperOS read-only behavior if a device is available); verify each documented key exists in `src/app.rs` handlers and each documented cargo command succeeds when run as written
  - Evidence: README has prerequisites, build/run, per-screen key reference matched against `src/app.rs` handlers/hints (`handle_key`, `key_hints`), safety, curated MIUI table with caveat, rollback commands, and 10-step smoke checklist; documented `cargo build --release`, `cargo build`, `cargo test`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` succeed
- [x] 8.4 Run full verification: `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test` all pass on the finished crate, and all tracked tasks except the review gate are checked
  - Evidence: `cargo fmt --check` exit 0; `cargo clippy --all-targets -- -D warnings` exit 0; `cargo test` -> 136 passed across 8 test binaries (19 lib + 8 adb_cli + 18 apps + 14 device + 23 flows + 17 miui + 23 optimize + 14 ui), 0 failed; `cargo build --release` exit 0

## 9. Review gate

> depends: all | files: review.md | parallel: no

- [x] 9.1 Review the change following `openspec instructions review --change "add-android-maintenance-tui" --json` and verify review.md has verdict PASS or PASS WITH ACCEPTED RISK, plus recorded user approval for tier L
  - Evidence: `review.md` verdict PASS, `Approval: approved by user, 2026-12-31`; independent 3-reviewer round + fix verification completed (1 fix round); final `cargo test` -> 171 passed, `cargo fmt --check` / `cargo clippy --all-targets -- -D warnings` clean

## Workflow follow-up

- After the review gate is checked and the user approves, archive the change with `openspec archive add-android-maintenance-tui`.
- Run the README manual smoke checklist on a real USB-connected Xiaomi phone running MIUI before relying on the app day to day, including the MIUI Optimization toggle and one curated preset package restore.
