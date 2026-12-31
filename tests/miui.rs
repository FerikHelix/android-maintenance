mod support;

use std::collections::BTreeSet;
use std::time::Duration;

use android_maintenance::adb::{AdbError, CommandOutput};
use android_maintenance::apps::AppInventory;
use android_maintenance::miui::{
    OptimizationChange, OptimizationValue, PresetApplyReport, PresetCategory, PresetOutcome,
    PresetProgress, PreviewState, RomInfo, RomKind, apply_preset, categories, category_labels,
    change_optimization, entries, getprop_argv, labels, optimization_read_argv,
    optimization_write_argv, parse_getprop, parse_optimization_value, parse_rom_info,
    preview_category, previews, read_optimization, read_rom_info,
};
use android_maintenance::optimize::Metric;
use support::FakeAdb;

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn inventory(active: &[&str], restorable: &[&str]) -> AppInventory {
    AppInventory {
        user_apps: Vec::new(),
        system_apps: strings(active),
        restorable: strings(restorable),
    }
}

fn assert_no_reboot(calls: &[Vec<String>]) {
    for call in calls {
        for arg in call {
            assert!(
                !arg.to_ascii_lowercase().contains("reboot"),
                "unexpected reboot argument in {call:?}"
            );
        }
    }
}

const GETPROP_MIUI: &str = "\
[ro.miui.ui.version.name]: [V14.0.4.0.TFFMIXM]
[ro.miui.ui.version.code]: [14]
[ro.miui.build.region]: [Global]
[ro.build.version.sdk]: [33]
";

const GETPROP_HYPEROS: &str = "\
[ro.mi.os.version.name]: [OS1.0.5.0.UMGMIXM]
[ro.mi.os.version.code]: [816]
[ro.miui.region]: [EEA]
";

#[test]
fn miui_parse_getprop_reads_bracketed_properties() {
    let props = parse_getprop(
        "noise line\n\n[ro.miui.ui.version.name]: [V14.0.4.0]\n[empty.key]: []\n[ro.miui.region]: [ID]\n",
    );
    assert_eq!(props.get("ro.miui.ui.version.name").unwrap(), "V14.0.4.0");
    assert_eq!(props.get("empty.key").unwrap(), "");
    assert_eq!(props.get("ro.miui.region").unwrap(), "ID");
    assert!(!props.contains_key("noise line"));
}

#[test]
fn miui_parse_rom_info_classifies_miui_hyperos_both_and_neither() {
    let miui = parse_rom_info(GETPROP_MIUI);
    assert_eq!(
        miui,
        RomInfo {
            kind: RomKind::Miui,
            version: "V14.0.4.0.TFFMIXM".to_string(),
            region: "Global".to_string(),
        }
    );
    assert_eq!(miui.label(), "MIUI");
    assert_eq!(miui.kind.label(), "MIUI");
    assert!(miui.actions_enabled());
    assert!(miui.is_xiaomi());

    let hyperos = parse_rom_info(GETPROP_HYPEROS);
    assert_eq!(
        hyperos,
        RomInfo {
            kind: RomKind::HyperOs,
            version: "OS1.0.5.0.UMGMIXM".to_string(),
            region: "EEA".to_string(),
        }
    );
    assert_eq!(hyperos.label(), "HyperOS");
    assert_eq!(hyperos.kind.label(), "HyperOS");
    assert!(!hyperos.actions_enabled());
    assert!(hyperos.is_xiaomi());

    let both = parse_rom_info(
        "[ro.miui.ui.version.name]: [V14.0.4.0]\n[ro.mi.os.version.name]: [OS1.0.5.0]\n[ro.miui.region]: [Global]\n",
    );
    assert_eq!(both.kind, RomKind::HyperOs);
    assert_eq!(both.version, "OS1.0.5.0");
    assert_eq!(both.label(), "HyperOS");
    assert!(!both.actions_enabled());

    let neither = parse_rom_info("[ro.build.version.sdk]: [33]\n[ro.product.model]: [Pixel]\n");
    assert_eq!(
        neither,
        RomInfo {
            kind: RomKind::NonXiaomi,
            version: "unknown".to_string(),
            region: "unknown".to_string(),
        }
    );
    assert_eq!(neither.label(), "Non-Xiaomi");
    assert!(!neither.actions_enabled());
    assert!(!neither.is_xiaomi());
}

#[test]
fn miui_parse_rom_info_region_and_version_fallbacks() {
    let no_region = parse_rom_info("[ro.miui.ui.version.name]: [V12.5]\n");
    assert_eq!(no_region.kind, RomKind::Miui);
    assert_eq!(no_region.version, "V12.5");
    assert_eq!(no_region.region, "unknown");

    let miui_code = parse_rom_info(
        "[ro.miui.ui.version.name]: []\n[ro.miui.ui.version.code]: [13]\n[ro.miui.region]: [CN]\n",
    );
    assert_eq!(miui_code.kind, RomKind::Miui);
    assert_eq!(miui_code.version, "13");
    assert_eq!(miui_code.region, "CN");

    let hyperos_code = parse_rom_info(
        "[ro.mi.os.version.name]: []\n[ro.mi.os.version.code]: [816]\n[ro.miui.ui.version.name]: [V14]\n",
    );
    assert_eq!(hyperos_code.kind, RomKind::HyperOs);
    assert_eq!(hyperos_code.version, "816");

    let hyperos_only_code = parse_rom_info("[ro.mi.os.version.code]: [816]\n");
    assert_eq!(hyperos_only_code.kind, RomKind::HyperOs);
    assert_eq!(hyperos_only_code.version, "816");

    let region_precedence = parse_rom_info(
        "[ro.miui.ui.version.name]: [V14]\n[ro.miui.build.region]: []\n[ro.miui.region]: []\n[ro.vendor.miui.region]: [RU]\n",
    );
    assert_eq!(region_precedence.region, "RU");

    let region_first = parse_rom_info(
        "[ro.miui.ui.version.name]: [V14]\n[ro.miui.build.region]: [GL]\n[ro.miui.region]: [CN]\n[ro.vendor.miui.region]: [RU]\n",
    );
    assert_eq!(region_first.region, "GL");
}

#[test]
fn miui_read_rom_info_pins_serial_and_surfaces_errors() {
    assert_eq!(
        getprop_argv("SER-9"),
        argv(&["-s", "SER-9", "shell", "getprop"])
    );

    let fake = FakeAdb::with_responses([Ok(CommandOutput::success(GETPROP_MIUI))]);
    let info = read_rom_info(&fake, "SER-9").unwrap();
    assert_eq!(info.kind, RomKind::Miui);
    assert_eq!(info.version, "V14.0.4.0.TFFMIXM");
    assert_eq!(info.region, "Global");
    let calls = fake.recorded_calls();
    assert_eq!(calls, vec![argv(&["-s", "SER-9", "shell", "getprop"])]);
    assert_no_reboot(&calls);

    let failing = FakeAdb::with_responses([Ok(CommandOutput::failure(
        1,
        "getprop: permission denied\n",
    ))]);
    match read_rom_info(&failing, "SER-A").unwrap_err() {
        AdbError::CommandFailed {
            command,
            exit,
            stderr,
        } => {
            assert_eq!(command, "-s SER-A shell getprop");
            assert_eq!(exit, 1);
            assert!(stderr.contains("permission denied"));
        }
        other => panic!("expected CommandFailed, got {other:?}"),
    }
    assert_eq!(failing.recorded_calls().len(), 1);

    let disconnect = FakeAdb::with_responses([Ok(CommandOutput::failure(
        1,
        "adb: error: device 'SER-D' not found\n",
    ))]);
    assert_eq!(
        read_rom_info(&disconnect, "SER-D").unwrap_err(),
        AdbError::Disconnected {
            serial: "SER-D".to_string()
        }
    );

    let timeout = AdbError::Timeout {
        command: "-s SER-T shell getprop".to_string(),
        timeout: Duration::from_secs(5),
    };
    let timed_out = FakeAdb::with_responses([Err(timeout.clone())]);
    assert_eq!(read_rom_info(&timed_out, "SER-T").unwrap_err(), timeout);

    let missing = AdbError::AdbMissing("adb not found".to_string());
    let no_adb = FakeAdb::with_responses([Err(missing.clone())]);
    assert_eq!(read_rom_info(&no_adb, "SER-M").unwrap_err(), missing);
}

#[test]
fn miui_optimization_argv_and_value_parsing() {
    assert_eq!(
        optimization_read_argv("DEV-1"),
        argv(&[
            "-s",
            "DEV-1",
            "shell",
            "settings",
            "get",
            "secure",
            "miui_optimization"
        ])
    );
    assert_eq!(
        optimization_write_argv("DEV-1", OptimizationValue::Disabled),
        argv(&[
            "-s",
            "DEV-1",
            "shell",
            "settings",
            "put",
            "secure",
            "miui_optimization",
            "0"
        ])
    );
    assert_eq!(
        optimization_write_argv("DEV-1", OptimizationValue::Enabled),
        argv(&[
            "-s",
            "DEV-1",
            "shell",
            "settings",
            "put",
            "secure",
            "miui_optimization",
            "1"
        ])
    );
    assert_eq!(OptimizationValue::Enabled.label(), "enabled");
    assert_eq!(OptimizationValue::Disabled.label(), "disabled");
    assert_eq!(OptimizationValue::Enabled.setting_value(), "1");
    assert_eq!(OptimizationValue::Disabled.setting_value(), "0");

    assert_eq!(
        parse_optimization_value("1\n").unwrap(),
        OptimizationValue::Enabled
    );
    assert_eq!(
        parse_optimization_value(" 0\r\n").unwrap(),
        OptimizationValue::Disabled
    );

    for invalid in ["", "\n", "null\n", "2\n", "true\n", "1\n0\n", "enabled\n"] {
        let err = parse_optimization_value(invalid).unwrap_err();
        assert!(!err.is_empty(), "expected error text for {invalid:?}");
        assert!(
            err.contains("MIUI Optimization"),
            "error {err:?} should mention MIUI Optimization"
        );
    }

    assert_no_reboot(&[optimization_read_argv("DEV-1")]);
    assert_no_reboot(&[optimization_write_argv(
        "DEV-1",
        OptimizationValue::Disabled,
    )]);
    assert_no_reboot(&[optimization_write_argv("DEV-1", OptimizationValue::Enabled)]);
}

#[test]
fn miui_read_optimization_parses_values_and_marks_unavailable() {
    let enabled_fake = FakeAdb::with_responses([Ok(CommandOutput::success("1\n"))]);
    assert_eq!(
        read_optimization(&enabled_fake, "DEV-1").unwrap(),
        Metric::Available(OptimizationValue::Enabled)
    );
    assert_eq!(
        enabled_fake.recorded_calls(),
        vec![argv(&[
            "-s",
            "DEV-1",
            "shell",
            "settings",
            "get",
            "secure",
            "miui_optimization"
        ])]
    );

    let disabled_fake = FakeAdb::with_responses([Ok(CommandOutput::success("0\r\n"))]);
    assert_eq!(
        read_optimization(&disabled_fake, "DEV-2").unwrap(),
        Metric::Available(OptimizationValue::Disabled)
    );
    assert_no_reboot(&disabled_fake.recorded_calls());

    for (response, expected_fragment) in [
        ("", "empty"),
        ("\n", "empty"),
        ("null\n", "null"),
        ("2\n", "2"),
        ("true\n", "true"),
    ] {
        let fake = FakeAdb::with_responses([Ok(CommandOutput::success(response))]);
        match read_optimization(&fake, "DEV-3").unwrap() {
            Metric::Unavailable(error) => {
                assert!(
                    error.contains(expected_fragment),
                    "error {error:?} should contain {expected_fragment:?}"
                );
            }
            other => panic!("expected Unavailable for {response:?}, got {other:?}"),
        }
        assert_eq!(fake.recorded_calls().len(), 1);
        assert_no_reboot(&fake.recorded_calls());
    }

    let failed_read =
        FakeAdb::with_responses([Ok(CommandOutput::failure(1, "settings: inaccessible\n"))]);
    match read_optimization(&failed_read, "DEV-4").unwrap() {
        Metric::Unavailable(error) => assert!(error.contains("settings: inaccessible")),
        other => panic!("expected Unavailable, got {other:?}"),
    }

    let timeout = AdbError::Timeout {
        command: "-s DEV-5 shell settings get secure miui_optimization".to_string(),
        timeout: Duration::from_secs(5),
    };
    let timed_out = FakeAdb::with_responses([Err(timeout.clone())]);
    assert_eq!(read_optimization(&timed_out, "DEV-5").unwrap_err(), timeout);

    let missing = AdbError::AdbMissing("adb missing".to_string());
    let no_adb = FakeAdb::with_responses([Err(missing.clone())]);
    assert_eq!(read_optimization(&no_adb, "DEV-6").unwrap_err(), missing);

    let disconnected =
        FakeAdb::with_responses([Ok(CommandOutput::failure(1, "error: device offline\n"))]);
    assert_eq!(
        read_optimization(&disconnected, "DEV-7").unwrap_err(),
        AdbError::Disconnected {
            serial: "DEV-7".to_string()
        }
    );
}

#[test]
fn miui_change_optimization_writes_then_rereads_on_success() {
    let disable = FakeAdb::with_responses([
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("0\n")),
    ]);
    let change = change_optimization(&disable, "SER-1", OptimizationValue::Disabled).unwrap();
    assert_eq!(
        change,
        OptimizationChange {
            requested: OptimizationValue::Disabled,
            write_error: None,
            state: Metric::Available(OptimizationValue::Disabled),
        }
    );
    assert!(change.write_succeeded());
    let calls = disable.recorded_calls();
    assert_eq!(
        calls,
        vec![
            argv(&[
                "-s",
                "SER-1",
                "shell",
                "settings",
                "put",
                "secure",
                "miui_optimization",
                "0"
            ]),
            argv(&[
                "-s",
                "SER-1",
                "shell",
                "settings",
                "get",
                "secure",
                "miui_optimization"
            ]),
        ]
    );
    assert_no_reboot(&calls);

    let enable = FakeAdb::with_responses([
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("1\n")),
    ]);
    let change = change_optimization(&enable, "SER-1", OptimizationValue::Enabled).unwrap();
    assert!(change.write_succeeded());
    assert_eq!(change.requested, OptimizationValue::Enabled);
    assert_eq!(change.state, Metric::Available(OptimizationValue::Enabled));
    let calls = enable.recorded_calls();
    assert_eq!(
        calls,
        vec![
            argv(&[
                "-s",
                "SER-1",
                "shell",
                "settings",
                "put",
                "secure",
                "miui_optimization",
                "1"
            ]),
            argv(&[
                "-s",
                "SER-1",
                "shell",
                "settings",
                "get",
                "secure",
                "miui_optimization"
            ]),
        ]
    );
    assert_no_reboot(&calls);
}

#[test]
fn miui_change_optimization_reports_permission_failure_and_re_reads() {
    let rejected = FakeAdb::with_responses([
        Ok(CommandOutput::failure(
            1,
            "java.lang.SecurityException: Permission denial: writing to settings requires:android.permission.WRITE_SECURE_SETTINGS\n",
        )),
        Ok(CommandOutput::success("1\n")),
    ]);
    let change = change_optimization(&rejected, "MIUI-1", OptimizationValue::Disabled).unwrap();
    let error = change.write_error.as_ref().expect("expected write failure");
    assert!(error.contains("SecurityException"));
    assert!(error.contains("Permission denial"));
    assert!(error.contains("USB debugging (Security settings)"));
    assert!(error.contains("Hint:"));
    assert!(!change.write_succeeded());
    assert_eq!(change.state, Metric::Available(OptimizationValue::Enabled));
    let calls = rejected.recorded_calls();
    assert_eq!(
        calls,
        vec![
            argv(&[
                "-s",
                "MIUI-1",
                "shell",
                "settings",
                "put",
                "secure",
                "miui_optimization",
                "0"
            ]),
            argv(&[
                "-s",
                "MIUI-1",
                "shell",
                "settings",
                "get",
                "secure",
                "miui_optimization"
            ]),
        ]
    );
    assert_no_reboot(&calls);

    for device_message in [
        "SecurityException: denied",
        "Permission denied",
        "access denial",
        "java.lang.Exception: boom",
        "Failure [WRITE_FAILED]",
        "Error: rejected",
    ] {
        let fake = FakeAdb::with_responses([
            Ok(CommandOutput {
                exit_code: 0,
                stdout: device_message.to_string(),
                stderr: String::new(),
            }),
            Ok(CommandOutput::success("1\n")),
        ]);
        let change = change_optimization(&fake, "MIUI-2", OptimizationValue::Enabled).unwrap();
        let error = change.write_error.expect("expected rejection");
        assert!(
            error.contains(device_message),
            "error {error:?} should contain {device_message:?}"
        );
        assert!(error.contains("USB debugging (Security settings)"));
        assert_eq!(change.state, Metric::Available(OptimizationValue::Enabled));
        let calls = fake.recorded_calls();
        assert_eq!(
            calls.len(),
            2,
            "expected write then re-read for {device_message:?}"
        );
        assert_eq!(
            calls[1],
            argv(&[
                "-s",
                "MIUI-2",
                "shell",
                "settings",
                "get",
                "secure",
                "miui_optimization"
            ])
        );
        assert_no_reboot(&calls);
    }

    let rejected_unreadable = FakeAdb::with_responses([
        Ok(CommandOutput::failure(1, "Permission denied\n")),
        Ok(CommandOutput::success("")),
    ]);
    let change =
        change_optimization(&rejected_unreadable, "MIUI-3", OptimizationValue::Disabled).unwrap();
    assert!(change.write_error.unwrap().contains("Permission denied"));
    match change.state {
        Metric::Unavailable(error) => assert!(!error.is_empty()),
        other => panic!("expected Unavailable re-read state, got {other:?}"),
    }
    assert_eq!(rejected_unreadable.recorded_calls().len(), 2);
    assert_no_reboot(&rejected_unreadable.recorded_calls());
}

#[test]
fn miui_change_optimization_write_timeout_records_hint_and_still_rereads() {
    let timeout = AdbError::Timeout {
        command: "-s MIUI-T shell settings put secure miui_optimization 0".to_string(),
        timeout: Duration::from_secs(30),
    };
    let fake = FakeAdb::with_responses([Err(timeout), Ok(CommandOutput::success("1\n"))]);
    let change = change_optimization(&fake, "MIUI-T", OptimizationValue::Disabled).unwrap();
    let error = change.write_error.expect("expected timeout write error");
    assert!(error.contains("timed out"));
    assert!(error.contains("USB debugging (Security settings)"));
    assert_eq!(change.state, Metric::Available(OptimizationValue::Enabled));
    let calls = fake.recorded_calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[1],
        argv(&[
            "-s",
            "MIUI-T",
            "shell",
            "settings",
            "get",
            "secure",
            "miui_optimization"
        ])
    );
    assert_no_reboot(&calls);

    let write_timeout = AdbError::Timeout {
        command: "settings put".to_string(),
        timeout: Duration::from_secs(30),
    };
    let read_timeout = AdbError::Timeout {
        command: "settings get".to_string(),
        timeout: Duration::from_secs(5),
    };
    let both_timeout = FakeAdb::with_responses([Err(write_timeout), Err(read_timeout)]);
    let change = change_optimization(&both_timeout, "MIUI-T2", OptimizationValue::Enabled).unwrap();
    assert!(
        change
            .write_error
            .unwrap()
            .contains("USB debugging (Security settings)")
    );
    match change.state {
        Metric::Unavailable(error) => assert!(error.contains("timed out")),
        other => panic!("expected unavailable re-read state, got {other:?}"),
    }
    assert_eq!(both_timeout.recorded_calls().len(), 2);
    assert_no_reboot(&both_timeout.recorded_calls());
}

#[test]
fn miui_change_optimization_propagates_hard_errors() {
    let write_disconnect = FakeAdb::with_responses([Ok(CommandOutput::failure(
        1,
        "adb: error: device 'SER-X' not found\n",
    ))]);
    assert_eq!(
        change_optimization(&write_disconnect, "SER-X", OptimizationValue::Disabled).unwrap_err(),
        AdbError::Disconnected {
            serial: "SER-X".to_string()
        }
    );
    assert_eq!(write_disconnect.recorded_calls().len(), 1);

    let write_missing = FakeAdb::with_responses([Err(AdbError::AdbMissing(
        "adb executable missing".to_string(),
    ))]);
    assert_eq!(
        change_optimization(&write_missing, "SER-Y", OptimizationValue::Enabled).unwrap_err(),
        AdbError::AdbMissing("adb executable missing".to_string())
    );
    assert_eq!(write_missing.recorded_calls().len(), 1);

    let reread_disconnect = FakeAdb::with_responses([
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::failure(1, "error: device offline\n")),
    ]);
    assert_eq!(
        change_optimization(&reread_disconnect, "SER-Z", OptimizationValue::Disabled).unwrap_err(),
        AdbError::Disconnected {
            serial: "SER-Z".to_string()
        }
    );
    let calls = reread_disconnect.recorded_calls();
    assert_eq!(calls.len(), 2);
    assert_no_reboot(&calls);
}

#[test]
fn miui_preset_table_matches_design_and_excludes_core_packages() {
    let expected_labels = ["Ads & telemetry", "GetApps & promos", "Optional stock apps"];
    assert_eq!(category_labels(), expected_labels);
    assert_eq!(categories().len(), 3);
    assert_eq!(categories()[0], PresetCategory::AdsTelemetry);
    assert_eq!(categories()[1], PresetCategory::GetAppsPromos);
    assert_eq!(categories()[2], PresetCategory::OptionalStockApps);

    let expected_packages: [&[&str]; 3] = [
        &[
            "com.miui.msa.global",
            "com.miui.analytics",
            "com.miui.systemAdSolution",
        ],
        &[
            "com.xiaomi.mipicks",
            "com.xiaomi.glgm",
            "com.miui.android.fashiongallery",
            "com.miui.hybrid",
            "com.miui.hybrid.accessory",
        ],
        &[
            "com.mi.globalbrowser",
            "com.miui.videoplayer",
            "com.miui.player",
            "com.miui.fm",
            "com.xiaomi.midrop",
            "com.xiaomi.scanner",
            "com.miui.notes",
            "com.miui.weather2",
        ],
    ];

    let mut seen_packages = BTreeSet::new();
    for (index, category) in categories().iter().enumerate() {
        let category = *category;
        assert_eq!(category.label(), expected_labels[index]);
        let expected = expected_packages[index];
        let actual: Vec<&str> = entries(category)
            .iter()
            .map(|entry| entry.package)
            .collect();
        assert_eq!(actual, expected);
        assert_eq!(entries(category), category.entries());
        let category_label_texts = labels(category);
        assert_eq!(category_label_texts.len(), category.entries().len());
        for (entry, label) in category.entries().iter().zip(category_label_texts) {
            assert_eq!(entry.label, label);
            assert!(!entry.label.trim().is_empty());
            assert!(!entry.package.trim().is_empty());
            assert_ne!(entry.package, "com.miui.securitycenter");
            assert_ne!(entry.package, "com.miui.home");
            assert!(!entry.package.starts_with("com.android."));
            assert!(
                seen_packages.insert(entry.package),
                "duplicate curated package {}",
                entry.package
            );
        }
    }
    assert_eq!(seen_packages.len(), 16);

    let with_cores = AppInventory {
        user_apps: vec!["com.android.vending".to_string()],
        system_apps: vec![
            "com.miui.securitycenter".to_string(),
            "com.miui.home".to_string(),
            "com.android.systemui".to_string(),
            "com.android.settings".to_string(),
            "com.miui.notes".to_string(),
        ],
        restorable: vec!["com.miui.home".to_string()],
    };
    let all_previews = previews(&with_cores);
    assert_eq!(all_previews.len(), 3);
    for preview in &all_previews {
        for row in &preview.rows {
            assert_ne!(row.package, "com.miui.securitycenter");
            assert_ne!(row.package, "com.miui.home");
            assert!(!row.package.starts_with("com.android."));
        }
    }
    let notes_preview = preview_category(PresetCategory::OptionalStockApps, &with_cores);
    let notes = notes_preview
        .rows
        .iter()
        .find(|row| row.package == "com.miui.notes")
        .unwrap();
    assert_eq!(notes.state, PreviewState::WillDebloat);
    assert_eq!(notes_preview.present_count(), 1);
    assert_eq!(notes_preview.to_debloat_count(), 1);
}

#[test]
fn miui_preset_preview_states_counts_and_apply_availability() {
    let mixed = inventory(&["com.xiaomi.mipicks"], &["com.xiaomi.glgm"]);
    let preview = preview_category(PresetCategory::GetAppsPromos, &mixed);
    assert_eq!(preview.category, PresetCategory::GetAppsPromos);
    assert_eq!(preview.rows.len(), 5);

    let state_of = |package: &str| {
        preview
            .rows
            .iter()
            .find(|row| row.package == package)
            .unwrap()
            .state
    };
    assert_eq!(state_of("com.xiaomi.mipicks"), PreviewState::WillDebloat);
    assert_eq!(state_of("com.xiaomi.glgm"), PreviewState::AlreadyDebloated);
    assert_eq!(
        state_of("com.miui.android.fashiongallery"),
        PreviewState::NotOnDevice
    );
    assert_eq!(state_of("com.miui.hybrid"), PreviewState::NotOnDevice);
    assert_eq!(
        state_of("com.miui.hybrid.accessory"),
        PreviewState::NotOnDevice
    );
    assert_eq!(PreviewState::WillDebloat.label(), "will debloat");
    assert_eq!(
        PreviewState::AlreadyDebloated.label(),
        "already debloated (skipped)"
    );
    assert_eq!(
        PreviewState::NotOnDevice.label(),
        "not on this device (skipped)"
    );
    assert!(PreviewState::WillDebloat.is_present());
    assert!(PreviewState::WillDebloat.will_debloat());
    assert!(PreviewState::AlreadyDebloated.is_present());
    assert!(!PreviewState::AlreadyDebloated.will_debloat());
    assert!(!PreviewState::NotOnDevice.is_present());
    assert!(!PreviewState::NotOnDevice.will_debloat());

    assert_eq!(preview.present_count(), 2);
    assert_eq!(preview.to_debloat_count(), 1);
    assert_eq!(preview.already_debloated_count(), 1);
    assert!(preview.apply_available());
    assert_eq!(preview.packages_to_debloat(), vec!["com.xiaomi.mipicks"]);

    let empty = AppInventory::default();
    let no_installed = preview_category(PresetCategory::OptionalStockApps, &empty);
    assert_eq!(no_installed.present_count(), 0);
    assert_eq!(no_installed.to_debloat_count(), 0);
    assert_eq!(no_installed.already_debloated_count(), 0);
    assert!(!no_installed.apply_available());
    assert!(no_installed.packages_to_debloat().is_empty());
    for row in &no_installed.rows {
        assert_eq!(row.state, PreviewState::NotOnDevice);
    }
    for preview in previews(&empty) {
        assert_eq!(preview.present_count(), 0);
        assert!(!preview.apply_available());
    }

    let already_done = preview_category(
        PresetCategory::AdsTelemetry,
        &inventory(&[], &["com.miui.analytics"]),
    );
    assert_eq!(already_done.present_count(), 1);
    assert_eq!(already_done.to_debloat_count(), 0);
    assert_eq!(already_done.already_debloated_count(), 1);
    assert!(!already_done.apply_available());

    let both = inventory(&["com.xiaomi.mipicks"], &["com.xiaomi.mipicks"]);
    let precedence = preview_category(PresetCategory::GetAppsPromos, &both);
    assert_eq!(
        precedence
            .rows
            .iter()
            .find(|row| row.package == "com.xiaomi.mipicks")
            .unwrap()
            .state,
        PreviewState::WillDebloat
    );

    let across = inventory(&["com.miui.msa.global"], &["com.miui.notes"]);
    let all = previews(&across);
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].category, PresetCategory::AdsTelemetry);
    assert_eq!(all[0].present_count(), 1);
    assert_eq!(all[0].to_debloat_count(), 1);
    assert_eq!(all[1].category, PresetCategory::GetAppsPromos);
    assert_eq!(all[1].present_count(), 0);
    assert_eq!(all[2].category, PresetCategory::OptionalStockApps);
    assert_eq!(all[2].present_count(), 1);
    assert_eq!(all[2].to_debloat_count(), 0);
}

#[test]
fn miui_apply_preset_runs_only_active_packages_with_progress_and_refresh() {
    let current = inventory(
        &["com.xiaomi.mipicks", "com.miui.hybrid"],
        &["com.xiaomi.glgm"],
    );
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success("Success\n")),
        Ok(CommandOutput::success("Success\n")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("package:com.miui.securitycenter\n")),
        Ok(CommandOutput::success(
            "package:com.miui.securitycenter\npackage:com.xiaomi.mipicks\npackage:com.xiaomi.glgm\npackage:com.miui.hybrid\n",
        )),
    ]);

    let mut progress = Vec::new();
    let report = apply_preset(
        &fake,
        "MIUI-7",
        10,
        PresetCategory::GetAppsPromos,
        &current,
        |event: &PresetProgress| progress.push(event.clone()),
    );

    assert_eq!(report.category, PresetCategory::GetAppsPromos);
    assert_eq!(report.refresh_error, None);
    assert_eq!(report.abort_error, None);
    assert_eq!(report.success_count(), 2);
    assert_eq!(report.failure_count(), 0);
    assert_eq!(report.results.len(), 5);
    assert_eq!(report.results[0].package, "com.xiaomi.mipicks");
    assert_eq!(report.results[0].label, "GetApps");
    assert_eq!(report.results[0].outcome, PresetOutcome::Success);
    assert_eq!(report.results[1].package, "com.xiaomi.glgm");
    assert_eq!(
        report.results[1].outcome,
        PresetOutcome::Skipped("already debloated (skipped)".to_string())
    );
    assert_eq!(
        report.results[2].outcome,
        PresetOutcome::Skipped("not on this device (skipped)".to_string())
    );
    assert_eq!(report.results[3].package, "com.miui.hybrid");
    assert_eq!(report.results[3].outcome, PresetOutcome::Success);
    assert_eq!(
        report.results[4].outcome,
        PresetOutcome::Skipped("not on this device (skipped)".to_string())
    );

    assert_eq!(
        report.inventory,
        Some(AppInventory {
            user_apps: Vec::new(),
            system_apps: vec!["com.miui.securitycenter".to_string()],
            restorable: strings(&["com.miui.hybrid", "com.xiaomi.glgm", "com.xiaomi.mipicks"]),
        })
    );

    assert_eq!(progress.len(), 2);
    assert_eq!(
        progress[0],
        PresetProgress {
            category: PresetCategory::GetAppsPromos,
            package: "com.xiaomi.mipicks",
            index: 1,
            total: 2,
            message: "Debloating GetApps & promos (1/2): com.xiaomi.mipicks".to_string(),
        }
    );
    assert_eq!(
        progress[1],
        PresetProgress {
            category: PresetCategory::GetAppsPromos,
            package: "com.miui.hybrid",
            index: 2,
            total: 2,
            message: "Debloating GetApps & promos (2/2): com.miui.hybrid".to_string(),
        }
    );

    let calls = fake.recorded_calls();
    assert_eq!(
        calls,
        vec![
            argv(&[
                "-s",
                "MIUI-7",
                "shell",
                "pm",
                "uninstall",
                "--user",
                "10",
                "com.xiaomi.mipicks"
            ]),
            argv(&[
                "-s",
                "MIUI-7",
                "shell",
                "pm",
                "uninstall",
                "--user",
                "10",
                "com.miui.hybrid"
            ]),
            argv(&[
                "-s", "MIUI-7", "shell", "pm", "list", "packages", "--user", "10", "-3"
            ]),
            argv(&[
                "-s", "MIUI-7", "shell", "pm", "list", "packages", "--user", "10", "-s"
            ]),
            argv(&[
                "-s", "MIUI-7", "shell", "pm", "list", "packages", "--user", "10", "-s", "-u"
            ]),
        ]
    );
    assert_no_reboot(&calls);
}

#[test]
fn miui_apply_preset_continues_after_package_failures_and_refreshes() {
    let current = inventory(
        &[
            "com.miui.msa.global",
            "com.miui.analytics",
            "com.miui.systemAdSolution",
        ],
        &[],
    );
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput {
            exit_code: 0,
            stdout: "Failure [DELETE_FAILED_INTERNAL_ERROR]\n".to_string(),
            stderr: String::new(),
        }),
        Ok(CommandOutput::success("Success\n")),
        Ok(CommandOutput::failure(
            1,
            "Exception occurred while executing 'uninstall':\njava.lang.SecurityException: denied\n",
        )),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success(
            "package:com.miui.msa.global\npackage:com.miui.systemAdSolution\n",
        )),
        Ok(CommandOutput::success(
            "package:com.miui.msa.global\npackage:com.miui.systemAdSolution\npackage:com.miui.analytics\n",
        )),
    ]);

    let mut progress = Vec::new();
    let report = apply_preset(
        &fake,
        "MIUI-8",
        0,
        PresetCategory::AdsTelemetry,
        &current,
        |event| progress.push(event.clone()),
    );

    assert_eq!(report.results.len(), 3);
    match &report.results[0].outcome {
        PresetOutcome::Failed(message) => {
            assert!(message.contains("DELETE_FAILED_INTERNAL_ERROR"));
        }
        other => panic!("expected Failed for first package, got {other:?}"),
    }
    assert_eq!(report.results[1].outcome, PresetOutcome::Success);
    match &report.results[2].outcome {
        PresetOutcome::Failed(message) => {
            assert!(message.contains("SecurityException: denied"));
        }
        other => panic!("expected Failed for third package, got {other:?}"),
    }
    assert_eq!(report.success_count(), 1);
    assert_eq!(report.failure_count(), 2);

    let inventory = report.inventory.as_ref().expect("inventory refreshed");
    assert_eq!(
        inventory.system_apps,
        strings(&["com.miui.msa.global", "com.miui.systemAdSolution"])
    );
    assert_eq!(inventory.restorable, vec!["com.miui.analytics"]);

    assert_eq!(progress.len(), 3);
    assert_eq!(
        progress[0].message,
        "Debloating Ads & telemetry (1/3): com.miui.msa.global"
    );
    assert_eq!(
        progress[1].message,
        "Debloating Ads & telemetry (2/3): com.miui.analytics"
    );
    assert_eq!(
        progress[2].message,
        "Debloating Ads & telemetry (3/3): com.miui.systemAdSolution"
    );
    assert_eq!(progress[0].index, 1);
    assert_eq!(progress[2].index, 3);
    assert_eq!(progress[0].total, 3);

    let calls = fake.recorded_calls();
    assert_eq!(calls.len(), 6);
    assert_eq!(
        calls[0],
        argv(&[
            "-s",
            "MIUI-8",
            "shell",
            "pm",
            "uninstall",
            "--user",
            "0",
            "com.miui.msa.global"
        ])
    );
    assert_eq!(
        calls[1],
        argv(&[
            "-s",
            "MIUI-8",
            "shell",
            "pm",
            "uninstall",
            "--user",
            "0",
            "com.miui.analytics"
        ])
    );
    assert_eq!(
        calls[2],
        argv(&[
            "-s",
            "MIUI-8",
            "shell",
            "pm",
            "uninstall",
            "--user",
            "0",
            "com.miui.systemAdSolution"
        ])
    );
    assert_no_reboot(&calls);
}

#[test]
fn miui_apply_preset_records_timeout_failure_and_continues() {
    let current = inventory(&["com.miui.msa.global", "com.miui.analytics"], &[]);
    let timeout = AdbError::Timeout {
        command: "-s MIUI-9 shell pm uninstall --user 0 com.miui.msa.global".to_string(),
        timeout: Duration::from_secs(30),
    };
    let fake = FakeAdb::with_responses([
        Err(timeout),
        Ok(CommandOutput::success("Success\n")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("package:com.miui.msa.global\n")),
        Ok(CommandOutput::success(
            "package:com.miui.msa.global\npackage:com.miui.analytics\n",
        )),
    ]);

    let mut progress = Vec::new();
    let report = apply_preset(
        &fake,
        "MIUI-9",
        0,
        PresetCategory::AdsTelemetry,
        &current,
        |event| progress.push(event.clone()),
    );

    assert_eq!(report.results.len(), 3);
    match &report.results[0].outcome {
        PresetOutcome::Failed(message) => assert!(message.contains("timed out")),
        other => panic!("expected Failed timeout result, got {other:?}"),
    }
    assert_eq!(report.results[1].outcome, PresetOutcome::Success);
    assert_eq!(
        report.results[2].outcome,
        PresetOutcome::Skipped("not on this device (skipped)".to_string())
    );
    assert_eq!(progress.len(), 2);
    let inventory = report.inventory.as_ref().expect("inventory refreshed");
    assert_eq!(inventory.system_apps, vec!["com.miui.msa.global"]);
    assert_eq!(inventory.restorable, vec!["com.miui.analytics"]);
    assert_eq!(fake.recorded_calls().len(), 5);
    assert_no_reboot(&fake.recorded_calls());
}

#[test]
fn miui_apply_preset_skips_all_without_debloat_command_when_nothing_active() {
    let current = inventory(&[], &["com.miui.notes"]);
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("package:com.miui.notes\n")),
    ]);

    let mut progress = Vec::new();
    let report = apply_preset(
        &fake,
        "MIUI-10",
        0,
        PresetCategory::OptionalStockApps,
        &current,
        |event| progress.push(event.clone()),
    );

    assert!(progress.is_empty());
    assert_eq!(report.results.len(), 8);
    assert_eq!(report.success_count(), 0);
    assert_eq!(report.failure_count(), 0);
    let notes = report
        .results
        .iter()
        .find(|result| result.package == "com.miui.notes")
        .unwrap();
    assert_eq!(
        notes.outcome,
        PresetOutcome::Skipped("already debloated (skipped)".to_string())
    );
    let other = report
        .results
        .iter()
        .find(|result| result.package == "com.miui.fm")
        .unwrap();
    assert_eq!(
        other.outcome,
        PresetOutcome::Skipped("not on this device (skipped)".to_string())
    );

    let calls = fake.recorded_calls();
    assert_eq!(calls.len(), 3);
    for call in &calls {
        assert!(
            !call.iter().any(|arg| arg == "uninstall"),
            "unexpected debloat call {call:?}"
        );
        assert!(
            call.iter().any(|arg| arg == "list"),
            "expected inventory refresh call {call:?}"
        );
    }
    assert_no_reboot(&calls);
}

#[test]
fn miui_apply_preset_stops_on_disconnect_or_missing_adb_and_keeps_partial_results() {
    let disconnect_current = inventory(
        &[
            "com.miui.msa.global",
            "com.miui.analytics",
            "com.miui.systemAdSolution",
        ],
        &[],
    );
    let disconnect = FakeAdb::with_responses([
        Ok(CommandOutput::success("Success\n")),
        Ok(CommandOutput::failure(
            1,
            "adb: error: device 'MIUI-11' not found\n",
        )),
    ]);
    let report = apply_preset(
        &disconnect,
        "MIUI-11",
        0,
        PresetCategory::AdsTelemetry,
        &disconnect_current,
        |_| {},
    );
    assert_eq!(
        report.abort_error,
        Some(AdbError::Disconnected {
            serial: "MIUI-11".to_string()
        })
    );
    assert_eq!(report.refresh_error, None);
    assert_eq!(report.inventory, None);
    assert_eq!(report.results.len(), 3);
    assert_eq!(report.results[0].outcome, PresetOutcome::Success);
    assert!(matches!(
        &report.results[1].outcome,
        PresetOutcome::Failed(message) if message.contains("disconnected")
    ));
    assert_eq!(report.results[2].outcome, PresetOutcome::NotAttempted);
    assert_eq!(report.success_count(), 1);
    assert_eq!(report.failure_count(), 1);
    let calls = disconnect.recorded_calls();
    assert_eq!(calls.len(), 2);
    assert_no_reboot(&calls);

    let missing_current = inventory(
        &[
            "com.miui.msa.global",
            "com.miui.analytics",
            "com.miui.systemAdSolution",
        ],
        &[],
    );
    let missing = FakeAdb::with_responses([Err(AdbError::AdbMissing("adb missing".to_string()))]);
    let report = apply_preset(
        &missing,
        "MIUI-12",
        0,
        PresetCategory::AdsTelemetry,
        &missing_current,
        |_| {},
    );
    assert_eq!(
        report.abort_error,
        Some(AdbError::AdbMissing("adb missing".to_string()))
    );
    assert_eq!(report.inventory, None);
    assert_eq!(report.results.len(), 3);
    assert!(matches!(
        &report.results[0].outcome,
        PresetOutcome::Failed(message) if message.contains("adb missing")
    ));
    assert_eq!(report.results[1].outcome, PresetOutcome::NotAttempted);
    assert_eq!(report.results[2].outcome, PresetOutcome::NotAttempted);
    assert_eq!(missing.recorded_calls().len(), 1);
    assert_no_reboot(&missing.recorded_calls());
}

#[test]
fn miui_apply_preset_refresh_failure_keeps_per_package_results() {
    let current = inventory(&["com.xiaomi.mipicks", "com.xiaomi.glgm"], &[]);
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success("Success\n")),
        Ok(CommandOutput::success("Success\n")),
        Ok(CommandOutput::failure(1, "inventory refresh failed\n")),
    ]);
    let report = apply_preset(
        &fake,
        "MIUI-13",
        0,
        PresetCategory::GetAppsPromos,
        &current,
        |_| {},
    );
    assert_eq!(report.success_count(), 2);
    assert_eq!(report.failure_count(), 0);
    assert_eq!(report.results.len(), 5);
    assert!(
        matches!(
            &report.refresh_error,
            Some(AdbError::CommandFailed { stderr, .. }) if stderr.contains("inventory refresh failed")
        ),
        "unexpected refresh error: {:?}",
        report.refresh_error
    );
    assert_eq!(report.abort_error, None);
    assert_eq!(report.inventory, None);
    assert_eq!(fake.recorded_calls().len(), 3);
    assert_no_reboot(&fake.recorded_calls());
}

#[test]
fn miui_preset_report_type_is_reusable_by_controller() {
    let report = PresetApplyReport {
        category: PresetCategory::AdsTelemetry,
        results: Vec::new(),
        inventory: None,
        refresh_error: None,
        abort_error: None,
    };
    assert_eq!(report.success_count(), 0);
    assert_eq!(report.failure_count(), 0);
}
