# Review

**Verdict:** PASS
**Tier:** M
**Approval:** not required (S, M)
**Rounds:** 1
**Independent:** yes
**Reviewed:** Baseline `f176618` -> current working tree (uncommitted). Reviewed `src/theme.rs`, `src/lib.rs`, `src/app.rs`, `src/ui.rs`, `src/main.rs`, `tests/ui.rs`, `tests/flows.rs`, `README.md`, `docs/screenshot.png`, and the change specs/design. Independent reviewer (correctness and spec compliance) checked the full implementation, then re-verified the MINOR fixes; a final re-check covered the MIUI preview clipping fix and its tests. Nothing reviewed was left out.

## Findings

| # | Severity | Location | Problem and failure scenario | Status | Resolution or evidence |
|---|---|---|---|---|---|
| 1 | MINOR | `src/ui.rs` (`render_too_small`) | Below 60x16 the screen rendered plain centered text with no cleared backdrop or bordered title/chrome while the visual-theme spec requires themed chrome. | fixed | `render_too_small` now clears and renders a bordered block titled `Terminal too small` with warning text, with a plain fallback below 4x3; test asserts `┌ Terminal too small`. |
| 2 | MINOR | `src/ui.rs` (`render_top_bar`) | Non-Xiaomi devices displayed a misleading `Non-Xiaomi unknown · unknown` ROM badge. | fixed | Top bar only appends ROM info when `rom.is_xiaomi()`; non-Xiaomi test asserts no `MIUI`, `Non-Xiaomi`, or `unknown · unknown` text. |
| 3 | MINOR | `src/ui.rs` (`render_miui_body`) | Unavailable MIUI Optimization text used normal-value styling instead of an unavailable/error marker. | fixed | Unavailable values get a `! ` marker and `theme.error` when unselected; test checks red foreground after moving selection off the row. |
| 4 | MINOR | `src/ui.rs` (`HELP_SECTIONS`) | Help described History as "newest entry first" while it renders oldest-first and opens at the newest entry at the bottom. | fixed | Help now says `open session History at newest entry`, matching behavior and README. |
| 5 | MINOR | `src/ui.rs` (`render_apps_body`, `render_miui_body`, `render_picker_body`) | Long wrapped panel errors could consume the whole panel inner height at 60x16 so the selected list row was clipped while still active. | fixed | Header/error/notice/guidance blocks are budgeted with `clamp_lines` while reserving a selected row; test `ui_long_panel_error_keeps_selected_row_visible_at_60x16` asserts error/retry text plus selected row visibility. |
| 6 | MINOR | `tests/ui.rs`, `src/theme.rs` | Test-coverage gaps: loading states for Apps/Optimize/MIUI, panel titles, History opening at newest, Help PageUp/Enter/q, footer overflow at height >= 20, empty-picker inline refresh hint, theme distinctness, and stale test names. | fixed | Added/strengthened the listed assertions and renamed stale tests; `ui_loading_states_show_spinner_in_apps_optimize_and_miui`, `ui_help_overlay_scrolls_safety_and_gates_input`, `ui_history_accumulates_persists_and_clamps_scrolling`, `ui_renders_picker_devices_guidance_empty_and_error`, and `ui_tabs_preserve_state_and_preview_closes_on_tab_switch` cover them. |
| 7 | MINOR | `src/ui.rs` (`render_miui_preview_body`) | Found on re-check: MIUI preview still let a long refresh error consume the panel and clip the selected preview row at 60x16. | fixed | Notice/error lines are clamped while reserving the apply line and a selected row; test `ui_long_preview_error_keeps_selected_row_visible_at_60x16`, plus History `Enter` close and `q` quit assertions. Re-verified by the independent reviewer. |

## Pre-existing Issues

| Severity | Location | Problem and failure scenario |
|---|---|---|
| MINOR | `src/main.rs` (startup ADB missing) | When ADB is unavailable at startup, the real path prints plain `adb_missing_text` to stderr before entering the alternate screen instead of using the themed bordered renderer (`render_adb_missing`, currently exercised by a test). Pre-dates this change; out of scope for `improve-tui-ux`. |

## Spec Coverage

| Requirement / Scenario | Code | Test | Met |
|---|---|---|---|
| app-shell / Top bar context and serial visibility / Top bar shows device context | `src/ui.rs` `render_top_bar` | `ui_renders_shell_tabs_top_bar_and_rom_detection` | Yes |
| app-shell / Top bar context and serial visibility / Serial remains visible at minimum width | `src/ui.rs` `render_top_bar` | `ui_top_bar_keeps_serial_visible_and_focus_border_uses_theme` | Yes |
| app-shell / Top bar context and serial visibility / Non-Xiaomi context | `src/ui.rs` `render_top_bar` | `ui_renders_shell_tabs_top_bar_and_rom_detection` | Yes |
| app-shell / Device-aware tab navigation / Selecting a device opens the shell | `src/app.rs` `select_device`, `src/ui.rs` shell | `ui_renders_shell_tabs_top_bar_and_rom_detection`, `flows_picker_selection_states_pinning_and_failed_query` | Yes |
| app-shell / Device-aware tab navigation / Cycling tabs forward and backward | `src/app.rs` tab handling | `ui_tabs_preserve_state_and_preview_closes_on_tab_switch` | Yes |
| app-shell / Device-aware tab navigation / MIUI preview closes on tab switch | `src/app.rs` tab handling | `ui_tabs_preserve_state_and_preview_closes_on_tab_switch` | Yes |
| app-shell / Device-aware tab navigation / Non-Xiaomi tab bar | `src/app.rs` `available_tabs`, `src/ui.rs` tab bar | `ui_renders_shell_tabs_top_bar_and_rom_detection`, `flows_non_xiaomi_has_no_miui_entry_and_screen_is_unreachable` | Yes |
| app-shell / Device-aware tab navigation / Per-tab state is preserved | `src/app.rs` per-tab state | `ui_tabs_preserve_state_and_preview_closes_on_tab_switch` | Yes |
| app-shell / Bordered content panels and selection / Tab content renders in a titled panel | `src/ui.rs` `render_panel` | `ui_tabs_preserve_state_and_preview_closes_on_tab_switch` | Yes |
| app-shell / Bordered content panels and selection / Selected row is marked | `src/ui.rs` panel bodies | `ui_renders_picker_devices_guidance_empty_and_error`, `ui_optimize_selection_scrolls_into_view_at_60x16_with_status_banner` | Yes |
| app-shell / Bordered content panels and selection / Selection stays visible at 60x16 | `src/ui.rs` `visible_window` and panel bodies | `ui_optimize_selection_scrolls_into_view_at_60x16_with_status_banner`, `ui_long_panel_error_keeps_selected_row_visible_at_60x16`, `ui_long_preview_error_keeps_selected_row_visible_at_60x16` | Yes |
| app-shell / Structured empty, loading, and error states / Loading state before data | `src/ui.rs` panel bodies | `ui_picker_shows_loading_state_while_initial_query_runs`, `ui_loading_states_show_spinner_in_apps_optimize_and_miui` | Yes |
| app-shell / Structured empty, loading, and error states / Empty versus no matches | `src/ui.rs` picker/Apps bodies | `ui_renders_picker_devices_guidance_empty_and_error`, `ui_renders_apps_filter_editing_empty_and_no_matches` | Yes |
| app-shell / Structured empty, loading, and error states / Error with retry hint | `src/ui.rs` panel bodies | `ui_renders_apps_error_instead_of_empty_inventory`, `ui_renders_optimize_refresh_error`, `ui_renders_miui_panel_states_and_hyperos_read_only`, `ui_renders_picker_devices_guidance_empty_and_error` | Yes |
| app-shell / Structured footer / Footer regions are present | `src/ui.rs` `footer_content` | `ui_renders_picker_devices_guidance_empty_and_error`, `ui_busy_indicator_banners_and_progress` | Yes |
| app-shell / Structured footer / Long status points to history | `src/ui.rs` footer | `ui_long_miui_failure_status_is_readable_in_history_at_60x16` | Yes |
| app-shell / Structured footer / Footer does not hide selection | `src/ui.rs` `shell_layout`, footer | `ui_optimize_selection_scrolls_into_view_at_60x16_with_status_banner`, `ui_busy_progress_wraps_and_shows_current_package_at_60_cols` | Yes |
| app-shell / Device picker panel / Picker lists devices with badges | `src/ui.rs` `render_picker_body` | `ui_renders_picker_devices_guidance_empty_and_error` | Yes |
| app-shell / Device picker panel / Picker guidance callout | `src/ui.rs` `render_picker_body` | `ui_renders_picker_devices_guidance_empty_and_error` | Yes |
| app-shell / Device picker panel / Picker empty state | `src/ui.rs` `render_picker_body` | `ui_renders_picker_devices_guidance_empty_and_error`, `flows_picker_empty_devices_text` | Yes |
| app-shell / Shell layout at minimum size / Minimum size shell remains usable | `src/ui.rs` `shell_layout` and panel bodies | `ui_optimize_selection_scrolls_into_view_at_60x16_with_status_banner`, `ui_long_panel_error_keeps_selected_row_visible_at_60x16`, `ui_busy_progress_wraps_and_shows_current_package_at_60_cols` | Yes |
| app-shell / Shell layout at minimum size / Resize back restores context | `src/main.rs` resize handling, `src/app.rs` `set_viewport` | `ui_terminal_too_small_recovers_after_resize` | Yes |
| visual-theme / Semantic ANSI/256 palette / Selection and titles use theme roles | `src/theme.rs`, `src/ui.rs` | `src/theme.rs` theme tests, `ui_renders_picker_devices_guidance_empty_and_error` | Yes |
| visual-theme / Semantic ANSI/256 palette / No truecolor requirement | `src/theme.rs` | `src/theme.rs` no-RGB unit test | Yes |
| visual-theme / Focus and selection cues beyond color / Selected row has marker and emphasis | `src/ui.rs` panel bodies | `ui_renders_picker_devices_guidance_empty_and_error` | Yes |
| visual-theme / Focus and selection cues beyond color / Active tab is marked | `src/ui.rs` tab bar | `ui_renders_shell_tabs_top_bar_and_rom_detection` | Yes |
| visual-theme / Focus and selection cues beyond color / Focused dialog button is visible | `src/ui.rs` confirmation dialog | `ui_confirmation_dialogs_show_action_serial_target_consequence_and_buttons`, `ui_preset_apply_dialog_lists_packages_and_cancel_is_default` | Yes |
| visual-theme / Semantic badges and markers / Status kind badges | `src/ui.rs` footer, overlays | `ui_renders_picker_devices_guidance_empty_and_error`, `ui_history_accumulates_persists_and_clamps_scrolling` | Yes |
| visual-theme / Semantic badges and markers / App kind and preview state badges | `src/ui.rs` `app_kind_style`, `preview_state_style` | `ui_app_kind_and_preview_state_styles_use_semantic_badges` | Yes |
| visual-theme / Semantic badges and markers / Unavailable values are marked | `src/ui.rs` Optimize/MIUI bodies | `ui_renders_optimize_stats_tweaks_and_unavailable_errors`, `ui_renders_miui_panel_states_and_hyperos_read_only` | Yes |
| visual-theme / Styled modal dialogs and overlays / Confirmation dialog overlay styling | `src/ui.rs` `render_confirm` | `ui_confirmation_dialogs_show_action_serial_target_consequence_and_buttons` | Yes |
| visual-theme / Styled modal dialogs and overlays / Help and History overlays | `src/ui.rs` `render_help`, `render_history` | `ui_help_overlay_scrolls_safety_and_gates_input`, `ui_history_accumulates_persists_and_clamps_scrolling` | Yes |
| visual-theme / Readability without color / Irreversible warning is textual | `src/ui.rs` `render_confirm` | `ui_confirm_dialog_at_60x16_shows_uninstall_warning_and_consequence` | Yes |
| visual-theme / Readability without color / Error remains legible in monochrome | `src/ui.rs` error markers | `ui_renders_apps_error_instead_of_empty_inventory`, `ui_renders_miui_panel_states_and_hyperos_read_only` | Yes |
| guidance-feedback / Help overlay / Open and close help | `src/app.rs` Help state, `src/ui.rs` `render_help` | `ui_help_overlay_scrolls_safety_and_gates_input` | Yes |
| guidance-feedback / Help overlay / Help scrolls at minimum size | `src/app.rs` Help scroll, `src/ui.rs` `render_help` | `ui_help_overlay_scrolls_safety_and_gates_input` | Yes |
| guidance-feedback / Help overlay / Help does not break text input or safety modals | `src/app.rs` Help gating | `ui_help_overlay_scrolls_safety_and_gates_input`, `ui_history_key_is_gated_by_search_and_confirm` | Yes |
| guidance-feedback / Persistent session status history / History accumulates results | `src/app.rs` `set_status` | `ui_history_accumulates_persists_and_clamps_scrolling` | Yes |
| guidance-feedback / Persistent session status history / Long results are fully readable | `src/ui.rs` `render_history` | `ui_long_miui_failure_status_is_readable_in_history_at_60x16`, `ui_optional_preset_result_summary_is_fully_readable_at_60x16`, `ui_reset_partial_failure_details_are_readable_at_60x16` | Yes |
| guidance-feedback / Persistent session status history / History survives navigation and clears per session | `src/app.rs` history state | `ui_history_accumulates_persists_and_clamps_scrolling` | Yes |
| guidance-feedback / Persistent session status history / History key is gated | `src/app.rs` History gating | `ui_history_key_is_gated_by_search_and_confirm` | Yes |
| guidance-feedback / Animated busy spinner / Running action shows spinner and target | `src/app.rs` busy state, `src/ui.rs` footer | `ui_busy_indicator_banners_and_progress`, `ui_spinner_advances_while_busy_and_clears_after_completion` | Yes |
| guidance-feedback / Animated busy spinner / Spinner advances and clears | `src/app.rs` spinner tick, `src/ui.rs` footer | `ui_spinner_advances_while_busy_and_clears_after_completion` | Yes |
| guidance-feedback / Preset apply progress bar / Progress updates per package | `src/app.rs` `PresetProgress`, `src/ui.rs` footer | `ui_preset_progress_updates_per_package_and_clears_with_history_result`, `ui_busy_progress_wraps_and_shows_current_package_at_60_cols` | Yes |
| guidance-feedback / Preset apply progress bar / Progress clears and results remain | `src/app.rs` progress lifecycle, `src/ui.rs` footer | `ui_preset_progress_updates_per_package_and_clears_with_history_result` | Yes |
| tui-experience / Tabbed shell navigation and key hints / Selecting a device opens the shell | `src/app.rs` `select_device`, `src/ui.rs` shell | `ui_renders_shell_tabs_top_bar_and_rom_detection`, `flows_picker_selection_states_pinning_and_failed_query` | Yes |
| tui-experience / Tabbed shell navigation and key hints / Cycling tabs | `src/app.rs` Tab/BackTab | `ui_tabs_preserve_state_and_preview_closes_on_tab_switch` | Yes |
| tui-experience / Tabbed shell navigation and key hints / Back keeps selection | `src/app.rs` overlay/dialog cancel | `ui_tabs_preserve_state_and_preview_closes_on_tab_switch`, `ui_help_overlay_scrolls_safety_and_gates_input` | Yes |
| tui-experience / Tabbed shell navigation and key hints / Quit from a normal screen | `src/app.rs` quit handling | `flows_busy_blocks_second_actions_and_quit_until_action_finishes`, `ui_history_accumulates_persists_and_clamps_scrolling` | Yes |
| tui-experience / One action at a time with progress / Second action blocked while busy | `src/app.rs` busy gating | `flows_busy_blocks_second_actions_and_quit_until_action_finishes` | Yes |
| tui-experience / One action at a time with progress / Preset progress bar | `src/app.rs` `PresetProgress`, `src/ui.rs` footer | `ui_preset_progress_updates_per_package_and_clears_with_history_result`, `ui_busy_progress_wraps_and_shows_current_package_at_60_cols` | Yes |
| tui-experience / One action at a time with progress / Progress ends | `src/app.rs` busy lifecycle | `ui_preset_progress_updates_per_package_and_clears_with_history_result`, `ui_spinner_advances_while_busy_and_clears_after_completion` | Yes |
| tui-experience / Result and error reporting / Command failure shown | `src/app.rs` status history, `src/ui.rs` footer | `flows_apps_inventory_filters_search_refresh_failure_and_empty_state`, `ui_renders_apps_error_instead_of_empty_inventory` | Yes |
| tui-experience / Result and error reporting / Unparseable device output | `src/app.rs` error handling | `flows_miui_detection_failure_shows_unavailable_and_keeps_session_usable` | Yes |
| tui-experience / Result and error reporting / Full detail available in History | `src/app.rs` history, `src/ui.rs` `render_history` | `ui_long_miui_failure_status_is_readable_in_history_at_60x16`, `ui_optional_preset_result_summary_is_fully_readable_at_60x16` | Yes |
| miui-tools / MIUI tab availability and HyperOS gating / MIUI device opens the panel | `src/app.rs` MIUI tab, `src/ui.rs` `render_miui_body` | `ui_renders_miui_panel_states_and_hyperos_read_only`, `flows_miui_detection_panel_reads_optimization_and_preview_states` | Yes |
| miui-tools / MIUI tab availability and HyperOS gating / HyperOS panel is read-only | `src/app.rs` read-only gating, `src/ui.rs` `render_miui_body` | `ui_renders_miui_panel_states_and_hyperos_read_only`, `flows_hyperos_panel_is_read_only_and_all_miui_actions_are_disabled` | Yes |
| miui-tools / MIUI tab availability and HyperOS gating / Non-Xiaomi tab bar | `src/app.rs` `available_tabs` | `ui_renders_shell_tabs_top_bar_and_rom_detection`, `flows_non_xiaomi_has_no_miui_entry_and_screen_is_unreachable` | Yes |
