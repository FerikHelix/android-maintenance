mod support;

use android_maintenance::adb::{AdbError, CommandOutput};
use android_maintenance::optimize::{
    AnimationScale, Metric, ResetTweaksReport, TweakKind, TweakValue, Tweaks, format_bytes,
    parse_memory, parse_storage, parse_tweak_value, read_device_stats, read_device_stats_lenient,
    read_tweak, read_tweaks, read_tweaks_lenient, reset_tweaks, set_animation_scale,
    set_dont_keep_activities, set_stay_awake_while_charging, stop_background_apps, storage_argv,
    trim_caches, tweak_read_argv, tweak_write_argv,
};
use std::time::Duration;
use support::FakeAdb;

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

const DF_TYPICAL: &str = "\
Filesystem     1K-blocks     Used Available Use% Mounted on
/dev/block/dm-15 114920448 48291232 66629216  43% /data
";

const MEMINFO_TYPICAL: &str = "\
MemTotal:        3870192 kB
MemFree:          123456 kB
MemAvailable:    2345678 kB
Buffers:           12345 kB
";

fn defaults_tweaks() -> Tweaks {
    Tweaks {
        window_animation_scale: Metric::Available(TweakValue::AnimationScale(1.0)),
        transition_animation_scale: Metric::Available(TweakValue::AnimationScale(1.0)),
        animator_duration_scale: Metric::Available(TweakValue::AnimationScale(1.0)),
        stay_awake_while_charging: Metric::Available(TweakValue::Off),
        dont_keep_activities: Metric::Available(TweakValue::Off),
    }
}

#[test]
fn optimize_parse_typical_toybox_df() {
    let stats = parse_storage(DF_TYPICAL).unwrap();
    assert_eq!(stats.total_bytes, 114_920_448 * 1024);
    assert_eq!(stats.available_bytes, 66_629_216 * 1024);
    assert_eq!(stats.used_bytes, (114_920_448 - 66_629_216) * 1024);
    assert_eq!(stats.total_bytes, stats.used_bytes + stats.available_bytes);
}

#[test]
fn optimize_parse_df_handles_wrapped_rows_and_extra_columns() {
    let wrapped = "\
Filesystem 1K-blocks Used Available Use% Mounted on
/dev/block/platform/soc/1d84000.ufshc/by-name/userdata
                      1000000 400000 600000  40% /data
";
    let stats = parse_storage(wrapped).unwrap();
    assert_eq!(stats.total_bytes, 1_000_000 * 1024);
    assert_eq!(stats.used_bytes, 400_000 * 1024);
    assert_eq!(stats.available_bytes, 600_000 * 1024);

    let extra_columns = "\
Filesystem 1K-blocks Type Used Available Use% Mounted on
/dev/block/dm-15 ext4 2000 500 1500 25% /data
";
    let stats = parse_storage(extra_columns).unwrap();
    assert_eq!(stats.total_bytes, 2000 * 1024);
    assert_eq!(stats.used_bytes, 500 * 1024);
    assert_eq!(stats.available_bytes, 1500 * 1024);

    let two_sizes = "\
Filesystem 1K-blocks Available Use% Mounted on
/dev/block/dm-15 1000 400 40% /data
";
    let stats = parse_storage(two_sizes).unwrap();
    assert_eq!(stats.total_bytes, 1000 * 1024);
    assert_eq!(stats.available_bytes, 400 * 1024);
    assert_eq!(stats.used_bytes, 600 * 1024);
}

#[test]
fn optimize_parse_df_rejects_malformed_or_missing_values() {
    for output in [
        "",
        "Filesystem 1K-blocks Used Available Use% Mounted on\n",
        "/dev/block/dm-15 1000 400 600 40% /system\n",
        "/dev/block/dm-15 abc 400 600 40% /data\n",
        "/dev/block/dm-15 0 0 0 0% /data\n",
        "/dev/block/dm-15 1000 400 1200 40% /data\n",
    ] {
        let err = parse_storage(output).unwrap_err();
        assert!(
            matches!(err, AdbError::Parse { ref what, .. } if what.contains("df")),
            "unexpected error for {output:?}: {err:?}"
        );
    }
}

#[test]
fn optimize_parse_memory_reads_totals_and_availability() {
    let memory = parse_memory(MEMINFO_TYPICAL).unwrap();
    assert_eq!(memory.total_bytes, 3_870_192 * 1024);
    assert_eq!(memory.available_bytes, 2_345_678 * 1024);
    assert_eq!(memory.used_bytes, (3_870_192 - 2_345_678) * 1024);
}

#[test]
fn optimize_parse_memory_rejects_missing_or_malformed_keys() {
    for output in [
        "",
        "MemTotal:        3870192 kB\n",
        "MemAvailable:    2345678 kB\n",
        "MemTotal:        abc kB\nMemAvailable:    100 kB\n",
        "MemTotal:        100 kB\nMemAvailable:    nope\n",
        "MemTotal:        100 kB\nMemAvailable:    200 kB\n",
        "MemTotal:        0 kB\nMemAvailable:    0 kB\n",
    ] {
        let err = parse_memory(output).unwrap_err();
        assert!(
            matches!(err, AdbError::Parse { ref what, .. } if what.contains("meminfo")),
            "unexpected error for {output:?}: {err:?}"
        );
    }
}

#[test]
fn optimize_format_bytes_produces_human_readable_units() {
    assert_eq!(format_bytes(0), "0 B");
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(1024), "1.0 KB");
    assert_eq!(format_bytes(1536), "1.5 KB");
    assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.0 GB");
    assert_eq!(format_bytes(2 * 1024_u64.pow(4)), "2.0 TB");
}

#[test]
fn optimize_read_device_stats_pins_serial_and_parses_both_metrics() {
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success(DF_TYPICAL)),
        Ok(CommandOutput::success(MEMINFO_TYPICAL)),
    ]);

    let stats = read_device_stats(&fake, "SER-1").unwrap();
    let storage = stats.storage.available().unwrap();
    assert_eq!(storage.total_bytes, 114_920_448 * 1024);
    let memory = stats.memory.available().unwrap();
    assert_eq!(memory.total_bytes, 3_870_192 * 1024);

    assert_eq!(
        fake.recorded_calls(),
        vec![
            argv(&["-s", "SER-1", "shell", "df", "-k", "/data"]),
            argv(&["-s", "SER-1", "shell", "cat", "/proc/meminfo"]),
        ]
    );
    assert_eq!(
        storage_argv("SER-1"),
        argv(&["-s", "SER-1", "shell", "df", "-k", "/data"])
    );
}

#[test]
fn optimize_read_device_stats_marks_each_metric_unavailable_independently() {
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::failure(1, "df: /data: Permission denied\n")),
        Ok(CommandOutput::success(MEMINFO_TYPICAL)),
    ]);
    let stats = read_device_stats(&fake, "SER-1").unwrap();
    assert!(!stats.storage.is_available());
    assert!(stats.storage.error().unwrap().contains("Permission denied"));
    assert!(stats.memory.is_available());
    assert_eq!(fake.recorded_calls().len(), 2);

    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success(DF_TYPICAL)),
        Ok(CommandOutput::success("garbage output\n")),
    ]);
    let stats = read_device_stats(&fake, "SER-1").unwrap();
    assert!(stats.storage.is_available());
    assert!(!stats.memory.is_available());
    assert!(stats.memory.error().unwrap().contains("failed to parse"));
    assert_eq!(fake.recorded_calls().len(), 2);
}

#[test]
fn optimize_read_device_stats_propagates_hard_errors() {
    let fake = FakeAdb::with_responses([Ok(CommandOutput::failure(
        1,
        "adb: error: device 'SER-1' not found\n",
    ))]);
    let err = read_device_stats(&fake, "SER-1").unwrap_err();
    assert_eq!(
        err,
        AdbError::Disconnected {
            serial: "SER-1".to_string()
        }
    );
    assert_eq!(
        fake.recorded_calls(),
        vec![argv(&["-s", "SER-1", "shell", "df", "-k", "/data"])]
    );

    let timeout = AdbError::Timeout {
        command: "df".to_string(),
        timeout: Duration::from_secs(5),
    };
    let fake = FakeAdb::with_responses([Err(timeout.clone())]);
    assert_eq!(read_device_stats(&fake, "SER-1").unwrap_err(), timeout);
}

#[test]
fn optimize_cleanup_commands_build_pinned_argv_and_succeed() {
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("")),
    ]);

    trim_caches(&fake, "ABC").unwrap();
    stop_background_apps(&fake, "ABC").unwrap();

    assert_eq!(
        fake.recorded_calls(),
        vec![
            argv(&["-s", "ABC", "shell", "pm", "trim-caches", "999G"]),
            argv(&["-s", "ABC", "shell", "am", "kill-all"]),
        ]
    );
}

#[test]
fn optimize_cleanup_commands_propagate_nonzero_and_printed_failures() {
    let fake = FakeAdb::with_responses([Ok(CommandOutput::failure(1, "Failure [trim denied]\n"))]);
    let err = trim_caches(&fake, "ABC").unwrap_err();
    match err {
        AdbError::CommandFailed {
            command,
            exit,
            stderr,
        } => {
            assert_eq!(command, "-s ABC shell pm trim-caches 999G");
            assert_eq!(exit, 1);
            assert!(stderr.contains("trim denied"));
        }
        other => panic!("expected CommandFailed, got {other:?}"),
    }

    let fake = FakeAdb::with_responses([Ok(CommandOutput::success("Failure [not allowed]\n"))]);
    let err = stop_background_apps(&fake, "ABC").unwrap_err();
    assert!(
        matches!(err, AdbError::CommandFailed { ref command, ref stderr, .. }
            if command == "-s ABC shell am kill-all" && stderr.contains("Failure")),
        "unexpected error: {err:?}"
    );

    let fake = FakeAdb::with_responses([Ok(CommandOutput::success("Error: boom\n"))]);
    let err = trim_caches(&fake, "ABC").unwrap_err();
    assert!(
        matches!(err, AdbError::CommandFailed { ref stderr, .. } if stderr.contains("Error")),
        "unexpected error: {err:?}"
    );

    let fake = FakeAdb::with_responses([Ok(CommandOutput {
        exit_code: 0,
        stdout: String::new(),
        stderr: "java.lang.SecurityException: nope\n".to_string(),
    })]);
    let err = stop_background_apps(&fake, "ABC").unwrap_err();
    assert!(
        matches!(err, AdbError::CommandFailed { ref stderr, .. } if stderr.contains("Exception")),
        "unexpected error: {err:?}"
    );
}

#[test]
fn optimize_cleanup_commands_propagate_disconnect_and_runner_errors() {
    let fake = FakeAdb::with_responses([Ok(CommandOutput::failure(1, "error: device offline\n"))]);
    assert_eq!(
        trim_caches(&fake, "ABC").unwrap_err(),
        AdbError::Disconnected {
            serial: "ABC".to_string()
        }
    );

    let timeout = AdbError::Timeout {
        command: "trim".to_string(),
        timeout: Duration::from_secs(30),
    };
    let fake = FakeAdb::with_responses([Err(timeout.clone())]);
    assert_eq!(stop_background_apps(&fake, "ABC").unwrap_err(), timeout);
}

#[test]
fn optimize_read_tweaks_parses_values_and_uses_pinned_get_argv() {
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success("1\n")),
        Ok(CommandOutput::success("0.5\n")),
        Ok(CommandOutput::success("0\n")),
        Ok(CommandOutput::success("7\n")),
        Ok(CommandOutput::success("0\n")),
    ]);

    let tweaks = read_tweaks(&fake, "DEV-9").unwrap();
    assert_eq!(
        tweaks.window_animation_scale,
        Metric::Available(TweakValue::AnimationScale(1.0))
    );
    assert_eq!(
        tweaks.transition_animation_scale,
        Metric::Available(TweakValue::AnimationScale(0.5))
    );
    assert_eq!(
        tweaks.animator_duration_scale,
        Metric::Available(TweakValue::AnimationScale(0.0))
    );
    assert_eq!(
        tweaks.stay_awake_while_charging,
        Metric::Available(TweakValue::On)
    );
    assert_eq!(
        tweaks.dont_keep_activities,
        Metric::Available(TweakValue::Off)
    );
    assert_eq!(
        tweaks.window_animation_scale.available().unwrap().display(),
        "1x"
    );
    assert_eq!(
        tweaks
            .transition_animation_scale
            .available()
            .unwrap()
            .display(),
        "0.5x"
    );
    assert_eq!(
        tweaks
            .stay_awake_while_charging
            .available()
            .unwrap()
            .display(),
        "On"
    );
    assert_eq!(
        tweaks.get(TweakKind::DontKeepActivities),
        &Metric::Available(TweakValue::Off)
    );

    assert_eq!(
        fake.recorded_calls(),
        vec![
            argv(&[
                "-s",
                "DEV-9",
                "shell",
                "settings",
                "get",
                "global",
                "window_animation_scale"
            ]),
            argv(&[
                "-s",
                "DEV-9",
                "shell",
                "settings",
                "get",
                "global",
                "transition_animation_scale"
            ]),
            argv(&[
                "-s",
                "DEV-9",
                "shell",
                "settings",
                "get",
                "global",
                "animator_duration_scale"
            ]),
            argv(&[
                "-s",
                "DEV-9",
                "shell",
                "settings",
                "get",
                "global",
                "stay_on_while_plugged_in"
            ]),
            argv(&[
                "-s",
                "DEV-9",
                "shell",
                "settings",
                "get",
                "global",
                "always_finish_activities"
            ]),
        ]
    );
    assert_eq!(
        tweak_read_argv("DEV-9", TweakKind::DontKeepActivities),
        fake.recorded_calls()[4]
    );
}

#[test]
fn optimize_tweak_defaults_and_animation_values_are_expected() {
    assert_eq!(TweakKind::ALL.len(), 5);
    for kind in [
        TweakKind::WindowAnimationScale,
        TweakKind::TransitionAnimationScale,
        TweakKind::AnimatorDurationScale,
    ] {
        assert_eq!(kind.default_value(), TweakValue::AnimationScale(1.0));
        assert_eq!(kind.default_setting_value(), "1");
        assert!(kind.is_animation_scale());
    }
    for kind in [
        TweakKind::StayAwakeWhileCharging,
        TweakKind::DontKeepActivities,
    ] {
        assert_eq!(kind.default_value(), TweakValue::Off);
        assert_eq!(kind.default_setting_value(), "0");
        assert!(!kind.is_animation_scale());
    }
    assert_eq!(AnimationScale::ALL.len(), 3);
    assert_eq!(AnimationScale::Off.setting_value(), "0");
    assert_eq!(AnimationScale::Half.setting_value(), "0.5");
    assert_eq!(AnimationScale::One.setting_value(), "1");
    assert_eq!(AnimationScale::Half.label(), "0.5x");
    assert_eq!(AnimationScale::parse("0.5"), Some(AnimationScale::Half));
    assert_eq!(AnimationScale::parse("2"), None);
}

#[test]
fn optimize_parse_tweak_values_handles_numeric_and_invalid_values() {
    assert_eq!(
        parse_tweak_value(TweakKind::WindowAnimationScale, "0\n").unwrap(),
        TweakValue::AnimationScale(0.0)
    );
    assert_eq!(
        parse_tweak_value(TweakKind::WindowAnimationScale, "0.5\n").unwrap(),
        TweakValue::AnimationScale(0.5)
    );
    assert_eq!(
        parse_tweak_value(TweakKind::WindowAnimationScale, "2.5\n").unwrap(),
        TweakValue::AnimationScale(2.5)
    );
    assert_eq!(
        parse_tweak_value(TweakKind::WindowAnimationScale, "2.5\n")
            .unwrap()
            .display(),
        "2.5x"
    );
    for bad in ["", "null", "abc", "NaN", "inf"] {
        assert!(parse_tweak_value(TweakKind::WindowAnimationScale, bad).is_err());
    }

    assert_eq!(
        parse_tweak_value(TweakKind::StayAwakeWhileCharging, "7\n").unwrap(),
        TweakValue::On
    );
    assert_eq!(
        parse_tweak_value(TweakKind::StayAwakeWhileCharging, "1\n").unwrap(),
        TweakValue::On
    );
    assert_eq!(
        parse_tweak_value(TweakKind::StayAwakeWhileCharging, "0\n").unwrap(),
        TweakValue::Off
    );
    assert_eq!(
        parse_tweak_value(TweakKind::DontKeepActivities, "2\n").unwrap(),
        TweakValue::On
    );
    for bad in ["", "null", "true", "1.5"] {
        assert!(parse_tweak_value(TweakKind::DontKeepActivities, bad).is_err());
    }
}

#[test]
fn optimize_tweak_read_unavailable_is_isolated_from_other_tweaks() {
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success("null\n")),
        Ok(CommandOutput::success("0.5\n")),
        Ok(CommandOutput::success("1\n")),
        Ok(CommandOutput::success("1\n")),
        Ok(CommandOutput::success("1\n")),
    ]);
    let tweaks = read_tweaks(&fake, "DEV").unwrap();
    assert!(!tweaks.window_animation_scale.is_available());
    assert!(
        tweaks
            .window_animation_scale
            .error()
            .unwrap()
            .contains("window_animation_scale")
    );
    assert_eq!(
        tweaks.transition_animation_scale,
        Metric::Available(TweakValue::AnimationScale(0.5))
    );
    assert_eq!(
        tweaks.animator_duration_scale,
        Metric::Available(TweakValue::AnimationScale(1.0))
    );
    assert_eq!(
        tweaks.stay_awake_while_charging,
        Metric::Available(TweakValue::On)
    );
    assert_eq!(
        tweaks.dont_keep_activities,
        Metric::Available(TweakValue::On)
    );

    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::failure(1, "Error: permission denied\n")),
        Ok(CommandOutput::success("garbage\n")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("0\n")),
        Ok(CommandOutput::success("0\n")),
    ]);
    let tweaks = read_tweaks(&fake, "DEV").unwrap();
    assert!(!tweaks.window_animation_scale.is_available());
    assert!(
        tweaks
            .window_animation_scale
            .error()
            .unwrap()
            .contains("permission denied")
    );
    assert!(!tweaks.transition_animation_scale.is_available());
    assert!(!tweaks.animator_duration_scale.is_available());
    assert_eq!(
        tweaks.stay_awake_while_charging,
        Metric::Available(TweakValue::Off)
    );
    assert_eq!(
        tweaks.dont_keep_activities,
        Metric::Available(TweakValue::Off)
    );

    let fake = FakeAdb::with_responses([Ok(CommandOutput::failure(1, "boom\n"))]);
    let transition = read_tweak(&fake, "SER", TweakKind::TransitionAnimationScale).unwrap();
    assert!(!transition.is_available());
    assert!(transition.error().unwrap().contains("boom"));
    assert_eq!(
        fake.recorded_calls(),
        vec![argv(&[
            "-s",
            "SER",
            "shell",
            "settings",
            "get",
            "global",
            "transition_animation_scale"
        ])]
    );
}

#[test]
fn optimize_tweak_reads_propagate_disconnect() {
    let fake = FakeAdb::with_responses([Ok(CommandOutput::failure(
        1,
        "adb: error: device 'SER' not found\n",
    ))]);
    let err = read_tweaks(&fake, "SER").unwrap_err();
    assert_eq!(
        err,
        AdbError::Disconnected {
            serial: "SER".to_string()
        }
    );
    assert_eq!(fake.recorded_calls().len(), 1);
}

#[test]
fn optimize_set_tweaks_send_exact_pinned_put_argv() {
    let fake = FakeAdb::with_responses((0..7).map(|_| Ok(CommandOutput::success(""))));

    set_animation_scale(
        &fake,
        "XYZ",
        TweakKind::WindowAnimationScale,
        AnimationScale::Half,
    )
    .unwrap();
    set_animation_scale(
        &fake,
        "XYZ",
        TweakKind::TransitionAnimationScale,
        AnimationScale::Off,
    )
    .unwrap();
    set_animation_scale(
        &fake,
        "XYZ",
        TweakKind::AnimatorDurationScale,
        AnimationScale::One,
    )
    .unwrap();
    set_stay_awake_while_charging(&fake, "XYZ", true).unwrap();
    set_stay_awake_while_charging(&fake, "XYZ", false).unwrap();
    set_dont_keep_activities(&fake, "XYZ", true).unwrap();
    set_dont_keep_activities(&fake, "XYZ", false).unwrap();

    assert_eq!(
        fake.recorded_calls(),
        vec![
            argv(&[
                "-s",
                "XYZ",
                "shell",
                "settings",
                "put",
                "global",
                "window_animation_scale",
                "0.5"
            ]),
            argv(&[
                "-s",
                "XYZ",
                "shell",
                "settings",
                "put",
                "global",
                "transition_animation_scale",
                "0"
            ]),
            argv(&[
                "-s",
                "XYZ",
                "shell",
                "settings",
                "put",
                "global",
                "animator_duration_scale",
                "1"
            ]),
            argv(&[
                "-s",
                "XYZ",
                "shell",
                "settings",
                "put",
                "global",
                "stay_on_while_plugged_in",
                "7"
            ]),
            argv(&[
                "-s",
                "XYZ",
                "shell",
                "settings",
                "put",
                "global",
                "stay_on_while_plugged_in",
                "0"
            ]),
            argv(&[
                "-s",
                "XYZ",
                "shell",
                "settings",
                "put",
                "global",
                "always_finish_activities",
                "1"
            ]),
            argv(&[
                "-s",
                "XYZ",
                "shell",
                "settings",
                "put",
                "global",
                "always_finish_activities",
                "0"
            ]),
        ]
    );
    assert_eq!(
        tweak_write_argv("XYZ", TweakKind::DontKeepActivities, "0"),
        fake.recorded_calls()[6]
    );
}

#[test]
fn optimize_set_animation_scale_rejects_non_animation_kind() {
    let fake = FakeAdb::new();
    let err = set_animation_scale(
        &fake,
        "XYZ",
        TweakKind::StayAwakeWhileCharging,
        AnimationScale::One,
    )
    .unwrap_err();
    assert!(matches!(err, AdbError::Parse { .. }));
    assert!(fake.recorded_calls().is_empty());
}

#[test]
fn optimize_tweak_writes_propagate_failures() {
    let fake =
        FakeAdb::with_responses([Ok(CommandOutput::failure(1, "Error: permission denied\n"))]);
    let err = set_stay_awake_while_charging(&fake, "SER", true).unwrap_err();
    match err {
        AdbError::CommandFailed {
            command,
            exit,
            stderr,
        } => {
            assert_eq!(
                command,
                "-s SER shell settings put global stay_on_while_plugged_in 7"
            );
            assert_eq!(exit, 1);
            assert!(stderr.contains("permission denied"));
        }
        other => panic!("expected CommandFailed, got {other:?}"),
    }

    let fake = FakeAdb::with_responses([Ok(CommandOutput::success("Failure [not allowed]\n"))]);
    let err = set_dont_keep_activities(&fake, "SER", true).unwrap_err();
    assert!(
        matches!(err, AdbError::CommandFailed { ref stderr, .. } if stderr.contains("Failure")),
        "unexpected error: {err:?}"
    );

    let fake = FakeAdb::with_responses([Ok(CommandOutput::failure(
        1,
        "adb: error: device 'SER' not found\n",
    ))]);
    assert_eq!(
        set_animation_scale(
            &fake,
            "SER",
            TweakKind::WindowAnimationScale,
            AnimationScale::One
        )
        .unwrap_err(),
        AdbError::Disconnected {
            serial: "SER".to_string()
        }
    );

    let timeout = AdbError::Timeout {
        command: "put".to_string(),
        timeout: Duration::from_secs(30),
    };
    let fake = FakeAdb::with_responses([Err(timeout.clone())]);
    assert_eq!(
        set_dont_keep_activities(&fake, "SER", false).unwrap_err(),
        timeout
    );
}

#[test]
fn optimize_reset_tweaks_writes_all_defaults_then_rereads() {
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("1\n")),
        Ok(CommandOutput::success("1\n")),
        Ok(CommandOutput::success("1\n")),
        Ok(CommandOutput::success("0\n")),
        Ok(CommandOutput::success("0\n")),
    ]);

    let report = reset_tweaks(&fake, "RESET-1").unwrap();
    assert!(report.all_succeeded());
    assert!(report.failures.is_empty());
    assert_eq!(report.tweaks, defaults_tweaks());

    let expected = vec![
        argv(&[
            "-s",
            "RESET-1",
            "shell",
            "settings",
            "put",
            "global",
            "window_animation_scale",
            "1",
        ]),
        argv(&[
            "-s",
            "RESET-1",
            "shell",
            "settings",
            "put",
            "global",
            "transition_animation_scale",
            "1",
        ]),
        argv(&[
            "-s",
            "RESET-1",
            "shell",
            "settings",
            "put",
            "global",
            "animator_duration_scale",
            "1",
        ]),
        argv(&[
            "-s",
            "RESET-1",
            "shell",
            "settings",
            "put",
            "global",
            "stay_on_while_plugged_in",
            "0",
        ]),
        argv(&[
            "-s",
            "RESET-1",
            "shell",
            "settings",
            "put",
            "global",
            "always_finish_activities",
            "0",
        ]),
        argv(&[
            "-s",
            "RESET-1",
            "shell",
            "settings",
            "get",
            "global",
            "window_animation_scale",
        ]),
        argv(&[
            "-s",
            "RESET-1",
            "shell",
            "settings",
            "get",
            "global",
            "transition_animation_scale",
        ]),
        argv(&[
            "-s",
            "RESET-1",
            "shell",
            "settings",
            "get",
            "global",
            "animator_duration_scale",
        ]),
        argv(&[
            "-s",
            "RESET-1",
            "shell",
            "settings",
            "get",
            "global",
            "stay_on_while_plugged_in",
        ]),
        argv(&[
            "-s",
            "RESET-1",
            "shell",
            "settings",
            "get",
            "global",
            "always_finish_activities",
        ]),
    ];
    assert_eq!(fake.recorded_calls(), expected);
    assert!(
        fake.recorded_calls()
            .iter()
            .all(|call| !call.iter().any(|arg| arg.contains("miui_optimization")))
    );
}

#[test]
fn optimize_reset_tweaks_collects_partial_failures_and_rereads() {
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::failure(1, "Failure [SECURITY]\n")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("Error: permission denied\n")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("1\n")),
        Ok(CommandOutput::success("0.5\n")),
        Ok(CommandOutput::success("1\n")),
        Ok(CommandOutput::success("1\n")),
        Ok(CommandOutput::success("0\n")),
    ]);

    let report: ResetTweaksReport = reset_tweaks(&fake, "RESET-2").unwrap();
    assert!(!report.all_succeeded());
    assert_eq!(report.failures.len(), 2);
    assert_eq!(report.failures[0].kind, TweakKind::TransitionAnimationScale);
    assert!(report.failures[0].message.contains("SECURITY"));
    assert_eq!(report.failures[1].kind, TweakKind::StayAwakeWhileCharging);
    assert!(report.failures[1].message.contains("permission denied"));

    assert_eq!(
        report.tweaks.window_animation_scale,
        Metric::Available(TweakValue::AnimationScale(1.0))
    );
    assert_eq!(
        report.tweaks.transition_animation_scale,
        Metric::Available(TweakValue::AnimationScale(0.5))
    );
    assert_eq!(
        report.tweaks.animator_duration_scale,
        Metric::Available(TweakValue::AnimationScale(1.0))
    );
    assert_eq!(
        report.tweaks.stay_awake_while_charging,
        Metric::Available(TweakValue::On)
    );
    assert_eq!(
        report.tweaks.dont_keep_activities,
        Metric::Available(TweakValue::Off)
    );

    let calls = fake.recorded_calls();
    assert_eq!(calls.len(), 10);
    for call in &calls {
        assert_eq!(call[0], "-s");
        assert_eq!(call[1], "RESET-2");
        assert!(!call.iter().any(|arg| arg.contains("miui_optimization")));
    }
    assert_eq!(
        calls[0],
        argv(&[
            "-s",
            "RESET-2",
            "shell",
            "settings",
            "put",
            "global",
            "window_animation_scale",
            "1"
        ])
    );
    assert_eq!(
        calls[3],
        argv(&[
            "-s",
            "RESET-2",
            "shell",
            "settings",
            "put",
            "global",
            "stay_on_while_plugged_in",
            "0"
        ])
    );
    assert_eq!(
        calls[4],
        argv(&[
            "-s",
            "RESET-2",
            "shell",
            "settings",
            "put",
            "global",
            "always_finish_activities",
            "0"
        ])
    );
    assert_eq!(
        calls[5],
        argv(&[
            "-s",
            "RESET-2",
            "shell",
            "settings",
            "get",
            "global",
            "window_animation_scale"
        ])
    );
    assert_eq!(
        calls[9],
        argv(&[
            "-s",
            "RESET-2",
            "shell",
            "settings",
            "get",
            "global",
            "always_finish_activities"
        ])
    );
}

#[test]
fn optimize_reset_tweaks_mismatched_reread_is_failure_not_success() {
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("0.5\n")),
        Ok(CommandOutput::success("1\n")),
        Ok(CommandOutput::success("1\n")),
        Ok(CommandOutput::success("0\n")),
        Ok(CommandOutput::success("0\n")),
    ]);
    let report = reset_tweaks(&fake, "RESET-M").unwrap();
    assert!(!report.all_succeeded());
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.failures[0].kind, TweakKind::WindowAnimationScale);
    assert!(report.failures[0].message.contains("instead of default"));
    assert_eq!(report.reread_error, None);
    assert_eq!(
        report.tweaks.window_animation_scale,
        Metric::Available(TweakValue::AnimationScale(0.5))
    );
}

#[test]
fn optimize_reset_tweaks_reread_failure_keeps_write_failures_and_marks_unavailable() {
    let timeout = AdbError::Timeout {
        command: "settings get".to_string(),
        timeout: Duration::from_secs(5),
    };
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::failure(1, "write denied\n")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::success("")),
        Err(timeout.clone()),
        Ok(CommandOutput::success("1\n")),
        Ok(CommandOutput::success("1\n")),
        Ok(CommandOutput::success("0\n")),
        Ok(CommandOutput::success("0\n")),
    ]);
    let report = reset_tweaks(&fake, "RESET-T").unwrap();
    assert!(!report.all_succeeded());
    assert_eq!(report.reread_error, Some(timeout));
    assert!(report.failures.iter().any(|failure| failure.kind
        == TweakKind::TransitionAnimationScale
        && failure.message.contains("write denied")));
    assert!(
        report
            .failures
            .iter()
            .any(|failure| failure.kind == TweakKind::WindowAnimationScale
                && failure.message.contains("could not verify"))
    );
    assert!(
        matches!(&report.tweaks.window_animation_scale, Metric::Unavailable(error) if error.contains("timed out"))
    );
    assert_eq!(
        report.tweaks.transition_animation_scale,
        Metric::Available(TweakValue::AnimationScale(1.0))
    );
    assert_eq!(
        report.tweaks.stay_awake_while_charging,
        Metric::Available(TweakValue::Off)
    );
    assert_eq!(fake.recorded_calls().len(), 10);
}

#[test]
fn optimize_lenient_reads_keep_successful_halves_and_mark_failed_parts_unavailable() {
    let timeout = AdbError::Timeout {
        command: "settings get".to_string(),
        timeout: Duration::from_secs(5),
    };
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success(DF_TYPICAL)),
        Ok(CommandOutput::success(MEMINFO_TYPICAL)),
    ]);
    let (stats, error) = read_device_stats_lenient(&fake, "SER-L").unwrap();
    assert_eq!(error, None);
    assert!(stats.storage.is_available());
    assert!(stats.memory.is_available());

    let df_timeout = AdbError::Timeout {
        command: "df".to_string(),
        timeout: Duration::from_secs(5),
    };
    let fake = FakeAdb::with_responses([
        Err(df_timeout.clone()),
        Ok(CommandOutput::success(MEMINFO_TYPICAL)),
    ]);
    let (stats, error) = read_device_stats_lenient(&fake, "SER-L").unwrap();
    assert_eq!(error, Some(df_timeout));
    assert!(matches!(stats.storage, Metric::Unavailable(ref error) if error.contains("timed out")));
    assert!(stats.memory.is_available());

    let fake = FakeAdb::with_responses([
        Err(timeout.clone()),
        Ok(CommandOutput::success("0.5\n")),
        Ok(CommandOutput::success("1\n")),
        Ok(CommandOutput::success("7\n")),
        Ok(CommandOutput::success("0\n")),
    ]);
    let (tweaks, error) = read_tweaks_lenient(&fake, "SER-L").unwrap();
    assert_eq!(error, Some(timeout));
    assert!(matches!(
        tweaks.window_animation_scale,
        Metric::Unavailable(ref error) if error.contains("timed out")
    ));
    assert_eq!(
        tweaks.transition_animation_scale,
        Metric::Available(TweakValue::AnimationScale(0.5))
    );
    assert_eq!(
        tweaks.stay_awake_while_charging,
        Metric::Available(TweakValue::On)
    );
    assert_eq!(
        tweaks.dont_keep_activities,
        Metric::Available(TweakValue::Off)
    );
}

#[test]
fn optimize_reset_tweaks_propagates_disconnect_and_stops() {
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success("")),
        Ok(CommandOutput::failure(
            1,
            "adb: error: device 'RESET-3' not found\n",
        )),
    ]);

    let err = reset_tweaks(&fake, "RESET-3").unwrap_err();
    assert_eq!(
        err,
        AdbError::Disconnected {
            serial: "RESET-3".to_string()
        }
    );
    assert_eq!(fake.recorded_calls().len(), 2);
}
