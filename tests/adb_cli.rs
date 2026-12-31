mod support;

use android_maintenance::adb::{
    AdbError, AdbRunner, CommandOutput, StdAdbRunner, is_disconnect_stderr,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};
use support::FakeAdb;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
/// Serializes tests that write and execute temporary adb scripts. Without
/// this, a child forked by one test can inherit another test's open script fd
/// and make the subsequent exec fail with ETXTBSY.
static SCRIPT_TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock_script_tests() -> MutexGuard<'static, ()> {
    SCRIPT_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "android-maintenance-{label}-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn write_fake_adb(dir: &TempDir) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.path().join("adb");
    let script = r#"#!/bin/sh
case "$1" in
  version)
    echo "Android Debug Bridge version 1.0.41"
    ;;
  fail)
    echo "partial stdout"
    echo "boom stderr" >&2
    exit 7
    ;;
  sleep)
    exec sleep 5
    ;;
  *)
    i=0
    for arg in "$@"; do
      printf 'arg[%d]=%s\n' "$i" "$arg"
      i=$((i+1))
    done
    ;;
esac
"#;
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn adb_cli_std_runner_passes_argv_and_captures_stdout() {
    let _guard = lock_script_tests();
    let dir = TempDir::new("argv");
    let adb = write_fake_adb(&dir);
    let runner = StdAdbRunner::new(&adb);
    assert_eq!(runner.adb_path(), adb.as_path());

    let args = argv(&["-s", "SERIAL 123", "shell", "echo hello world"]);
    let output = runner.run(&args, Duration::from_secs(2)).unwrap();
    assert_eq!(output.exit_code, 0);
    assert_eq!(output.stderr, "");
    assert!(output.stdout.contains("arg[0]=-s\n"));
    assert!(output.stdout.contains("arg[1]=SERIAL 123\n"));
    assert!(output.stdout.contains("arg[2]=shell\n"));
    assert!(output.stdout.contains("arg[3]=echo hello world\n"));

    let version = runner
        .run(&argv(&["version"]), Duration::from_secs(2))
        .unwrap();
    assert_eq!(version.exit_code, 0);
    assert!(version.stdout.contains("Android Debug Bridge version"));
}

#[test]
fn adb_cli_std_runner_captures_stderr_and_passes_nonzero_exit() {
    let _guard = lock_script_tests();
    let dir = TempDir::new("failure");
    let adb = write_fake_adb(&dir);
    let runner = StdAdbRunner::new(&adb);

    let output = runner
        .run(&argv(&["fail"]), Duration::from_secs(2))
        .unwrap();
    assert_eq!(
        output,
        CommandOutput {
            exit_code: 7,
            stdout: "partial stdout\n".to_string(),
            stderr: "boom stderr\n".to_string(),
        }
    );
    assert!(!output.is_success());
}

#[test]
fn adb_cli_std_runner_kills_child_on_timeout() {
    let _guard = lock_script_tests();
    let dir = TempDir::new("timeout");
    let adb = write_fake_adb(&dir);
    let runner = StdAdbRunner::new(&adb);

    let started = Instant::now();
    let err = runner
        .run(&argv(&["sleep"]), Duration::from_millis(150))
        .unwrap_err();
    let elapsed = started.elapsed();
    match err {
        AdbError::Timeout { command, timeout } => {
            assert_eq!(command, "sleep");
            assert_eq!(timeout, Duration::from_millis(150));
        }
        other => panic!("expected Timeout, got {other:?}"),
    }
    assert!(elapsed < Duration::from_secs(2), "timeout took {elapsed:?}");
}

#[test]
fn adb_cli_std_runner_missing_binary_is_missing_error() {
    let _guard = lock_script_tests();
    let dir = TempDir::new("missing");
    let missing = dir.path().join("does-not-exist-adb");
    let runner = StdAdbRunner::new(&missing);
    let err = runner
        .run(&argv(&["version"]), Duration::from_secs(2))
        .unwrap_err();
    match err {
        AdbError::AdbMissing(message) => {
            assert!(message.contains("platform-tools"));
            assert!(message.contains("adb"));
        }
        other => panic!("expected AdbMissing, got {other:?}"),
    }
}

#[test]
fn adb_cli_fake_adb_records_argv_and_pops_queued_responses() {
    let fake = FakeAdb::with_responses([
        Ok(CommandOutput::success("first\n")),
        Err(AdbError::Timeout {
            command: "slow".to_string(),
            timeout: Duration::from_secs(1),
        }),
        Ok(CommandOutput {
            exit_code: 3,
            stdout: "out".to_string(),
            stderr: "err".to_string(),
        }),
    ]);

    let first = fake
        .run(&argv(&["devices", "-l"]), Duration::from_secs(5))
        .unwrap();
    assert_eq!(first.stdout, "first\n");

    let second = fake
        .run(
            &argv(&["-s", "ABC", "shell", "true"]),
            Duration::from_secs(5),
        )
        .unwrap_err();
    assert_eq!(
        second,
        AdbError::Timeout {
            command: "slow".to_string(),
            timeout: Duration::from_secs(1),
        }
    );

    let third = fake.run(&argv(&["fail"]), Duration::from_secs(5)).unwrap();
    assert_eq!(third.exit_code, 3);
    assert_eq!(third.stderr, "err");

    assert_eq!(
        fake.recorded_calls(),
        vec![
            argv(&["devices", "-l"]),
            argv(&["-s", "ABC", "shell", "true"]),
            argv(&["fail"]),
        ]
    );

    fake.clear_calls();
    assert!(fake.recorded_calls().is_empty());
}

#[test]
fn adb_cli_fake_adb_handler_receives_argv() {
    let fake = FakeAdb::with_handler(|args| {
        if args.first().map(String::as_str) == Some("echo") {
            Ok(CommandOutput::success(format!("{}\n", args.join("|"))))
        } else {
            Ok(CommandOutput::failure(1, "unexpected"))
        }
    });
    let output = fake
        .run(&argv(&["echo", "a", "b"]), Duration::from_secs(5))
        .unwrap();
    assert_eq!(output.stdout, "echo|a|b\n");
    assert_eq!(fake.recorded_calls(), vec![argv(&["echo", "a", "b"])]);
}

#[test]
fn adb_cli_fake_adb_blocking_response_is_released() {
    assert_send_sync::<FakeAdb>();

    let fake = Arc::new(FakeAdb::new());
    fake.enqueue_ok("done\n");
    let handle = fake.block_next();

    let (tx, rx) = mpsc::channel();
    let worker_fake = Arc::clone(&fake);
    let worker = std::thread::spawn(move || {
        let result = worker_fake.run(
            &argv(&["-s", "ABC", "shell", "sleep"]),
            Duration::from_secs(5),
        );
        tx.send(result).unwrap();
    });

    assert!(handle.wait_until_called(Duration::from_secs(2)));
    assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    assert_eq!(
        fake.recorded_calls(),
        vec![argv(&["-s", "ABC", "shell", "sleep"])]
    );

    handle.release();
    let output = rx.recv_timeout(Duration::from_secs(2)).unwrap().unwrap();
    assert_eq!(output.stdout, "done\n");
    worker.join().unwrap();
}

#[test]
fn adb_cli_disconnected_stderr_is_classified() {
    let command = argv(&["-s", "ABC", "shell", "pm", "list", "packages"]);

    let not_found = CommandOutput::failure(1, "adb: error: device 'ABC' not found\n");
    assert!(is_disconnect_stderr(&not_found.stderr));
    assert_eq!(
        not_found.disconnect_error("ABC"),
        Some(AdbError::Disconnected {
            serial: "ABC".to_string()
        })
    );
    assert_eq!(
        not_found.ensure_success(&command, "ABC"),
        Err(AdbError::Disconnected {
            serial: "ABC".to_string()
        })
    );

    let no_devices = CommandOutput::failure(1, "adb: no devices/emulators found\n");
    assert_eq!(
        no_devices.ensure_success(&command, "ABC"),
        Err(AdbError::Disconnected {
            serial: "ABC".to_string()
        })
    );

    let offline = CommandOutput::failure(1, "error: device offline\n");
    assert_eq!(
        offline.ensure_success(&command, "ABC"),
        Err(AdbError::Disconnected {
            serial: "ABC".to_string()
        })
    );

    let generic = CommandOutput::failure(1, "Failure [DELETE_FAILED_INTERNAL_ERROR]\n");
    assert!(!is_disconnect_stderr(&generic.stderr));
    assert_eq!(generic.disconnect_error("ABC"), None);

    let package_not_found =
        CommandOutput::failure(1, "Failure [Package com.device.foo not found]\n");
    assert!(!is_disconnect_stderr(&package_not_found.stderr));
    assert_eq!(package_not_found.disconnect_error("ABC"), None);
    assert!(!is_disconnect_stderr(
        "Install failed: package com.device.foo not found\n"
    ));
    assert_eq!(
        generic.ensure_success(&command, "ABC"),
        Err(AdbError::CommandFailed {
            command: "-s ABC shell pm list packages".to_string(),
            exit: 1,
            stderr: "Failure [DELETE_FAILED_INTERNAL_ERROR]\n".to_string(),
        })
    );

    assert_eq!(
        Ok(()),
        CommandOutput::success("").ensure_success(&command, "ABC")
    );
}
