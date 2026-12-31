# android-maintenance

Terminal UI to maintain an Android phone over USB ADB. Built in Rust with Ratatui and Crossterm; nothing is installed on the phone.

![android-maintenance MIUI category preview](docs/screenshot.png)

## Features

- **Tabbed TUI shell** — top bar with the selected serial/ROM, device-aware tabs (Apps, Optimize, MIUI only on Xiaomi), bordered panels, status footer, `?` Help, and `s` session History.
- **Device picker** — finds `adb`, lists devices with state badges and guidance (`unauthorized`, `offline`, `no permissions`), pins every command to the selected serial.
- **Apps** — filter/search user, system, and restorable packages; uninstall user apps; debloat/restore system apps for the current user only.
- **Optimize** — storage/RAM overview, trim caches, stop background apps, animation scales, stay-awake-while-charging, don't-keep-activities, reset tweaks.
- **MIUI tools** — detects Xiaomi/Redmi/POCO MIUI or HyperOS; toggles MIUI Optimization; curated debloat presets with preview, confirmation, progress bar, and per-package results. HyperOS is read-only.
- **Safety** — every mutating action requires confirmation naming the device, target, and consequence; Cancel is the default; one action runs at a time; errors and full results stay readable in History; the app never reboots the phone.

## Requirements

- Rust stable via [rustup](https://rustup.rs).
- Android SDK platform-tools (`adb`). Lookup order: `ADB`, `PATH`, `$ANDROID_HOME/platform-tools/adb`, `$ANDROID_SDK_ROOT/platform-tools/adb`, `~/Android/Sdk/platform-tools/adb`.
- Phone: USB debugging enabled, USB connected, RSA prompt accepted.
- Xiaomi MIUI Optimization toggle: enable Developer options → **USB debugging (Security settings)** on the phone (a Xiaomi account may be required); the change may need a manual reboot.

## Run

```sh
cargo build --release
./target/release/android-maintenance

# explicit adb binary
ADB=/path/to/platform-tools/adb ./target/release/android-maintenance
```

Prebuilt Linux binary: [Releases](https://github.com/FerikHelix/android-maintenance/releases).

## Keys

Global: arrows or `j`/`k` move, `Tab`/`Shift-Tab` switch tabs on shell screens, `?` Help, `s` History, `R` refresh current view, `d` change device, `q` quit (blocked while an action runs), `Enter` select/activate, `Esc` back/cancel.

| Screen | Keys |
|---|---|
| Picker | `Up/Down` or `k/j` select, `Enter` connect (authorized only), `R` refresh, `?` Help, `s` History, `q` quit |
| Apps | `Up/Down` or `k/j` select, `/` search (`Enter`/`Esc` finish, `Backspace` delete), `t` cycle type filter, `u` uninstall user app / debloat system app, `r` restore restorable app, `R` refresh |
| Optimize | `Up/Down` or `k/j` select tweak, `Enter` change, `c` trim caches, `b` stop background apps, `x` reset tweaks, `R` refresh, `Esc` back to Apps |
| MIUI | `Up/Down` or `k/j` select, `Enter` toggle MIUI Optimization / open category preview, `R` refresh, `Esc` back to Apps (HyperOS is read-only) |
| MIUI preview | `Up/Down` or `k/j` scroll, `Enter` apply preset (when available), `R` refresh, `Esc` back |
| Confirmation | `Left`/`Right`/`Tab` switch button (Cancel focused by default), `Enter` activate, `Esc` cancel, `Up/Down` or `j/k` scroll dialog/package list |
| Help (`?`) | `Up/Down` or `j/k` scroll, `PageUp`/`PageDown` page, `Esc`/`?`/`Enter` close, `q` quit |
| History (`s`) | `Up/Down` or `j/k` scroll, `PageUp`/`PageDown` page, `Esc`/`s`/`Enter` close, `q` quit; opens at the newest entry |

## Safety and rollback

- **User app uninstall is irreversible by the app**: the app and its data are removed for the current user.
- **System debloat and MIUI presets** remove a package only for the current user; the system image is untouched. Restore from **Apps → type filter `restorable` → `r`**, or run:

  ```sh
  adb -s <serial> shell cmd package install-existing --user <id> <package>
  ```

- **MIUI Optimization** default is enabled (`1`). Toggle back in the MIUI panel or run:

  ```sh
  adb -s <serial> shell settings put secure miui_optimization 1
  ```

  Reboot manually if the phone requires it.

- **Tweaks**: use Optimize → `x` (Reset tweaks), or set defaults with `adb -s <serial> shell settings put global <key> <value>`:
  `window_animation_scale 1`, `transition_animation_scale 1`, `animator_duration_scale 1`, `stay_on_while_plugged_in 0`, `always_finish_activities 0`.

Device disconnect fails the action and returns to the refreshed picker; the app never retries against another device.

## MIUI presets

Only the curated allowlist is used, and only packages currently installed as active system apps are debloated. Already debloated and absent packages are skipped. Package availability varies by region/firmware.

- **Ads & telemetry**: `com.miui.msa.global`, `com.miui.analytics`, `com.miui.systemAdSolution`
- **GetApps & promos**: `com.xiaomi.mipicks`, `com.xiaomi.glgm`, `com.miui.android.fashiongallery`, `com.miui.hybrid`, `com.miui.hybrid.accessory`
- **Optional stock apps**: `com.mi.globalbrowser`, `com.miui.videoplayer`, `com.miui.player`, `com.miui.fm`, `com.xiaomi.midrop`, `com.xiaomi.scanner`, `com.miui.notes`, `com.miui.weather2`

Core packages (`com.miui.securitycenter`, `com.miui.home`, `com.android.*`) are never in any preset.

## Test

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

Test once on a real phone (rollback commands above) before relying on it.
