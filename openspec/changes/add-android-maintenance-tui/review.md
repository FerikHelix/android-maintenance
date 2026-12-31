# Review

**Verdict:** PASS
**Tier:** L
**Approval:** approved by user, 2026-12-31
**Rounds:** 1
**Independent:** yes
**Reviewed:** Baseline `no git` (repository initialized after baseline; no commits) -> current working tree. Reviewed files named in the task groups: `Cargo.toml`, `Cargo.lock`, `.gitignore`, `src/lib.rs`, `src/main.rs`, `src/adb.rs`, `src/device.rs`, `src/apps.rs`, `src/optimize.rs`, `src/miui.rs`, `src/app.rs`, `src/ui.rs`, `tests/support/mod.rs`, `tests/adb_cli.rs`, `tests/device.rs`, `tests/apps.rs`, `tests/optimize.rs`, `tests/miui.rs`, `tests/flows.rs`, `tests/ui.rs`, `README.md`. Nothing reviewed was left out. After the reviewers' last full look, a small MINOR fix (tweak hard-write wording in `src/app.rs` plus regression test in `tests/flows.rs`) was made and re-verified by the fix-verification reviewer; the open MINOR below was left open.

## Findings

| # | Severity | Location | Problem and failure scenario | Status | Resolution or evidence |
|---|---|---|---|---|---|
| 1 | MAJOR | `src/app.rs`, `src/miui.rs` | MIUI Optimization read failures (e.g. Timeout) kept a stale value displayed and editable; write timeout skipped the mandatory re-read and USB-debugging hint; an exit-0 write ignored by the device could be reported as success. | fixed | Read failures now yield `Metric::Unavailable` with the toggle disabled; refresh applies optimization independently of inventory; write errors (including timeout) add the hint and always re-read; requested-vs-reread mismatch is reported as failure. Tests: `flows_miui_optimization_unavailable_disables_toggle_and_refresh_recovers`, `flows_miui_optimization_write_timeout_and_ignored_write_report_failure`, `miui_change_optimization_write_timeout_records_hint_and_still_rereads`. |
| 2 | MAJOR | `src/ui.rs`, `src/app.rs` | Status/result banner was hard-capped at 3 lines and busy text to 1 line, hiding per-package preset results, reset failures, the MIUI permission hint/re-read state and the current package at 60 columns. | fixed | Compact banner wraps and points to a full scrollable status detail view (`s`); busy text wraps completely; tests at 60x16/60 cols: `ui_long_miui_failure_status_is_readable_in_detail_view_at_60x16`, `ui_optional_preset_result_summary_is_fully_readable_at_60x16`, `ui_reset_partial_failure_details_are_readable_at_60x16`, `ui_busy_progress_wraps_and_shows_current_package_at_60_cols`. |
| 3 | MAJOR | `src/ui.rs`, `src/app.rs` | Confirmation dialog truncated package lists, consequence text and irreversible warnings at the supported 60x16 minimum while Confirm remained activatable. | fixed | Action/device/target/consequence/warning/buttons are pinned; package list is scrollable (`Up/Down` or `j/k`, `Packages X-Y of N` indicator) with clamped App scroll state; long single-target dialogs fit or scroll. Tests: `ui_confirm_dialog_at_60x16_shows_uninstall_warning_and_consequence`, `ui_optional_preset_dialog_at_60x16_scrolls_every_package_and_keeps_actions_visible`, `ui_long_confirm_dialogs_show_full_consequence_at_60x16`. |
| 4 | MAJOR | `src/app.rs`, `src/miui.rs`, `src/optimize.rs` | Post-mutation re-read/refresh failures were reported as mutation failures and discarded successful results for uninstall/debloat/restore, trim caches, tweak change, reset tweaks, MIUI preset apply and optimize refresh. | fixed | Mutation and refresh outcomes are separated: mutation success plus explicit refresh warning/error is reported; disconnect routes to picker while preserving partial summaries (`NotAttempted` for unprocessed preset packages); reset keeps write failures and re-read errors; preset report carries results with `refresh_error`/`abort_error`; optimize uses lenient per-part reads. Tests include `flows_app_mutations_report_success_with_refresh_failure_warning`, `flows_trim_caches_success_stats_refresh_failure_reports_both`, `flows_tweak_change_success_reread_failure_and_mismatch`, `flows_reset_tweaks_reread_failure_keeps_write_failures_and_mismatch_is_failure`, `flows_miui_preset_apply_refresh_failure_reports_summary_and_known_state`, `flows_miui_preset_apply_disconnect_mid_apply_keeps_partial_summary_and_routes_picker`. |
| 5 | MINOR | `src/apps.rs` | Device-reported package names with whitespace, shell metacharacters or a leading `-` were accepted and later passed to `adb shell`, allowing argument/command injection on the device. | fixed | `parse_package_list` validates Android package syntax (dotted identifier segments) and rejects invalid names as Parse errors; tests in `tests/apps.rs` cover metacharacters, spaces, leading dash, bad dots and valid names. |
| 6 | MINOR | `src/apps.rs` | Mutation failure detection was case-sensitive and missed `Error`/`Exception` markers, allowing false success when a device exited 0 while printing an error. | fixed | Line-aware case-insensitive failure classification detects Failure/DELETE_FAILED/Error/Exception markers without flagging package names containing those words; tests added. |
| 7 | MINOR | `src/miui.rs`, `src/app.rs`, `src/optimize.rs` | Writes that exited 0 but did not change the device value were reported as success for MIUI Optimization, tweak changes and reset tweaks. | fixed | Re-read values are compared with requested/default values and mismatches are reported as failures; tests cover ignored MIUI writes, tweak mismatch and reset mismatch. |
| 8 | MINOR | `src/miui.rs`, `src/app.rs` | Disconnect mid-preset or final inventory refresh failure discarded previously recorded per-package results. | fixed | Preset apply returns partial results on refresh failure/disconnect with `NotAttempted` rows and preserved successes/failures; controller routes picker on disconnect while showing the partial summary. Tests added in `tests/miui.rs` and `tests/flows.rs`. |
| 9 | MINOR | `src/optimize.rs`, `src/app.rs` | Optimize refresh hard errors left stale tweak/stats values displayed and editable. | fixed | Lenient reads mark failed metrics/tweaks `Unavailable` with errors while keeping successful halves; tests cover timeout on one tweak/stats and load errors. |
| 10 | MINOR | `src/app.rs` | A stale failure banner remained after a successful explicit refresh retry. | fixed | Successful explicit refreshes clear/replace the stale failure status; automatic post-disconnect picker refresh preserves the disconnect message; tests cover picker/apps/MIUI recovery. |
| 11 | MINOR | `src/adb.rs` | `is_disconnect_stderr` matched any text containing both "device" and "not found", misclassifying e.g. `Failure [Package com.device.foo not found]` as a disconnect. | fixed | Matching is restricted to adb disconnect phrasings (`no devices/emulators found`, `device offline`, device-not-found wording); tests in `src/adb.rs` and `tests/adb_cli.rs`. |
| 12 | MINOR | `src/ui.rs` | Optimize screen clipped bottom tweak rows at 60x16 when a status banner was present. | fixed | Selection-aware windowing keeps the selected tweak visible with a status banner at 60x16; test `ui_optimize_selection_scrolls_into_view_at_60x16_with_status_banner`. |
| 13 | MINOR | `src/adb.rs`, `src/app.rs`, `tests/flows.rs` | Missing direct tests: ADB env precedence through resolve, picker keyboard isolation before selection, non-zero Android user id in end-to-end flows, and regressions for the above. | fixed | Added `adb_env_executable_wins_over_valid_path_adb`, `picker_without_selected_device_cannot_open_apps_optimize_or_miui`, `flows_nonzero_user_id_pins_user_and_serial_for_all_operations`, plus regression tests (suite grew 136 -> 171 tests). |
| 14 | MINOR | `src/main.rs` | Entrypoint terminal guard/panic-hook wiring was only exercised indirectly via the `TerminalGuard` helper. | fixed | `map_key_event` and `run_cleanup_once` extracted and unit-tested, `TerminalGuard` tested; actual crossterm enter/leave/panic-hook calls remain covered by the pty smoke check (exit 0, alt-screen enter/leave, cursor restore, no panic). Acceptable residual test gap. |
| 15 | MINOR | `src/app.rs` | New in fix round: tweak hard write errors (Disconnected/AdbMissing) were reported as "write succeeded, but re-reading failed". | fixed | `write_error` is now recorded for hard write errors; regression test `flows_tweak_change_hard_write_disconnect_does_not_claim_write_succeeded`; delta re-verified by the fix-verification reviewer. |
| 16 | MINOR | `src/app.rs:1770-1777`, `src/app.rs:1828-1834` | New in fix round: status-detail and single-target dialog scroll bounds use character counts, so Down can overshoot the wrapped-line maximum and Up then appears stuck for a few presses. | open | Non-blocking usability MINOR left open; an exact bound needs wrapped-line/viewport-aware clamping. |

## Pre-existing Issues

None (greenfield project; baseline `no git`).

## Spec Coverage

| Requirement / Scenario | Code | Test | Met |
|---|---|---|---|
| device-connection / ADB availability check / adb found on PATH | src/adb.rs, src/device.rs, src/app.rs, src/ui.rs | tests/adb_cli.rs, tests/device.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-connection / ADB availability check / adb missing everywhere | src/adb.rs, src/device.rs, src/app.rs, src/ui.rs | tests/adb_cli.rs, tests/device.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-connection / ADB availability check / ADB environment override | src/adb.rs, src/device.rs, src/app.rs, src/ui.rs | tests/adb_cli.rs, tests/device.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-connection / Device enumeration with states / Several devices attached | src/adb.rs, src/device.rs, src/app.rs, src/ui.rs | tests/adb_cli.rs, tests/device.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-connection / Device enumeration with states / No devices attached | src/adb.rs, src/device.rs, src/app.rs, src/ui.rs | tests/adb_cli.rs, tests/device.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-connection / Device enumeration with states / Unauthorized device guidance | src/adb.rs, src/device.rs, src/app.rs, src/ui.rs | tests/adb_cli.rs, tests/device.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-connection / Device enumeration with states / Manual refresh | src/adb.rs, src/device.rs, src/app.rs, src/ui.rs | tests/adb_cli.rs, tests/device.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-connection / Device enumeration with states / ADB command fails during enumeration | src/adb.rs, src/device.rs, src/app.rs, src/ui.rs | tests/adb_cli.rs, tests/device.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-connection / Single selected target device / Selecting a device | src/adb.rs, src/device.rs, src/app.rs, src/ui.rs | tests/adb_cli.rs, tests/device.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-connection / Single selected target device / Switching devices | src/adb.rs, src/device.rs, src/app.rs, src/ui.rs | tests/adb_cli.rs, tests/device.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-connection / Device disconnect handling / Device disconnects during an action | src/adb.rs, src/device.rs, src/app.rs, src/ui.rs | tests/adb_cli.rs, tests/device.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-connection / Device disconnect handling / Return to picker after disconnect | src/adb.rs, src/device.rs, src/app.rs, src/ui.rs | tests/adb_cli.rs, tests/device.rs, tests/flows.rs, tests/ui.rs | Yes |
| app-management / App inventory with type labels / Inventory shows both app types | src/apps.rs, src/app.rs, src/ui.rs | tests/apps.rs, tests/flows.rs, tests/ui.rs | Yes |
| app-management / App inventory with type labels / Debloated app is restorable | src/apps.rs, src/app.rs, src/ui.rs | tests/apps.rs, tests/flows.rs, tests/ui.rs | Yes |
| app-management / App inventory with type labels / Inventory query fails | src/apps.rs, src/app.rs, src/ui.rs | tests/apps.rs, tests/flows.rs, tests/ui.rs | Yes |
| app-management / Search and filter apps / Substring filter | src/apps.rs, src/app.rs, src/ui.rs | tests/apps.rs, tests/flows.rs, tests/ui.rs | Yes |
| app-management / Search and filter apps / Type filter with search | src/apps.rs, src/app.rs, src/ui.rs | tests/apps.rs, tests/flows.rs, tests/ui.rs | Yes |
| app-management / Search and filter apps / No matches | src/apps.rs, src/app.rs, src/ui.rs | tests/apps.rs, tests/flows.rs, tests/ui.rs | Yes |
| app-management / Uninstall user app with confirmation / Confirmed user app uninstall | src/apps.rs, src/app.rs, src/ui.rs | tests/apps.rs, tests/flows.rs, tests/ui.rs | Yes |
| app-management / Uninstall user app with confirmation / Cancelled uninstall | src/apps.rs, src/app.rs, src/ui.rs | tests/apps.rs, tests/flows.rs, tests/ui.rs | Yes |
| app-management / Uninstall user app with confirmation / Uninstall fails | src/apps.rs, src/app.rs, src/ui.rs | tests/apps.rs, tests/flows.rs, tests/ui.rs | Yes |
| app-management / Uninstall user app with confirmation / System app has no standard uninstall | src/apps.rs, src/app.rs, src/ui.rs | tests/apps.rs, tests/flows.rs, tests/ui.rs | Yes |
| app-management / Reversible system app debloat / Confirmed debloat | src/apps.rs, src/app.rs, src/ui.rs | tests/apps.rs, tests/flows.rs, tests/ui.rs | Yes |
| app-management / Reversible system app debloat / Cancelled debloat | src/apps.rs, src/app.rs, src/ui.rs | tests/apps.rs, tests/flows.rs, tests/ui.rs | Yes |
| app-management / Reversible system app debloat / Debloat fails | src/apps.rs, src/app.rs, src/ui.rs | tests/apps.rs, tests/flows.rs, tests/ui.rs | Yes |
| app-management / Restore debloated app / Confirmed restore | src/apps.rs, src/app.rs, src/ui.rs | tests/apps.rs, tests/flows.rs, tests/ui.rs | Yes |
| app-management / Restore debloated app / Restore fails | src/apps.rs, src/app.rs, src/ui.rs | tests/apps.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Storage and memory overview / Overview displays device values | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Storage and memory overview / Refresh updates values | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Storage and memory overview / Value unavailable | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Trim app caches / Confirmed cache trim | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Trim app caches / Cancelled cache trim | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Trim app caches / Cache trim fails | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Stop background apps / Confirmed stop background apps | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Stop background apps / Cancelled stop background apps | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Animation scale tweaks / Current animation values shown | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Animation scale tweaks / Change animation scale | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Animation scale tweaks / Animation setting unreadable | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Stay-awake-while-charging toggle / Enable stay awake | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Stay-awake-while-charging toggle / Disable stay awake | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Don't-keep-activities toggle / Enable don't keep activities | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Don't-keep-activities toggle / Disable don't keep activities | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Reset tweaks to defaults / Successful reset | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Reset tweaks to defaults / Partial reset failure | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| device-optimization / Reset tweaks to defaults / Cancelled reset | src/optimize.rs, src/app.rs, src/ui.rs | tests/optimize.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / Xiaomi ROM detection and labeling / MIUI device is detected | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / Xiaomi ROM detection and labeling / HyperOS takes precedence over MIUI properties | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / Xiaomi ROM detection and labeling / Non-Xiaomi device | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / Xiaomi ROM detection and labeling / Detection query fails | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / MIUI panel availability and HyperOS gating / MIUI device opens the panel | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / MIUI panel availability and HyperOS gating / HyperOS panel is read-only | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / MIUI panel availability and HyperOS gating / Non-Xiaomi device main view | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / MIUI Optimization current state / Read enabled or disabled | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / MIUI Optimization current state / Unexpected or missing value | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / MIUI Optimization confirmation and write / Confirmed disable | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / MIUI Optimization confirmation and write / Confirmed enable | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / MIUI Optimization confirmation and write / Cancelled toggle | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / MIUI Optimization failure handling and no reboot / Write rejected for permissions | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / MIUI Optimization failure handling and no reboot / No automatic reboot | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / Curated MIUI preset allowlist / Categories are shown on MIUI | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / Curated MIUI preset allowlist / Core packages are excluded | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / Preset preview states / Preview shows installed, restorable, and absent packages | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / Preset preview states / Nothing to debloat | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / Preset confirmation and sequential debloat / Confirmed category apply | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / Preset confirmation and sequential debloat / Cancelled category apply | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / Preset confirmation and sequential debloat / Failure of one package does not stop the rest | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / Preset result reporting and refresh / Successful packages become restorable | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| miui-tools / Preset result reporting and refresh / Failed package remains active | src/miui.rs, src/app.rs, src/ui.rs | tests/miui.rs, tests/flows.rs, tests/ui.rs | Yes |
| tui-experience / Startup at device picker / App start | src/app.rs, src/ui.rs, src/main.rs | tests/flows.rs, tests/ui.rs, src/main.rs tests | Yes |
| tui-experience / Startup at device picker / No selection yet | src/app.rs, src/ui.rs, src/main.rs | tests/flows.rs, tests/ui.rs, src/main.rs tests | Yes |
| tui-experience / Screen navigation and key hints / Open a section from the main view | src/app.rs, src/ui.rs, src/main.rs | tests/flows.rs, tests/ui.rs, src/main.rs tests | Yes |
| tui-experience / Screen navigation and key hints / Back keeps selection | src/app.rs, src/ui.rs, src/main.rs | tests/flows.rs, tests/ui.rs, src/main.rs tests | Yes |
| tui-experience / Screen navigation and key hints / Quit from a normal screen | src/app.rs, src/ui.rs, src/main.rs | tests/flows.rs, tests/ui.rs, src/main.rs tests | Yes |
| tui-experience / Confirmation before device mutation / Confirm a mutating action | src/app.rs, src/ui.rs, src/main.rs | tests/flows.rs, tests/ui.rs, src/main.rs tests | Yes |
| tui-experience / Confirmation before device mutation / Cancel a mutating action | src/app.rs, src/ui.rs, src/main.rs | tests/flows.rs, tests/ui.rs, src/main.rs tests | Yes |
| tui-experience / Confirmation before device mutation / Irreversible action warning | src/app.rs, src/ui.rs, src/main.rs | tests/flows.rs, tests/ui.rs, src/main.rs tests | Yes |
| tui-experience / One action at a time with progress / Second action blocked while busy | src/app.rs, src/ui.rs, src/main.rs | tests/flows.rs, tests/ui.rs, src/main.rs tests | Yes |
| tui-experience / One action at a time with progress / Progress ends | src/app.rs, src/ui.rs, src/main.rs | tests/flows.rs, tests/ui.rs, src/main.rs tests | Yes |
| tui-experience / Result and error reporting / Command failure shown | src/app.rs, src/ui.rs, src/main.rs | tests/flows.rs, tests/ui.rs, src/main.rs tests | Yes |
| tui-experience / Result and error reporting / Unparseable device output | src/app.rs, src/ui.rs, src/main.rs | tests/flows.rs, tests/ui.rs, src/main.rs tests | Yes |
| tui-experience / Resize and small terminal handling / Terminal resized larger | src/app.rs, src/ui.rs, src/main.rs | tests/flows.rs, tests/ui.rs, src/main.rs tests | Yes |
| tui-experience / Resize and small terminal handling / Terminal too small | src/app.rs, src/ui.rs, src/main.rs | tests/flows.rs, tests/ui.rs, src/main.rs tests | Yes |
| tui-experience / Quit during running action / Quit pressed during action | src/app.rs, src/ui.rs, src/main.rs | tests/flows.rs, tests/ui.rs, src/main.rs tests | Yes |

## Accepted Risks

None.
