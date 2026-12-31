mod support;

use android_maintenance::adb::{AdbError, CommandOutput};
use android_maintenance::apps::{
    AppFilter, AppInventory, AppKind, FilterResult, TypeFilter, active_system_apps_argv,
    active_user_apps_argv, debloat_package, debloat_system_app, ensure_mutation_success,
    fetch_inventory, filter_apps, parse_package_list, restore_argv, restore_system_app,
    system_debloat_argv, uninstall_user_app, uninstalled_system_packages_argv, user_uninstall_argv,
};
use support::FakeAdb;

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn sample_inventory() -> AppInventory {
    AppInventory {
        user_apps: vec![
            "com.google.android.apps.photos".to_string(),
            "org.chat.app".to_string(),
        ],
        system_apps: vec![
            "com.miui.notes".to_string(),
            "com.google.android.gm".to_string(),
            "com.google.android.youtube".to_string(),
        ],
        restorable: vec![
            "com.google.android.apps.maps".to_string(),
            "com.miui.video".to_string(),
        ],
    }
}

#[test]
fn apps_inventory_builders_pin_serial_and_exact_argv() {
    assert_eq!(
        active_user_apps_argv("SERIAL-1", 0),
        argv(&[
            "-s", "SERIAL-1", "shell", "pm", "list", "packages", "--user", "0", "-3"
        ])
    );
    assert_eq!(
        active_system_apps_argv("SERIAL-1", 10),
        argv(&[
            "-s", "SERIAL-1", "shell", "pm", "list", "packages", "--user", "10", "-s"
        ])
    );
    assert_eq!(
        uninstalled_system_packages_argv("SERIAL-1", 10),
        argv(&[
            "-s", "SERIAL-1", "shell", "pm", "list", "packages", "--user", "10", "-s", "-u"
        ])
    );
    assert_eq!(
        user_uninstall_argv("SERIAL-1", 0, "com.example.app"),
        argv(&[
            "-s",
            "SERIAL-1",
            "shell",
            "pm",
            "uninstall",
            "--user",
            "0",
            "com.example.app"
        ])
    );
    assert_eq!(
        system_debloat_argv("SERIAL-1", 7, "com.miui.notes"),
        argv(&[
            "-s",
            "SERIAL-1",
            "shell",
            "pm",
            "uninstall",
            "--user",
            "7",
            "com.miui.notes"
        ])
    );
    assert_eq!(
        restore_argv("SERIAL-1", 0, "com.miui.notes"),
        argv(&[
            "-s",
            "SERIAL-1",
            "shell",
            "cmd",
            "package",
            "install-existing",
            "--user",
            "0",
            "com.miui.notes"
        ])
    );
}

#[test]
fn apps_parse_package_list_handles_sample_output_blank_lines_and_crlf() {
    let output = "package:com.example.zeta\r\n\npackage:com.example.alpha\r\npackage:com.example.zeta\n   \n";
    assert_eq!(
        parse_package_list(output).unwrap(),
        vec!["com.example.alpha", "com.example.zeta"]
    );
    assert_eq!(parse_package_list("").unwrap(), Vec::<String>::new());
}

#[test]
fn apps_parse_package_list_accepts_single_segment_and_uppercase_names() {
    assert_eq!(
        parse_package_list("package:android\npackage:com.miui.systemAdSolution\n").unwrap(),
        vec!["android", "com.miui.systemAdSolution"]
    );
}

#[test]
fn apps_parse_package_list_rejects_malformed_or_empty_names() {
    for malformed in [
        "not-a-package\n",
        "package:com.example.alpha\nWarning: linker: something\n",
        "package:\n",
        "package:   \n",
        " package:com.example.alpha\n",
        "package:com.foo; reboot\n",
        "package:com.foo bar\n",
        "package:com.foo\tbar\n",
        "package:-com.foo\n",
        "package:com..foo\n",
        "package:.com.foo\n",
        "package:com.foo.\n",
        "package:com.foo;rm -rf /\n",
    ] {
        match parse_package_list(malformed).unwrap_err() {
            AdbError::Parse { what, output } => {
                assert!(!what.is_empty());
                assert_eq!(output, malformed);
            }
            other => panic!("expected Parse error, got {other:?}"),
        }
    }
}

#[test]
fn apps_fetch_inventory_uses_exact_commands_and_diffs_restorable() {
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success(
            "package:com.user.b\r\npackage:com.user.a\n",
        )),
        Ok(CommandOutput::success(
            "package:com.sys.keep\npackage:com.sys.core\n",
        )),
        Ok(CommandOutput::success(
            "package:com.sys.core\npackage:com.sys.keep\npackage:com.sys.removed.b\npackage:com.sys.removed.a\n",
        )),
    ]);
    let inventory = fetch_inventory(&fake, "PHONE-SERIAL", 10).unwrap();
    assert_eq!(inventory.user_apps, vec!["com.user.a", "com.user.b"]);
    assert_eq!(inventory.system_apps, vec!["com.sys.core", "com.sys.keep"]);
    assert_eq!(
        inventory.restorable,
        vec!["com.sys.removed.a", "com.sys.removed.b"]
    );
    assert_eq!(inventory.total_count(), 6);
    assert!(!inventory.is_empty());
    assert!(inventory.contains_user_app("com.user.a"));
    assert!(inventory.contains_active_system("com.sys.core"));
    assert!(inventory.contains_restorable("com.sys.removed.a"));
    assert!(!inventory.contains_active_system("com.sys.removed.a"));
    assert_eq!(
        fake.recorded_calls(),
        vec![
            argv(&[
                "-s",
                "PHONE-SERIAL",
                "shell",
                "pm",
                "list",
                "packages",
                "--user",
                "10",
                "-3"
            ]),
            argv(&[
                "-s",
                "PHONE-SERIAL",
                "shell",
                "pm",
                "list",
                "packages",
                "--user",
                "10",
                "-s"
            ]),
            argv(&[
                "-s",
                "PHONE-SERIAL",
                "shell",
                "pm",
                "list",
                "packages",
                "--user",
                "10",
                "-s",
                "-u"
            ]),
        ]
    );
}

#[test]
fn apps_fetch_inventory_propagates_command_failure_and_disconnect() {
    let failing = FakeAdb::with_responses([
        Ok(CommandOutput::success("package:com.user.a\n")),
        Ok(CommandOutput::failure(1, "error: closed\n")),
    ]);
    match fetch_inventory(&failing, "SER-A", 0).unwrap_err() {
        AdbError::CommandFailed {
            command,
            exit,
            stderr,
        } => {
            assert_eq!(command, "-s SER-A shell pm list packages --user 0 -s");
            assert_eq!(exit, 1);
            assert_eq!(stderr, "error: closed\n");
        }
        other => panic!("expected CommandFailed, got {other:?}"),
    }
    assert_eq!(failing.recorded_calls().len(), 2);

    let disconnected = FakeAdb::with_responses([Ok(CommandOutput::failure(
        1,
        "adb: error: device 'SER-B' not found\n",
    ))]);
    assert_eq!(
        fetch_inventory(&disconnected, "SER-B", 0).unwrap_err(),
        AdbError::Disconnected {
            serial: "SER-B".to_string()
        }
    );
    assert_eq!(disconnected.recorded_calls().len(), 1);

    let timeout = AdbError::Timeout {
        command: "-s SER-C shell pm list packages --user 0 -3".to_string(),
        timeout: std::time::Duration::from_secs(5),
    };
    let timed_out = FakeAdb::with_responses([Err(timeout.clone())]);
    assert_eq!(
        fetch_inventory(&timed_out, "SER-C", 0).unwrap_err(),
        timeout
    );
}

#[test]
fn apps_fetch_inventory_reports_malformed_listing_as_parse_error() {
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success("package:com.user.a\n")),
        Ok(CommandOutput::success("package:com.sys.core\n")),
        Ok(CommandOutput::success(
            "package:com.sys.core\nWARNING: linker: libfoo.so\n",
        )),
    ]);
    match fetch_inventory(&fake, "SER", 0).unwrap_err() {
        AdbError::Parse { output, .. } => {
            assert!(output.contains("WARNING: linker: libfoo.so"));
        }
        other => panic!("expected Parse error, got {other:?}"),
    }
}

#[test]
fn apps_filter_combines_query_and_type_with_case_folding_and_counts() {
    let inventory = sample_inventory();

    let system_google = filter_apps(&inventory, &AppFilter::new("GOOGLE", TypeFilter::System));
    match &system_google {
        FilterResult::Matches {
            apps,
            total_inventory,
        } => {
            assert_eq!(*total_inventory, 7);
            assert_eq!(apps.len(), 2);
            assert_eq!(apps[0].package, "com.google.android.gm");
            assert_eq!(apps[0].kind, AppKind::System);
            assert_eq!(apps[1].package, "com.google.android.youtube");
            assert_eq!(apps[1].kind, AppKind::System);
        }
        other => panic!("expected Matches, got {other:?}"),
    }
    assert_eq!(system_google.matched_count(), 2);
    assert_eq!(system_google.total_inventory(), 7);
    assert!(!system_google.is_empty_inventory());

    let all_google = filter_apps(&inventory, &AppFilter::new("google", TypeFilter::All));
    assert_eq!(all_google.matched_count(), 4);
    assert_eq!(all_google.total_inventory(), 7);

    let user_google = filter_apps(&inventory, &AppFilter::new("gOoGlE", TypeFilter::User));
    assert_eq!(user_google.matched_count(), 1);
    assert_eq!(user_google.apps()[0].kind, AppKind::User);

    let restorable_google = filter_apps(
        &inventory,
        &AppFilter::new("google", TypeFilter::Restorable),
    );
    assert_eq!(restorable_google.matched_count(), 1);
    assert_eq!(
        restorable_google.apps()[0].package,
        "com.google.android.apps.maps"
    );

    let all_system = filter_apps(&inventory, &AppFilter::new("", TypeFilter::System));
    assert_eq!(all_system.matched_count(), 3);

    let miui_restorable = filter_apps(&inventory, &AppFilter::new("MIUI", TypeFilter::Restorable));
    assert_eq!(miui_restorable.matched_count(), 1);
    assert_eq!(miui_restorable.apps()[0].package, "com.miui.video");

    let mixed_case_inventory = AppInventory {
        user_apps: vec!["com.Example.ChromeApp".to_string()],
        system_apps: vec![],
        restorable: vec![],
    };
    let folded = filter_apps(
        &mixed_case_inventory,
        &AppFilter::new("chromeapp", TypeFilter::All),
    );
    assert_eq!(folded.matched_count(), 1);
    assert_eq!(folded.apps()[0].package, "com.Example.ChromeApp");
}

#[test]
fn apps_filter_distinguishes_no_matches_from_empty_inventory() {
    let inventory = sample_inventory();

    let no_matches = filter_apps(
        &inventory,
        &AppFilter::new("definitely-not-installed", TypeFilter::All),
    );
    assert_eq!(no_matches, FilterResult::NoMatches { total_inventory: 7 });
    assert_eq!(no_matches.matched_count(), 0);
    assert_eq!(no_matches.total_inventory(), 7);
    assert!(!no_matches.is_empty_inventory());
    assert!(no_matches.apps().is_empty());

    let user_only_miui = filter_apps(&inventory, &AppFilter::new("miui", TypeFilter::User));
    assert_eq!(
        user_only_miui,
        FilterResult::NoMatches { total_inventory: 7 }
    );

    let empty_inventory = AppInventory::default();
    assert!(empty_inventory.is_empty());
    let empty_result = filter_apps(&empty_inventory, &AppFilter::new("chrome", TypeFilter::All));
    assert_eq!(empty_result, FilterResult::EmptyInventory);
    assert_eq!(empty_result.matched_count(), 0);
    assert_eq!(empty_result.total_inventory(), 0);
    assert!(empty_result.is_empty_inventory());
    assert!(empty_result.apps().is_empty());

    let empty_with_empty_query = filter_apps(
        &empty_inventory,
        &AppFilter::new("", TypeFilter::Restorable),
    );
    assert_eq!(empty_with_empty_query, FilterResult::EmptyInventory);
}

#[test]
fn apps_type_filter_cycles_and_labels() {
    assert_eq!(TypeFilter::default(), TypeFilter::All);
    assert_eq!(TypeFilter::All.next(), TypeFilter::User);
    assert_eq!(TypeFilter::User.next(), TypeFilter::System);
    assert_eq!(TypeFilter::System.next(), TypeFilter::Restorable);
    assert_eq!(TypeFilter::Restorable.next(), TypeFilter::All);
    assert_eq!(TypeFilter::All.label(), "all");
    assert_eq!(TypeFilter::User.label(), "user");
    assert_eq!(TypeFilter::System.label(), "system");
    assert_eq!(TypeFilter::Restorable.label(), "restorable");
    assert_eq!(AppKind::User.label(), "user");
    assert_eq!(AppKind::System.label(), "system");
    assert_eq!(AppKind::Restorable.label(), "restorable");
}

#[test]
fn apps_uninstall_user_app_runs_exact_command_on_selected_serial() {
    let inventory = sample_inventory();
    let fake = FakeAdb::with_responses([Ok(CommandOutput::success("Success\n"))]);
    uninstall_user_app(&fake, "DEV-42", 12, &inventory, "org.chat.app").unwrap();
    assert_eq!(
        fake.recorded_calls(),
        vec![argv(&[
            "-s",
            "DEV-42",
            "shell",
            "pm",
            "uninstall",
            "--user",
            "12",
            "org.chat.app"
        ])]
    );
}

#[test]
fn apps_debloat_system_app_runs_exact_per_user_command() {
    let inventory = sample_inventory();
    let fake = FakeAdb::with_responses([Ok(CommandOutput::success("Success\n"))]);
    debloat_system_app(&fake, "DEV-42", 0, &inventory, "com.miui.notes").unwrap();
    assert_eq!(
        fake.recorded_calls(),
        vec![argv(&[
            "-s",
            "DEV-42",
            "shell",
            "pm",
            "uninstall",
            "--user",
            "0",
            "com.miui.notes"
        ])]
    );
}

#[test]
fn apps_restore_system_app_runs_exact_install_existing_command() {
    let inventory = sample_inventory();
    let fake = FakeAdb::with_responses([Ok(CommandOutput::success("Success\n"))]);
    restore_system_app(&fake, "DEV-42", 3, &inventory, "com.miui.video").unwrap();
    assert_eq!(
        fake.recorded_calls(),
        vec![argv(&[
            "-s",
            "DEV-42",
            "shell",
            "cmd",
            "package",
            "install-existing",
            "--user",
            "3",
            "com.miui.video"
        ])]
    );
}

#[test]
fn apps_mutations_reject_wrong_app_kind_without_running_command() {
    let inventory = sample_inventory();
    let fake = FakeAdb::new();

    let err = uninstall_user_app(&fake, "DEV", 0, &inventory, "com.miui.notes").unwrap_err();
    match err {
        AdbError::CommandFailed { stderr, .. } => {
            assert!(stderr.contains("com.miui.notes"));
            assert!(stderr.contains("not an active user app"));
        }
        other => panic!("expected CommandFailed refusal, got {other:?}"),
    }

    let err = debloat_system_app(&fake, "DEV", 0, &inventory, "org.chat.app").unwrap_err();
    match err {
        AdbError::CommandFailed { stderr, .. } => {
            assert!(stderr.contains("org.chat.app"));
            assert!(stderr.contains("not an active system app"));
        }
        other => panic!("expected CommandFailed refusal, got {other:?}"),
    }

    let err = debloat_system_app(&fake, "DEV", 0, &inventory, "com.miui.video").unwrap_err();
    assert!(matches!(err, AdbError::CommandFailed { .. }));

    let err = restore_system_app(&fake, "DEV", 0, &inventory, "com.miui.notes").unwrap_err();
    match err {
        AdbError::CommandFailed { stderr, .. } => {
            assert!(stderr.contains("com.miui.notes"));
            assert!(stderr.contains("not a restorable system app"));
        }
        other => panic!("expected CommandFailed refusal, got {other:?}"),
    }

    assert!(fake.recorded_calls().is_empty());
}

#[test]
fn apps_mutation_result_detects_case_insensitive_line_markers_without_package_false_positives() {
    let command = argv(&[
        "-s",
        "DEV",
        "shell",
        "pm",
        "uninstall",
        "--user",
        "0",
        "com.example.app",
    ]);
    for output in [
        "Success\n",
        "Package com.error.foo installed for user: 0\n",
        "Package com.failure.foo installed for user: 0\n",
        "Package com.exception.foo installed for user: 0\n",
    ] {
        assert_eq!(
            ensure_mutation_success(&command, "DEV", &CommandOutput::success(output)),
            Ok(()),
            "success output {output:?} was misclassified as failure"
        );
    }

    for output in [
        "Error: permission denied\n",
        "Exception occurred while executing 'uninstall':\n",
        "lowercase failure [DELETE_FAILED_INTERNAL_ERROR]\n",
        "cmd: Failure calling service package: Failed transaction\n",
        "java.lang.SecurityException: denied\n",
        "java.lang.IllegalStateException: blocked\n",
    ] {
        match ensure_mutation_success(&command, "DEV", &CommandOutput::success(output)).unwrap_err()
        {
            AdbError::CommandFailed { stderr, .. } => {
                assert!(!stderr.is_empty());
                assert!(stderr.contains(output.trim()));
            }
            other => panic!("expected CommandFailed for {output:?}, got {other:?}"),
        }
    }
}

#[test]
fn apps_mutation_result_accepts_clean_success_outputs() {
    let command = argv(&[
        "-s",
        "DEV",
        "shell",
        "pm",
        "uninstall",
        "--user",
        "0",
        "com.example.app",
    ]);
    assert_eq!(
        ensure_mutation_success(&command, "DEV", &CommandOutput::success("Success\n")),
        Ok(())
    );
    assert_eq!(
        ensure_mutation_success(&command, "DEV", &CommandOutput::success("")),
        Ok(())
    );
    assert_eq!(
        ensure_mutation_success(
            &command,
            "DEV",
            &CommandOutput {
                exit_code: 0,
                stdout: "Success\n".to_string(),
                stderr: "".to_string(),
            }
        ),
        Ok(())
    );
}

#[test]
fn apps_mutation_result_maps_printed_failure_and_delete_failed_to_command_failed() {
    let command = argv(&[
        "-s",
        "DEV",
        "shell",
        "pm",
        "uninstall",
        "--user",
        "0",
        "com.example.app",
    ]);
    let expected_command = "-s DEV shell pm uninstall --user 0 com.example.app";

    for (output, expected_exit, expected_message) in [
        (
            CommandOutput {
                exit_code: 0,
                stdout: "Failure [DELETE_FAILED_INTERNAL_ERROR]\n".to_string(),
                stderr: String::new(),
            },
            0,
            "DELETE_FAILED_INTERNAL_ERROR",
        ),
        (
            CommandOutput {
                exit_code: 0,
                stdout: "Failure [DELETE_FAILED_DEVICE_POLICY_MANAGER]\n".to_string(),
                stderr: String::new(),
            },
            0,
            "DELETE_FAILED_DEVICE_POLICY_MANAGER",
        ),
        (
            CommandOutput {
                exit_code: 1,
                stdout: "Failure [DELETE_FAILED_OWNER_BLOCKED]\n".to_string(),
                stderr: String::new(),
            },
            1,
            "DELETE_FAILED_OWNER_BLOCKED",
        ),
        (
            CommandOutput {
                exit_code: 1,
                stdout: String::new(),
                stderr: "Failure [DELETE_FAILED_USER_RESTRICTED]\n".to_string(),
            },
            1,
            "DELETE_FAILED_USER_RESTRICTED",
        ),
        (
            CommandOutput {
                exit_code: 1,
                stdout: String::new(),
                stderr: "Exception occurred while executing 'uninstall':\njava.lang.IllegalStateException: blocked\n"
                    .to_string(),
            },
            1,
            "Exception occurred while executing 'uninstall'",
        ),
        (
            CommandOutput {
                exit_code: 2,
                stdout: "Failure [DELETE_FAILED_ABORTED]\n".to_string(),
                stderr: "device said no\n".to_string(),
            },
            2,
            "device said no",
        ),
    ] {
        match ensure_mutation_success(&command, "DEV", &output).unwrap_err() {
            AdbError::CommandFailed {
                command: actual_command,
                exit,
                stderr,
            } => {
                assert_eq!(actual_command, expected_command);
                assert_eq!(exit, expected_exit);
                assert!(
                    stderr.contains(expected_message),
                    "message {stderr:?} did not contain {expected_message:?}"
                );
            }
            other => panic!("expected CommandFailed, got {other:?}"),
        }
    }
}

#[test]
fn apps_mutation_result_maps_disconnect_and_plain_nonzero_exit() {
    let command = argv(&[
        "-s",
        "DEV",
        "shell",
        "pm",
        "uninstall",
        "--user",
        "0",
        "pkg",
    ]);

    let disconnect = CommandOutput::failure(1, "error: device offline\n");
    assert_eq!(
        ensure_mutation_success(&command, "DEV", &disconnect).unwrap_err(),
        AdbError::Disconnected {
            serial: "DEV".to_string()
        }
    );

    let missing = CommandOutput::failure(1, "adb: error: device 'DEV' not found\n");
    assert_eq!(
        ensure_mutation_success(&command, "DEV", &missing).unwrap_err(),
        AdbError::Disconnected {
            serial: "DEV".to_string()
        }
    );

    let nonzero = CommandOutput::failure(5, "generic failure text\n");
    match ensure_mutation_success(&command, "DEV", &nonzero).unwrap_err() {
        AdbError::CommandFailed {
            command: actual,
            exit,
            stderr,
        } => {
            assert_eq!(actual, "-s DEV shell pm uninstall --user 0 pkg");
            assert_eq!(exit, 5);
            assert_eq!(stderr, "generic failure text");
        }
        other => panic!("expected CommandFailed, got {other:?}"),
    }
}

#[test]
fn apps_mutations_surface_fake_device_failures_and_disconnect() {
    let inventory = sample_inventory();

    let fake = FakeAdb::with_responses([Ok(CommandOutput {
        exit_code: 0,
        stdout: "Failure [DELETE_FAILED_INTERNAL_ERROR]\n".to_string(),
        stderr: String::new(),
    })]);
    match debloat_system_app(&fake, "DEV-A", 0, &inventory, "com.miui.notes").unwrap_err() {
        AdbError::CommandFailed {
            command,
            exit,
            stderr,
        } => {
            assert_eq!(
                command,
                "-s DEV-A shell pm uninstall --user 0 com.miui.notes"
            );
            assert_eq!(exit, 0);
            assert!(stderr.contains("DELETE_FAILED_INTERNAL_ERROR"));
        }
        other => panic!("expected CommandFailed, got {other:?}"),
    }
    assert_eq!(fake.recorded_calls().len(), 1);

    let restore_fake = FakeAdb::with_responses([Ok(CommandOutput::failure(
        1,
        "Failure [DELETE_FAILED_INTERNAL_ERROR]\n",
    ))]);
    match restore_system_app(&restore_fake, "DEV-B", 3, &inventory, "com.miui.video").unwrap_err() {
        AdbError::CommandFailed { stderr, .. } => {
            assert!(stderr.contains("DELETE_FAILED_INTERNAL_ERROR"));
        }
        other => panic!("expected CommandFailed, got {other:?}"),
    }
    assert_eq!(
        restore_fake.recorded_calls(),
        vec![argv(&[
            "-s",
            "DEV-B",
            "shell",
            "cmd",
            "package",
            "install-existing",
            "--user",
            "3",
            "com.miui.video"
        ])]
    );

    let uninstall_fake = FakeAdb::with_responses([Ok(CommandOutput::failure(
        1,
        "adb: error: device 'DEV-C' not found\n",
    ))]);
    assert_eq!(
        uninstall_user_app(&uninstall_fake, "DEV-C", 0, &inventory, "org.chat.app").unwrap_err(),
        AdbError::Disconnected {
            serial: "DEV-C".to_string()
        }
    );
}

#[test]
fn apps_debloat_package_is_reusable_for_curated_miui_packages() {
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success("Success\n")),
        Ok(CommandOutput {
            exit_code: 0,
            stdout: "Failure [DELETE_FAILED_INTERNAL_ERROR]\n".to_string(),
            stderr: String::new(),
        }),
    ]);
    debloat_package(&fake, "MIUI-1", 0, "com.xiaomi.mipicks").unwrap();
    match debloat_package(&fake, "MIUI-1", 0, "com.miui.hybrid").unwrap_err() {
        AdbError::CommandFailed { stderr, .. } => {
            assert!(stderr.contains("DELETE_FAILED_INTERNAL_ERROR"));
        }
        other => panic!("expected CommandFailed, got {other:?}"),
    }
    assert_eq!(
        fake.recorded_calls(),
        vec![
            argv(&[
                "-s",
                "MIUI-1",
                "shell",
                "pm",
                "uninstall",
                "--user",
                "0",
                "com.xiaomi.mipicks"
            ]),
            argv(&[
                "-s",
                "MIUI-1",
                "shell",
                "pm",
                "uninstall",
                "--user",
                "0",
                "com.miui.hybrid"
            ]),
        ]
    );
}
