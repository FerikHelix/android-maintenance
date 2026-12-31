# Proposal

**Tier:** L - operates on a real phone with hard-to-undo actions (uninstalls lose app data), changes device-wide settings including vendor-specific secure settings, and spans the Rust TUI plus the Android device over ADB.

## Why

Maintaining an Android phone from a laptop currently means remembering dozens of `adb shell` commands for checking devices, clearing junk, tuning settings, and removing bloatware. Xiaomi/Redmi/POCO phones on MIUI add vendor-specific chores (the MIUI Optimization toggle, ads/telemetry packages, preinstalled Xiaomi apps) that generic Android tools do not cover. This project gives the user one keyboard-driven terminal app that makes those tasks discoverable, safe, and observable over USB ADB, generalized to any Xiaomi phone running MIUI rather than one model.

## What Changes

- New Rust terminal application (crate/binary `android-maintenance`) for Linux desktop, driving a phone through the Android SDK `adb` binary.
- Device picker: detects `adb`, lists attached devices with their state (`device`, `unauthorized`, `offline`, no permission), lets the user choose one, and pins every later command to that serial.
- App manager: browses and filters installed apps (user vs system), uninstalls user-installed apps, debloats system apps for the current user in a reversible way, and restores debloated apps.
- Optimizer: shows storage and memory overview, trims app caches, stops background apps, and applies reversible device tweaks (animation scales, stay awake while charging, don't keep activities) with a reset-to-defaults action.
- MIUI tools (Xiaomi MIUI devices only, with HyperOS detected separately):
  - Identifies the Xiaomi ROM (MIUI version and region, or HyperOS version) from device properties and shows it in the UI.
  - Reversible MIUI Optimization toggle (`miui_optimization` secure setting) with confirmation, explicit guidance about the phone's "USB debugging (Security settings)" requirement, permission-failure hints, and no automatic reboot.
  - Curated MIUI debloat presets grouped into categories (Ads & telemetry, GetApps & promos, Optional stock apps). A preview shows which packages are installed, already debloated, or absent; one confirmation lists the packages that will be debloated; packages are removed for the current user sequentially with per-package results and remain restorable through the app manager.
  - On HyperOS, the panel reports the detected version read-only and all MIUI-only actions are disabled; non-Xiaomi devices do not see the MIUI section.
- Safety and feedback: destructive actions require explicit confirmation naming the target and effect; long-running commands show progress; failures are reported in the UI without leaving stale state.
- Initial project scaffolding: Cargo crate, test setup, and a README with prerequisites, keys, and rollback steps.

## Capabilities

### New Capabilities

- `device-connection`: ADB discovery, device enumeration and state reporting, picking one target device, and handling disconnects.
- `app-management`: installed app inventory with filtering, uninstalling user apps, reversible system-app debloat for the current user, and restoring debloated apps.
- `device-optimization`: storage/memory overview, cache trimming, stopping background apps, and reversible device tweaks with reset.
- `miui-tools`: Xiaomi MIUI/HyperOS detection and version display, the MIUI Optimization toggle, curated MIUI debloat presets, and HyperOS gating of MIUI-only actions.
- `tui-experience`: screen navigation and keyboard model, confirmation prompts, progress/result feedback, and error presentation.

### Modified Capabilities

- None (greenfield project; no existing specs).

## Non-Goals

- Root-only operations, such as removing a system app for all users or editing protected system partitions.
- Wireless ADB pairing, a device-side companion app, or non-Linux host platforms.
- HyperOS-specific actions or tweaks; HyperOS is detected and labeled, but MIUI-only actions are disabled there.
- MIUI account/cloud features, autostart or battery-profile management, or other proprietary controls not available through `adb shell` without root.
- Automatically rebooting the phone after changing MIUI Optimization or any other setting.
- Bulk removal of arbitrary packages; MIUI presets act only on the curated allowlist, which excludes core system packages, and never on packages that are not installed.
- App backup, APK extraction, a file manager, or operating on several phones at once.
- A free-form shell command runner in this version.
- Guaranteeing every command works on every OEM/Android/MIUI version; unsupported commands must surface a clear error instead.

## Impact

- Greenfield Rust crate at the repository root (currently only `openspec/` exists): `Cargo.toml`, `src/`, `tests/`, `README.md`.
- New MIUI-specific module (`src/miui.rs`), its tests, and fixture data for MIUI/HyperOS properties, `settings` output, and package lists; no new runtime dependency beyond the planned TUI crates.
- Runtime dependency on an `adb` executable from Android SDK platform-tools; the Rust toolchain is not yet installed on this machine (needs rustup).
- Confirmed actions mutate real device state (uninstalled apps, trimmed caches, changed settings, toggled MIUI Optimization). System-app debloat is restorable; user-app uninstall and its data are not. MIUI package names and setting behavior vary by model, region, and MIUI/HyperOS version.
- On Xiaomi phones, writing `miui_optimization` may require enabling Developer options → "USB debugging (Security settings)" and may only take effect after a reboot; some builds reject or ignore the write.

## Decisions

| Question | Chosen | Turned down | Decided by |
|---|---|---|---|
| Optimization scope | Safe cleanup (cache trim, stop background apps, storage/memory overview) plus device tweaks (animation scales, stay-awake-while-charging, don't-keep-activities) and reset | Cleanup only; cleanup plus free-form shell runner | user |
| Uninstall scope | Uninstall user apps; debloat system apps per current user (`pm uninstall --user 0`) with restore (`cmd package install-existing`) | User apps only; root-based full uninstall | user |
| Device handling | Multi-device picker showing ADB state; all commands pinned to the chosen serial | Single-device auto-connect | user |
| MIUI toolkit scope | Xiaomi MIUI panel with MIUI/HyperOS version and region, reversible MIUI Optimization toggle, and curated debloat category presets; general optimization stays as planned | Toggle only; extra MIUI secure-setting toggles | user |
| MIUI preset behavior | Category presets; preview of installed/already-debloated/absent packages; one confirmation per category listing every package to debloat; sequential apply with per-package results; restorable | Single fixed safety preset; per-app only | user |
| HyperOS handling | Detect and label both, checking HyperOS before MIUI; MIUI actions enabled only on MIUI; HyperOS shows a read-only panel with actions disabled | Enable tools on both with warning; MIUI-only without HyperOS labeling | user |
| MIUI panel placement | Separate MIUI section on the main view, listed only for detected Xiaomi MIUI/HyperOS devices | Inside Optimize screen; filters inside Apps screen | user |
| MIUI Optimization reset and reboot | Never reboot automatically; excluded from general Reset tweaks and toggled off/on only from the MIUI panel; default is enabled (1) | Include in reset; offer automatic reboot | assumed |
| Curated package list | Fixed in-repo allowlist of documented Xiaomi/MIUI bloat packages per category, with tests forbidding core packages; only packages present on the device are acted on | User-editable lists or shell runner | assumed |
| Confirmation and error behavior | Explicit confirmation naming target and consequence before destructive actions; inline errors, no silent failure | Perform immediately with undo where possible | assumed |
| Project config | Save stack/context draft and review-before-archive guidance in `openspec/config.yaml` | Save context only; skip both | user |
