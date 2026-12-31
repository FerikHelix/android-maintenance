//! ADB command layer: executable discovery, process execution, and typed errors.

use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Timeout for read-only and quick ADB commands.
pub const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// Timeout for mutating ADB commands.
pub const MUTATION_TIMEOUT: Duration = Duration::from_secs(30);

/// Result of a completed ADB invocation. A non-zero `exit_code` is still a
/// completed command, not an execution error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutput {
    /// A successful command output with the given stdout and empty stderr.
    pub fn success(stdout: impl Into<String>) -> Self {
        Self {
            exit_code: 0,
            stdout: stdout.into(),
            stderr: String::new(),
        }
    }

    /// A failed command output with the given exit code and stderr.
    pub fn failure(exit_code: i32, stderr: impl Into<String>) -> Self {
        Self {
            exit_code,
            stdout: String::new(),
            stderr: stderr.into(),
        }
    }

    /// Whether the command exited with status 0.
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }

    /// Classify stderr as a device disconnect for the given serial.
    pub fn disconnect_error(&self, serial: &str) -> Option<AdbError> {
        if is_disconnect_stderr(&self.stderr) {
            Some(AdbError::Disconnected {
                serial: serial.to_string(),
            })
        } else {
            None
        }
    }

    /// Verify a successful exit. Disconnect stderr takes precedence over a
    /// generic command failure so the UI can route back to the device picker.
    pub fn ensure_success(&self, argv: &[String], serial: &str) -> Result<(), AdbError> {
        if self.is_success() {
            return Ok(());
        }
        if let Some(err) = self.disconnect_error(serial) {
            return Err(err);
        }
        Err(AdbError::CommandFailed {
            command: format_argv(argv),
            exit: self.exit_code,
            stderr: self.stderr.clone(),
        })
    }
}

/// Typed ADB errors shared by the command layer and domain modules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdbError {
    /// No usable `adb` executable could be found or started.
    AdbMissing(String),
    /// The command exceeded its timeout and the child was killed.
    Timeout { command: String, timeout: Duration },
    /// The command exited non-zero without a disconnect signature.
    CommandFailed {
        command: String,
        exit: i32,
        stderr: String,
    },
    /// Device output could not be parsed.
    Parse { what: String, output: String },
    /// The selected device disappeared, went offline, or no devices exist.
    Disconnected { serial: String },
}

impl fmt::Display for AdbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AdbError::AdbMissing(message) => write!(f, "{message}"),
            AdbError::Timeout { command, timeout } => write!(
                f,
                "adb command timed out after {}s: {command}",
                timeout.as_secs_f32()
            ),
            AdbError::CommandFailed {
                command,
                exit,
                stderr,
            } => {
                let detail = stderr.trim();
                if detail.is_empty() {
                    write!(f, "adb command `{command}` failed with exit code {exit}")
                } else {
                    write!(
                        f,
                        "adb command `{command}` failed with exit code {exit}: {detail}"
                    )
                }
            }
            AdbError::Parse { what, output } => {
                write!(f, "failed to parse {what}: {output}")
            }
            AdbError::Disconnected { serial } => {
                write!(f, "device {serial} disconnected")
            }
        }
    }
}

impl std::error::Error for AdbError {}

/// Format an argument vector for error messages.
pub fn format_argv(argv: &[String]) -> String {
    argv.join(" ")
}

/// Returns true when stderr indicates the device is gone/offline or no
/// devices are available.
pub fn is_disconnect_stderr(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("no devices/emulators found") || lower.contains("device offline") {
        return true;
    }
    lower.lines().any(line_has_device_not_found)
}

fn line_has_device_not_found(line: &str) -> bool {
    const DEVICE: &str = "device";
    let bytes = line.as_bytes();
    let mut search_from = 0;
    while let Some(offset) = line[search_from..].find(DEVICE) {
        let start = search_from + offset;
        let end = start + DEVICE.len();
        let boundary_before =
            start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
        let after = &line[end..];
        let boundary_after =
            after.starts_with(' ') || after.starts_with('\t') || after.starts_with('\'');
        if boundary_before && boundary_after {
            let rest = after.trim_start();
            let rest = if let Some(quoted) = rest.strip_prefix('\'') {
                match quoted.find('\'') {
                    Some(close) => &quoted[close + 1..],
                    None => "",
                }
            } else {
                rest
            };
            let trimmed = rest.trim();
            if trimmed.starts_with("not found") || trimmed.ends_with(" not found") {
                return true;
            }
        }
        search_from = end;
    }
    false
}

/// Executes an argument vector against ADB.
pub trait AdbRunner: Send + Sync {
    fn run(&self, argv: &[String], timeout: Duration) -> Result<CommandOutput, AdbError>;
}

/// Runs the resolved `adb` executable directly, without adding implicit flags.
#[derive(Debug, Clone)]
pub struct StdAdbRunner {
    adb_path: PathBuf,
}

impl StdAdbRunner {
    pub fn new(adb_path: impl Into<PathBuf>) -> Self {
        Self {
            adb_path: adb_path.into(),
        }
    }

    pub fn adb_path(&self) -> &Path {
        &self.adb_path
    }
}

impl AdbRunner for StdAdbRunner {
    fn run(&self, argv: &[String], timeout: Duration) -> Result<CommandOutput, AdbError> {
        let mut child = Command::new(&self.adb_path)
            .args(argv)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| {
                AdbError::AdbMissing(format!(
                    "Unable to execute adb at {}: {err}. Install Android SDK platform-tools or point the ADB environment variable at a valid adb executable.",
                    self.adb_path.display()
                ))
            })?;

        let mut stdout_pipe = child.stdout.take().expect("stdout piped");
        let mut stderr_pipe = child.stderr.take().expect("stderr piped");

        let stdout_handle = thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout_pipe.read_to_end(&mut buf);
            buf
        });
        let stderr_handle = thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stderr_pipe.read_to_end(&mut buf);
            buf
        });

        let deadline = Instant::now() + timeout;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let stdout = stdout_handle.join().unwrap_or_default();
                    let stderr = stderr_handle.join().unwrap_or_default();
                    return Ok(CommandOutput {
                        exit_code: status.code().unwrap_or(-1),
                        stdout: String::from_utf8_lossy(&stdout).into_owned(),
                        stderr: String::from_utf8_lossy(&stderr).into_owned(),
                    });
                }
                Ok(None) => {
                    let now = Instant::now();
                    if now >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        // Do not join reader threads here: a killed child may have
                        // descendants keeping the pipes open.
                        drop(stdout_handle);
                        drop(stderr_handle);
                        return Err(AdbError::Timeout {
                            command: format_argv(argv),
                            timeout,
                        });
                    }
                    let remaining = deadline - now;
                    thread::sleep(remaining.min(Duration::from_millis(10)));
                }
                Err(err) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(AdbError::AdbMissing(format!(
                        "Failed while waiting for adb at {}: {err}. Check Android SDK platform-tools.",
                        self.adb_path.display()
                    )));
                }
            }
        }
    }
}

/// Locate and validate an `adb` executable using the real process environment.
///
/// Lookup order: `ADB` env var, `adb` on `PATH`, `$ANDROID_HOME/platform-tools/adb`,
/// `$ANDROID_SDK_ROOT/platform-tools/adb`, `$HOME/Android/Sdk/platform-tools/adb`.
/// Each candidate must be executable and pass `adb version`.
pub fn resolve_adb() -> Result<PathBuf, AdbError> {
    let get_env = |name: &str| std::env::var(name).ok();
    resolve_adb_with(&get_env, &is_executable_file, &validate_adb_executable)
}

const PLATFORM_TOOLS_HINT: &str = "Android SDK platform-tools is required: install it, ensure `adb` is on PATH, set the ADB environment variable to the adb executable, or install platform-tools under $ANDROID_HOME/platform-tools (for example ~/Android/Sdk/platform-tools/adb).";

fn resolve_adb_with(
    get_env: &dyn Fn(&str) -> Option<String>,
    is_executable: &dyn Fn(&Path) -> bool,
    validate: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<PathBuf, AdbError> {
    let candidates = discover_candidates(get_env, is_executable);
    if candidates.is_empty() {
        return Err(AdbError::AdbMissing(format!(
            "adb not found. {PLATFORM_TOOLS_HINT}"
        )));
    }
    let mut failures = Vec::new();
    for candidate in &candidates {
        match validate(candidate) {
            Ok(()) => return Ok(candidate.clone()),
            Err(reason) => failures.push(format!("{} ({reason})", candidate.display())),
        }
    }
    Err(AdbError::AdbMissing(format!(
        "adb executable could not be run ({}). {PLATFORM_TOOLS_HINT}",
        failures.join("; ")
    )))
}

fn discover_candidates(
    get_env: &dyn Fn(&str) -> Option<String>,
    is_executable: &dyn Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let mut push = |path: PathBuf| {
        if !candidates.contains(&path) && is_executable(&path) {
            candidates.push(path);
        }
    };

    if let Some(adb) = get_env("ADB").filter(|value| !value.trim().is_empty()) {
        push(PathBuf::from(adb));
    }
    if let Some(path_var) = get_env("PATH").filter(|value| !value.trim().is_empty()) {
        for dir in std::env::split_paths(&path_var) {
            if !dir.as_os_str().is_empty() {
                push(dir.join("adb"));
            }
        }
    }
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(root) = get_env(var).filter(|value| !value.trim().is_empty()) {
            push(PathBuf::from(root).join("platform-tools").join("adb"));
        }
    }
    if let Some(home) = get_env("HOME").filter(|value| !value.trim().is_empty()) {
        push(
            PathBuf::from(home)
                .join("Android")
                .join("Sdk")
                .join("platform-tools")
                .join("adb"),
        );
    }
    candidates
}

fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::metadata(path) {
        Ok(meta) => meta.is_file() && (meta.permissions().mode() & 0o111 != 0),
        Err(_) => false,
    }
}

fn validate_adb_executable(path: &Path) -> Result<(), String> {
    let runner = StdAdbRunner::new(path);
    let argv = vec!["version".to_string()];
    match runner.run(&argv, READ_TIMEOUT) {
        Ok(output) if output.exit_code == 0 => Ok(()),
        Ok(output) => Err(format!(
            "`adb version` exited with code {}: {}",
            output.exit_code,
            output.stderr.trim()
        )),
        Err(err) => Err(err.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn env_map(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |key| map.get(key).cloned()
    }

    fn always_executable(_path: &Path) -> bool {
        true
    }

    #[test]
    fn adb_env_var_is_first_candidate() {
        let env = env_map(&[
            ("ADB", "/custom/adb"),
            ("PATH", "/usr/bin:/bin"),
            ("ANDROID_HOME", "/sdk"),
            ("ANDROID_SDK_ROOT", "/sdk-root"),
            ("HOME", "/home/user"),
        ]);
        let candidates = discover_candidates(&env, &always_executable);
        assert_eq!(candidates[0], PathBuf::from("/custom/adb"));
        assert_eq!(candidates[1], PathBuf::from("/usr/bin/adb"));
        assert_eq!(candidates[2], PathBuf::from("/bin/adb"));
        assert_eq!(candidates[3], PathBuf::from("/sdk/platform-tools/adb"));
        assert_eq!(candidates[4], PathBuf::from("/sdk-root/platform-tools/adb"));
        assert_eq!(
            candidates[5],
            PathBuf::from("/home/user/Android/Sdk/platform-tools/adb")
        );
    }

    #[test]
    fn adb_env_executable_wins_over_valid_path_adb() {
        let env = env_map(&[("ADB", "/custom/adb"), ("PATH", "/usr/bin")]);
        let is_exec = |p: &Path| p == Path::new("/custom/adb") || p == Path::new("/usr/bin/adb");
        let resolved = resolve_adb_with(&env, &is_exec, &|_| Ok(())).unwrap();
        assert_eq!(resolved, PathBuf::from("/custom/adb"));
    }

    #[test]
    fn disconnect_stderr_only_matches_adb_disconnect_phrases() {
        assert!(is_disconnect_stderr("adb: error: device 'ABC' not found\n"));
        assert!(is_disconnect_stderr("error: device 'ABC' not found"));
        assert!(is_disconnect_stderr("error: device offline"));
        assert!(is_disconnect_stderr("adb: no devices/emulators found"));
        assert!(is_disconnect_stderr(
            "error: device emulator-5554 not found"
        ));

        assert!(!is_disconnect_stderr(
            "Failure [Package com.device.foo not found]\n"
        ));
        assert!(!is_disconnect_stderr(
            "Failure [DELETE_FAILED_INTERNAL_ERROR]"
        ));
        assert!(!is_disconnect_stderr("Package com.device.not found"));
        assert!(!is_disconnect_stderr("device still connected"));
    }

    #[test]
    fn finds_adb_on_path() {
        let env = env_map(&[("PATH", "/usr/local/bin:/usr/bin")]);
        let is_exec = |p: &Path| p == Path::new("/usr/bin/adb");
        let resolved = resolve_adb_with(&env, &is_exec, &|_| Ok(())).unwrap();
        assert_eq!(resolved, PathBuf::from("/usr/bin/adb"));
    }

    #[test]
    fn finds_adb_from_android_home() {
        let env = env_map(&[("ANDROID_HOME", "/opt/android-sdk")]);
        let resolved = resolve_adb_with(&env, &always_executable, &|_| Ok(())).unwrap();
        assert_eq!(
            resolved,
            PathBuf::from("/opt/android-sdk/platform-tools/adb")
        );
    }

    #[test]
    fn finds_adb_from_android_sdk_root() {
        let env = env_map(&[("ANDROID_SDK_ROOT", "/opt/sdk-root")]);
        let resolved = resolve_adb_with(&env, &always_executable, &|_| Ok(())).unwrap();
        assert_eq!(resolved, PathBuf::from("/opt/sdk-root/platform-tools/adb"));
    }

    #[test]
    fn finds_adb_from_home_android_sdk() {
        let env = env_map(&[("HOME", "/home/alice")]);
        let resolved = resolve_adb_with(&env, &always_executable, &|_| Ok(())).unwrap();
        assert_eq!(
            resolved,
            PathBuf::from("/home/alice/Android/Sdk/platform-tools/adb")
        );
    }

    #[test]
    fn missing_adb_is_actionable() {
        let empty_env = env_map(&[]);
        let err = resolve_adb_with(&empty_env, &always_executable, &|_| Ok(())).unwrap_err();
        let AdbError::AdbMissing(message) = err else {
            panic!("expected AdbMissing");
        };
        assert!(message.contains("Android SDK platform-tools"));
        assert!(message.contains("ADB"));
        assert!(message.contains("PATH"));
    }

    #[test]
    fn skips_non_executable_and_invalid_candidates_in_order() {
        let env = env_map(&[
            ("ADB", "/bad/adb"),
            ("PATH", "/path-bin"),
            ("HOME", "/home/u"),
        ]);
        let is_exec = |p: &Path| p != Path::new("/bad/adb");
        let validate = |p: &Path| {
            if p == Path::new("/path-bin/adb") {
                Err("version failed".to_string())
            } else {
                Ok(())
            }
        };
        let resolved = resolve_adb_with(&env, &is_exec, &validate).unwrap();
        assert_eq!(
            resolved,
            PathBuf::from("/home/u/Android/Sdk/platform-tools/adb")
        );
    }

    #[test]
    fn invalid_adb_reports_platform_tools_error() {
        let env = env_map(&[("PATH", "/bin")]);
        let err = resolve_adb_with(&env, &always_executable, &|_| Err("not adb".to_string()))
            .unwrap_err();
        let AdbError::AdbMissing(message) = err else {
            panic!("expected AdbMissing");
        };
        assert!(message.contains("Android SDK platform-tools"));
        assert!(message.contains("/bin/adb"));
    }

    #[test]
    fn executable_check_uses_permission_bits() {
        use std::os::unix::fs::PermissionsExt;
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "adb-test-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("adb");
        std::fs::write(&exe, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!is_executable_file(&exe));
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(is_executable_file(&exe));
        assert!(!is_executable_file(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
