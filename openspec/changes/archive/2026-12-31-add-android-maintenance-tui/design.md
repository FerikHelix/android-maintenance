# Design

## Context

See `proposal.md` for motivation, scope, and tier (L). The repository is empty apart from `openspec/`. The host is Linux with an Android SDK at `~/Android/Sdk` (platform-tools `adb` 1.0.41) and no Rust toolchain installed yet. The app is a single terminal binary that shells out to `adb`; nothing is installed on the phone. Every state change goes through the adb daemon on the host and the phone's shell user, so no root or special permissions are available. The target is any Xiaomi/Redmi/POCO phone running MIUI (the user's current Poco M5s is one instance, not a hardcoded target); HyperOS is detected and labeled but kept read-only for MIUI-only actions.

## Goals / Non-Goals

**Goals:**

- One Rust binary with a keyboard-driven TUI that works on a plain Linux terminal.
- All device interaction behind a narrow, testable command layer so every screen and action can be verified without a physical phone.
- Reversible-by-default operations: system debloat, MIUI preset debloat, MIUI Optimization, and tweaks have explicit restore/reset paths; irreversible user-app uninstall is clearly marked.
- Vendor-aware MIUI tools gated by device detection rather than phone model, with HyperOS shown read-only.
- A responsive UI: ADB commands never run on the render/event thread.

**Non-Goals:**

- Root, custom ROMs, wireless ADB pairing, or non-Linux hosts.
- HyperOS actions or tweaks; HyperOS is detected and labeled only.
- MIUI account/cloud features, autostart or battery-profile management, automatic rebooting, or other proprietary controls not available through `adb shell` without root.
- Persisting history or state across runs; the phone is the source of truth (re-read values after every change).
- Displaying app icons, app labels for arbitrary packages, or per-app cache sizes in this version; package names and type labels are enough.
- A plugin/scripting interface, user-editable package lists, or free-form shell runner.

## Decisions

### UI stack: ratatui + crossterm, synchronous event loop

`ratatui` for rendering and `crossterm` for raw mode, alternate screen, key events, and resize events. The event loop polls terminal events with a short timeout and also drains a result channel from the action worker. No async runtime is needed because only one action runs at a time.

- Alternatives: `cursive` (higher-level, less control over custom layouts and key handling), `tokio` + async ADB client (extra runtime dependency for a single blocking operation; `std::process` in a worker thread is simpler).
- Terminal setup/restore is wrapped in a guard and a panic hook so raw mode and the alternate screen are restored on any exit path. Minimum usable size is 60x16; below that the only rendered content is a "terminal too small" message, and normal rendering resumes when resized back.

### Command layer: `Adb` trait with a real and a fake implementation

A small `AdbRunner` abstraction executes an argument vector and returns `{ exit_code, stdout, stderr }` with a timeout. The real implementation runs the resolved `adb` path with that vector; device-scoped command builders include `-s <serial>` themselves (`adb devices -l` is the only device-less vector), so pinning to the selected serial is directly visible to the fake runner and its tests. Higher-level command builders (inventory, tweaks, cleanup, uninstall) are pure functions that produce argument lists and parse output, so they are unit-testable independently of process execution.

- ADB path resolution order is fixed by the spec: `ADB` env var, `PATH`, `$ANDROID_HOME/platform-tools/adb`, `$ANDROID_SDK_ROOT/platform-tools/adb`, `$HOME/Android/Sdk/platform-tools/adb`. The resolved path is checked by running `adb version`; a missing or non-runnable binary becomes a startup error screen, not a panic.
- Timeouts: 5 s for reads and quick commands, 30 s for mutating commands (`pm uninstall`, `cmd package install-existing`, `pm trim-caches`). On timeout the child is killed and the action fails with a timeout error.
- Errors are a typed enum: `AdbMissing`, `Timeout`, `CommandFailed { command, exit, stderr }`, `Parse { what, output }`, `Disconnected { serial }`. Stderr containing `device ... not found`, `no devices/emulators found`, or `device offline` maps to `Disconnected` so the UI can show the disconnect message and route back to the picker.
- Tests use a scripted fake runner that records every invocation and returns queued stdout/stderr/exit values. This is how specs about "no command is sent on cancel", "targets only the selected serial", and "re-reads values after change" are verified. Parsers are tested against captured real outputs from several Android versions and OEMs. A fake `adb` shell script also exercises the real process runner path end to end without a phone.

### State model and action worker

`App` is a state machine holding selected device (serial, model, user id, ROM classification), current screen (Picker, Main, Apps, Optimize, Miui, plus category preview), per-screen cursor/filter state, an optional confirmation dialog, an optional busy action, and the last result/error banner. Screens are data, not widgets; `ui.rs` renders from state and never mutates it.

- Every action, including refreshes, is dispatched to one worker thread via a channel; the UI holds the matching `Receiver`. Only one action runs at a time, satisfying the single-action rule for reads and writes alike. After a mutating action succeeds, the same worker call re-reads the affected state (inventory, tweak values, storage stats, MIUI Optimization value, or preset results) before returning, so the UI applies one consistent result and never shows pre-change values as current.
- The selected device's serial is shown in a persistent header on every screen and in every confirmation dialog.
- Switching devices drops all device-scoped data (inventory, stats, tweak values, MIUI/ROM state, filters and selections) and returns to the picker. A disconnect during an action fails that action; the app does not retry on another device.
- The main view lists Apps, Optimize, and MIUI; the MIUI entry exists only when the device classification is MIUI or HyperOS. On non-Xiaomi devices the screen is unreachable.
- Key handling is a pure function `(state, key) -> (state, optional action)` so navigation, confirmation, busy blocking, and quit blocking are unit-testable without a terminal.

### Device commands (Android shell user, no root)

- Device list: `adb devices -l`, parsed into serial, state, and optional model. Only state `device` is selectable; all other states get the spec's guidance.
- Current user: `am get-current-user` once per device selection, falling back to `0` only if the command is unsupported; the id is then passed explicitly as `--user <id>` on package listing, uninstall, debloat, and restore so work profiles and secondary users are not touched.
- Inventory: active user apps `pm list packages --user <id> -3`, active system apps `pm list packages --user <id> -s`, uninstalled system packages `pm list packages --user <id> -s -u`. Restorable = uninstalled system packages minus active system packages. Output lines must start with `package:`; any other non-empty line is a parse error, not silently skipped.
- Actions: user-app uninstall `pm uninstall --user <id> <pkg>` (if the device reports `DELETE_FAILED_*`, show that text as a failure); system debloat `pm uninstall --user <id> <pkg>` on a system package; restore `cmd package install-existing --user <id> <pkg>`.
- Storage: `df -k /data` (parse total and available 1K blocks from the data row; used = total - available). Memory: `cat /proc/meminfo` (parse `MemTotal` and `MemAvailable`; used = total - available). Format to human-readable units in the UI; if the expected row or key is missing, mark that metric unavailable with the parse error.
- Cleanup: cache trim `pm trim-caches 999G` (a large target so all trimmable cache is freed; app data untouched); stop background apps `am kill-all`.
- Tweaks: animation scales via `settings get/put global window_animation_scale`, `transition_animation_scale`, `animator_duration_scale`; stay awake while charging via `settings get/put global stay_on_while_plugged_in` (on = `7` for AC/USB/wireless, off = `0`, read as on when non-zero); don't keep activities via `settings get/put global always_finish_activities` (`0`/`1`). Defaults for reset: scales `1`, stay-awake `0`, don't-keep-activities `0`. Values are read from the device each time the tweaks view opens or after any change; a missing or non-numeric value is shown as unavailable and not editable.
- Reset tweaks runs the five writes sequentially (three animation scales plus the two toggles), collects per-tweak failures, re-reads all values, and reports the list of failures; it is not all-or-nothing.
- `pm list packages -u` includes system packages disabled by the OEM as well as ones debloated here; all are shown as "not installed for this user" and restorable because the package still exists on the system image. No local journal is kept, so the list is correct across machines and reinstalls.

### Xiaomi MIUI tools (MIUI action; HyperOS read-only)

- Detection (in `src/miui.rs`, pure parsing of `getprop` output on the selected device): read `ro.miui.ui.version.name`, `ro.miui.ui.version.code`, `ro.mi.os.version.name`, `ro.mi.os.version.code`, and the region keys `ro.miui.build.region`, `ro.miui.region`, `ro.vendor.miui.region`. Classification checks HyperOS first: HyperOS when either `ro.mi.os.*` property is non-empty; otherwise MIUI when either `ro.miui.ui.*` property is non-empty; otherwise non-Xiaomi. Version is the raw name property (falling back to the code property, then unknown); region is the first non-empty region key or unknown. A property-read failure marks the MIUI section unavailable with the error without affecting the rest of the session. No model-specific checks; all Xiaomi/Redmi/POCO MIUI devices use the same path.
- Gating: on MIUI the panel offers MIUI Optimization and debloat presets. On HyperOS the panel opens read-only with the detected version and a notice that MIUI-only actions are unavailable; those actions are disabled and produce no command (no "continue anyway"). Non-Xiaomi devices have no MIUI entry.
- MIUI Optimization: read `settings get secure miui_optimization`; exactly `1` means enabled, `0` disabled, anything else (empty, other text, read failure) is unavailable with the error and the toggle is disabled. Write `settings put secure miui_optimization 0|1` only after the generic Confirm dialog adds the MIUI consequence text: affects MIUI system behavior, may require a reboot, and may require enabling Developer options → "USB debugging (Security settings)" on the phone (which can require a Xiaomi account on some builds). Always re-read and display the device's value afterwards; a rejected write shows the device error plus the USB-debugging-security-settings hint. The app never sends `reboot`.
- Curated presets: a static table in `src/miui.rs` maps each category to `(package, label)` entries:
  - Ads & telemetry: `com.miui.msa.global`, `com.miui.analytics`, `com.miui.systemAdSolution`
  - GetApps & promos: `com.xiaomi.mipicks`, `com.xiaomi.glgm`, `com.miui.android.fashiongallery`, `com.miui.hybrid`, `com.miui.hybrid.accessory`
  - Optional stock apps: `com.mi.globalbrowser`, `com.miui.videoplayer`, `com.miui.player`, `com.miui.fm`, `com.xiaomi.midrop`, `com.xiaomi.scanner`, `com.miui.notes`, `com.miui.weather2`
  Unit tests enforce unique packages and forbid `com.miui.securitycenter`, `com.miui.home`, and any `com.android.*` entry. Packages absent from the device are never acted on and package presence is never guessed.
- Preview: comparing the category's curated packages against the latest inventory snapshot (active system set and restorable set) yields per package: active system → "will debloat"; restorable → "already debloated (skipped)"; otherwise → "not on this device (skipped)". Category rows show the present count. If nothing would be debloated, apply is disabled and no confirmation opens.
- Apply: one Confirm dialog lists every "will debloat" package with label, the serial, category, and the consequence "removed for this user only; restore in Apps". On confirm, the worker runs the existing app debloat command builder (`pm uninstall --user <id> <pkg>`) sequentially for those packages only; skipped packages get no command. Each result is recorded (success; failure with device message; skipped reason) and a failure does not stop later packages. After the loop the inventory is re-fetched, and the worker returns the per-package summary plus the refreshed inventory. The busy indicator names the category and current package (e.g. "Debloating GetApps & promos (2/5): com.xiaomi.mipicks"). Restore stays the existing app-management action.
- No new ADB layer: MIUI builders are pure functions returning argument vectors run through `AdbRunner`, so the same fake-runner harness covers all MIUI behavior.

### Confirmation and key conventions

All mutating actions open a `Confirm` dialog whose data includes title, target line (serial + package, package list, or setting), consequence text, and an `irreversible` flag. The dialog's focused button is Cancel; Left/Right/Tab switch buttons and Enter activates the focused one; Esc cancels. Only activating Confirm dispatches the mutation. Uninstall dialogs include "cannot be undone"; debloat and preset-apply dialogs say the app is "removed for this user only and can be restored"; reset says it restores tweaks to defaults; MIUI Optimization states the new value, possible reboot, and the USB debugging (Security settings) requirement; HyperOS read-only panels never open a confirmation.

Keys: arrows and `j`/`k` move, Enter selects/activates, Esc backs out or closes, `q` quits (blocked while busy with a wait message), `/` edits the app search, `t` cycles the app type filter, `u` requests uninstall/debloat, `r` restores on a restorable app, `R` refreshes the current screen, and the optimize screen uses single-key actions for trim, stop background apps, tweak editing, and reset. On the MIUI screen, Enter toggles MIUI Optimization on its row or opens the selected category preview, and Enter inside the preview opens the apply confirmation; Enter does nothing on disabled HyperOS actions. A hint line on every screen lists only the keys valid there. While busy, mutating keys are ignored but resize and redraw still work.

## Risks / Trade-offs

- [OEM/Android differences in `df`, `/proc/meminfo`, and `settings` output] → lenient parsers tested against captured outputs from several versions, plus explicit "unavailable + error" rendering; never substitute guessed values.
- [`pm trim-caches 999G` may be rejected on some builds] → failure is surfaced as a normal action error; the command stays in one builder so the argument can be adjusted after testing on a real device without touching UI code.
- [Uninstalling a user app erases data and cannot be undone] → confirmation names the package and irreversibility, dialog defaults to Cancel, and the app never auto-confirms. README states the risk.
- [Restorable list includes OEM-disabled packages the user never touched] → labeled "not installed for this user" in the UI; restoring only reinstalls an existing system package and requires confirmation.
- [Killing the adb client on timeout may not stop a remote shell command] → mutating commands are short and idempotent where possible; results are re-read from the device after every change, and a timeout is reported as a failure.
- [Tests cannot depend on a physical phone] → fake runner plus fake `adb` script cover command dispatch and parsing; real-device smoke check is a documented manual step in the README. If a real device is attached, the manual check is performed once.
- [MIUI Optimization key, namespace, or value differs by build, or the write needs security settings] → read from the secure settings namespace, treat non-0/1/empty as unavailable, show the USB debugging (Security settings) hint on rejection, always re-read after writing, never auto-reboot; README documents the phone-side requirement and that some builds ignore the write.
- [MIUI package names vary by region/version, and removing the wrong system package can break features or boot] → fixed curated allowlist with guard tests excluding core packages (`com.miui.securitycenter`, `com.miui.home`, `com.android.*`); only installed curated packages are touched; the confirmation names each package; everything is restorable from Apps; inventory is re-read after apply.
- [Newer HyperOS/Android builds can reject system debloat or remove vendor controls] → HyperOS panels are read-only with actions disabled; device failures are shown per package and failed packages remain active; no success is claimed for rejected commands.
- [Devices may expose both MIUI and HyperOS properties] → HyperOS is checked before MIUI and fixtures cover both-properties, MIUI-only, HyperOS-only, and neither cases.
- [Rust toolchain is missing on this machine] → first task installs `rustup` stable and verifies `cargo`/`rustc`; no other machine setup is required.

## Migration Plan

Greenfield change; there is no existing application or data to migrate.

1. Install the Rust toolchain (rustup, stable), then build with `cargo build --release`; the binary is `target/release/android-maintenance`.
2. Run it with the phone connected over USB and USB debugging authorized. On Xiaomi MIUI, the MIUI Optimization toggle additionally needs Developer options → "USB debugging (Security settings)" enabled on the phone. No phone-side installation is required.
3. Rollback of the app: quit it and delete the binary/crate; the host has no daemon or config besides the optional `ADB` env var.
4. Rollback of phone changes: debloated system apps and curated MIUI preset packages are restored from the Restorable list (or `adb shell cmd package install-existing --user 0 <pkg>`); MIUI Optimization is toggled back to enabled, its default (`settings put secure miui_optimization 1`, reboot if the phone requires it); tweaks are reverted with Reset tweaks (or the corresponding `settings put global` defaults); uninstalled user apps must be reinstalled from their source and their data is not recoverable.
5. README documents the same rollback steps, the MIUI package/region variability caveat, and that preset debloat touches only the curated list.

## Open Questions

None.
