mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use android_maintenance::adb::{AdbError, AdbRunner, CommandOutput};
use android_maintenance::app::{
    App, ConfirmAction, ConfirmButton, Key, MainSection, Screen, StatusKind, TweakTarget,
};
use android_maintenance::apps::{AppKind, FilterResult, TypeFilter};
use android_maintenance::device::{EMPTY_DEVICES_TEXT, UNAUTHORIZED_GUIDANCE};
use android_maintenance::miui::{OptimizationValue, PresetCategory, PreviewState, RomKind};
use android_maintenance::optimize::{AnimationScale, Metric, TweakKind, TweakValue};
use support::FakeAdb;

const SERIAL: &str = "SER1";
const SECOND_SERIAL: &str = "SER2";

const STORAGE_INITIAL: &str = "Filesystem 1K-blocks Used Available Use% Mounted on\n/dev/block/dm-1 1000000 400000 600000 40% /data\n";
const STORAGE_TRIMMED: &str = "Filesystem 1K-blocks Used Available Use% Mounted on\n/dev/block/dm-1 1000000 300000 700000 30% /data\n";
const MEMORY_INITIAL: &str = "MemTotal: 8000000 kB\nMemAvailable: 3000000 kB\n";

const MIUI_PROPERTIES: &str =
    "[ro.miui.ui.version.name]: [V14.0.2.0.TMMMIXM]\n[ro.miui.build.region]: [global]\n";
const HYPEROS_PROPERTIES: &str = "[ro.mi.os.version.name]: [1.0.3.0.UNLMIXM]\n[ro.miui.ui.version.name]: [V14.0]\n[ro.miui.region]: [global]\n";
const NON_XIAOMI_PROPERTIES: &str = "[ro.build.version.release]: [14]\n";

struct Rule {
    needle: String,
    response: Injected,
}

enum Injected {
    Output(CommandOutput),
    Error(AdbError),
}

fn failure_rule(needle: &str, exit_code: i32, stderr: &str) -> Rule {
    Rule {
        needle: needle.to_string(),
        response: Injected::Output(CommandOutput::failure(exit_code, stderr)),
    }
}

struct DeviceModel {
    devices: String,
    user_id: String,
    getprop: String,
    user_apps: Vec<String>,
    system_apps: Vec<String>,
    restorable: Vec<String>,
    optimization: String,
    tweaks: HashMap<String, String>,
    rules: Vec<Rule>,
    storage_output: String,
    memory_output: String,
    storage_after_trim: Option<String>,
}

impl DeviceModel {
    fn miui() -> Self {
        let mut tweaks = HashMap::new();
        tweaks.insert("window_animation_scale".to_string(), "1".to_string());
        tweaks.insert("transition_animation_scale".to_string(), "0.5".to_string());
        tweaks.insert("animator_duration_scale".to_string(), "0".to_string());
        tweaks.insert("stay_on_while_plugged_in".to_string(), "7".to_string());
        tweaks.insert("always_finish_activities".to_string(), "0".to_string());
        Self {
            devices: format!(
                "List of devices attached\n{SERIAL} device model:Poco_M5s\n{SECOND_SERIAL} unauthorized model:Other\n"
            ),
            user_id: "0".to_string(),
            getprop: MIUI_PROPERTIES.to_string(),
            user_apps: vec!["com.android.chrome".to_string(), "com.chat.app".to_string()],
            system_apps: vec![
                "com.google.android.gm".to_string(),
                "com.miui.analytics".to_string(),
                "com.miui.notes".to_string(),
                "com.miui.securitycenter".to_string(),
                "com.xiaomi.glgm".to_string(),
                "com.xiaomi.mipicks".to_string(),
            ],
            restorable: vec!["com.example.old".to_string(), "com.miui.fm".to_string()],
            optimization: "1".to_string(),
            tweaks,
            rules: Vec::new(),
            storage_output: STORAGE_INITIAL.to_string(),
            memory_output: MEMORY_INITIAL.to_string(),
            storage_after_trim: Some(STORAGE_TRIMMED.to_string()),
        }
    }

    fn add_rule(&mut self, rule: Rule) {
        self.rules.push(rule);
    }

    fn clear_rules(&mut self) {
        self.rules.clear();
    }

    fn handle(&mut self, argv: &[String]) -> Result<CommandOutput, AdbError> {
        let joined = argv.join(" ");
        for rule in &self.rules {
            if joined.contains(&rule.needle) {
                return match &rule.response {
                    Injected::Output(output) => Ok(output.clone()),
                    Injected::Error(error) => Err(error.clone()),
                };
            }
        }
        if argv == ["devices", "-l"] {
            return Ok(CommandOutput::success(self.devices.clone()));
        }
        let shell_start = argv
            .iter()
            .position(|arg| arg == "shell")
            .map(|index| index + 1)
            .unwrap_or(argv.len());
        let shell: Vec<&str> = argv[shell_start.min(argv.len())..]
            .iter()
            .map(String::as_str)
            .collect();
        let out = match shell.as_slice() {
            ["am", "get-current-user"] => CommandOutput::success(self.user_id.clone()),
            ["getprop"] => CommandOutput::success(self.getprop.clone()),
            ["pm", "list", "packages", "--user", _, "-3"] => {
                CommandOutput::success(package_lines(&self.user_apps))
            }
            ["pm", "list", "packages", "--user", _, "-s"] => {
                CommandOutput::success(package_lines(&self.system_apps))
            }
            ["pm", "list", "packages", "--user", _, "-s", "-u"] => {
                let mut all = self.system_apps.clone();
                all.extend(self.restorable.iter().cloned());
                all.sort();
                all.dedup();
                CommandOutput::success(package_lines(&all))
            }
            ["pm", "uninstall", "--user", _, package] => {
                let package = (*package).to_string();
                if let Some(index) = self.user_apps.iter().position(|p| *p == package) {
                    self.user_apps.remove(index);
                    CommandOutput::success("Success\n")
                } else if let Some(index) = self.system_apps.iter().position(|p| *p == package) {
                    self.system_apps.remove(index);
                    self.restorable.push(package);
                    CommandOutput::success("Success\n")
                } else {
                    CommandOutput::failure(1, "Failure [DELETE_FAILED_INTERNAL_ERROR]")
                }
            }
            ["cmd", "package", "install-existing", "--user", _, package] => {
                let package = (*package).to_string();
                if let Some(index) = self.restorable.iter().position(|p| *p == package) {
                    self.restorable.remove(index);
                    self.system_apps.push(package);
                    CommandOutput::success("Success\n")
                } else {
                    CommandOutput::failure(1, "Failure [INSTALL_FAILED_INVALID_APK]")
                }
            }
            ["settings", "get", "global", key] => {
                CommandOutput::success(self.tweaks.get(*key).cloned().unwrap_or_default())
            }
            ["settings", "put", "global", key, value] => {
                self.tweaks.insert((*key).to_string(), (*value).to_string());
                CommandOutput::success("")
            }
            ["settings", "get", "secure", "miui_optimization"] => {
                CommandOutput::success(self.optimization.clone())
            }
            ["settings", "put", "secure", "miui_optimization", value] => {
                self.optimization = (*value).to_string();
                CommandOutput::success("")
            }
            ["pm", "trim-caches", "999G"] => {
                if let Some(storage) = self.storage_after_trim.clone() {
                    self.storage_output = storage;
                }
                CommandOutput::success("Success\n")
            }
            ["am", "kill-all"] => CommandOutput::success(""),
            ["df", "-k", "/data"] => CommandOutput::success(self.storage_output.clone()),
            ["cat", "/proc/meminfo"] => CommandOutput::success(self.memory_output.clone()),
            _ => CommandOutput::success(""),
        };
        Ok(out)
    }
}

fn package_lines(packages: &[String]) -> String {
    let mut output = String::new();
    for package in packages {
        output.push_str("package:");
        output.push_str(package);
        output.push('\n');
    }
    output
}

fn make_app(model: &Arc<Mutex<DeviceModel>>) -> (Arc<FakeAdb>, App) {
    let model = Arc::clone(model);
    let fake = Arc::new(FakeAdb::with_handler(move |argv| {
        let mut device = model.lock().unwrap();
        device.handle(argv)
    }));
    let runner: Arc<dyn AdbRunner> = fake.clone();
    let mut app = App::new(runner);
    wait_idle(&mut app);
    (fake, app)
}

fn wait_idle(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.poll();
        if !app.is_busy() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for app to become idle"
        );
        thread::sleep(Duration::from_millis(1));
    }
}

fn wait_until(app: &mut App, mut condition: impl FnMut(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.poll();
        if condition(app) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for condition");
        thread::sleep(Duration::from_millis(1));
    }
}

fn select_device_at(app: &mut App, index: usize) {
    let current = app.picker_selection();
    for _ in 0..current {
        app.handle_key(Key::Up);
    }
    for _ in 0..index {
        app.handle_key(Key::Down);
    }
    app.handle_key(Key::Enter);
    wait_idle(app);
    assert_eq!(app.screen(), Screen::Main);
}

fn open_main_section(app: &mut App, section: MainSection) {
    assert_eq!(app.screen(), Screen::Main);
    let sections = app.main_sections();
    let index = sections
        .iter()
        .position(|candidate| *candidate == section)
        .unwrap_or_else(|| panic!("section {section:?} is not available"));
    for _ in 0..10 {
        app.handle_key(Key::Up);
    }
    for _ in 0..index {
        app.handle_key(Key::Down);
    }
    app.handle_key(Key::Enter);
    wait_idle(app);
}

fn search_in_apps(app: &mut App, query: &str) {
    assert_eq!(app.screen(), Screen::Apps);
    if app.apps_editing_search() {
        app.handle_key(Key::Enter);
    }
    app.handle_key(Key::Char('/'));
    let existing = app.apps_query().chars().count();
    for _ in 0..existing {
        app.handle_key(Key::Backspace);
    }
    for ch in query.chars() {
        app.handle_key(Key::Char(ch));
    }
    app.handle_key(Key::Enter);
    assert!(!app.apps_editing_search());
}

fn set_type_filter(app: &mut App, target: TypeFilter) {
    for _ in 0..4 {
        if app.apps_type_filter() == target {
            return;
        }
        app.handle_key(Key::Char('t'));
    }
    assert_eq!(app.apps_type_filter(), target);
}

fn confirm_dialog(app: &mut App) {
    let dialog = app.confirmation().expect("confirmation dialog open");
    assert_eq!(
        dialog.focused,
        ConfirmButton::Cancel,
        "cancel must be focused by default"
    );
    app.handle_key(Key::Tab);
    assert_eq!(app.confirmation().unwrap().focused, ConfirmButton::Confirm);
    app.handle_key(Key::Enter);
    assert!(app.confirmation().is_none());
}

fn cancel_dialog_with_esc(app: &mut App) {
    assert!(app.confirmation().is_some());
    app.handle_key(Key::Esc);
    assert!(app.confirmation().is_none());
    assert!(!app.is_busy());
}

fn assert_pinned_to(fake: &FakeAdb, serial: &str) {
    for call in fake.recorded_calls() {
        if call.first().map(String::as_str) == Some("devices") {
            continue;
        }
        assert_eq!(
            call.first().map(String::as_str),
            Some("-s"),
            "unpinned device call: {call:?}"
        );
        assert_eq!(
            call.get(1).map(String::as_str),
            Some(serial),
            "command targeted wrong serial: {call:?}"
        );
    }
}

fn assert_no_reboot(fake: &FakeAdb) {
    assert!(
        !fake
            .recorded_calls()
            .iter()
            .any(|call| call.iter().any(|arg| arg == "reboot")),
        "a reboot command was sent"
    );
}

fn shell_call(serial: &str, args: &[&str]) -> Vec<String> {
    let mut argv = vec!["-s".to_string(), serial.to_string(), "shell".to_string()];
    argv.extend(args.iter().map(|arg| (*arg).to_string()));
    argv
}

fn status_message(app: &App) -> &str {
    &app.status().expect("status banner present").message
}

fn status_kind(app: &App) -> StatusKind {
    app.status().expect("status banner present").kind
}

#[test]
fn flows_picker_selection_states_pinning_and_failed_query() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    assert_eq!(app.screen(), Screen::Picker);
    assert_eq!(app.picker_devices().len(), 2);
    assert_eq!(app.picker_selection(), 0);
    assert!(app.picker_guidance().is_none());

    // Unauthorized device shows guidance and cannot be selected, with no new call.
    app.handle_key(Key::Down);
    assert_eq!(app.picker_selection(), 1);
    assert_eq!(app.picker_guidance(), Some(UNAUTHORIZED_GUIDANCE));
    let calls_before = fake.recorded_calls().len();
    app.handle_key(Key::Enter);
    assert_eq!(app.screen(), Screen::Picker);
    assert!(!app.is_busy());
    assert!(app.selected_device().is_none());
    assert_eq!(fake.recorded_calls().len(), calls_before);

    // Failed refresh shows the error and keeps the picker usable.
    model
        .lock()
        .unwrap()
        .add_rule(failure_rule("devices -l", 1, "adb server error"));
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert_eq!(app.screen(), Screen::Picker);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("adb server error"));
    assert!(
        app.picker_error()
            .is_some_and(|error| error.contains("adb server error"))
    );
    assert_eq!(app.picker_devices().len(), 2);

    model.lock().unwrap().clear_rules();
    app.handle_key(Key::Up);
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert!(app.picker_error().is_none());
    assert_ne!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("refreshed"));

    // Selecting the authorized device resolves the user and ROM and pins the serial.
    let calls_before_select = fake.recorded_calls().len();
    app.handle_key(Key::Enter);
    wait_idle(&mut app);
    assert_eq!(app.screen(), Screen::Main);
    assert_eq!(app.selected_serial(), Some(SERIAL));
    let after_select = &fake.recorded_calls()[calls_before_select..];
    assert!(
        after_select
            .iter()
            .any(|call| call == &shell_call(SERIAL, &["am", "get-current-user"]))
    );
    assert!(
        after_select
            .iter()
            .any(|call| call == &shell_call(SERIAL, &["getprop"]))
    );
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_picker_empty_devices_text() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    model.lock().unwrap().devices = "List of devices attached\n".to_string();
    let (_fake, app) = make_app(&model);
    assert_eq!(app.screen(), Screen::Picker);
    assert!(app.picker_devices().is_empty());
    assert_eq!(app.picker_empty_text(), Some(EMPTY_DEVICES_TEXT));
    assert!(EMPTY_DEVICES_TEXT.contains("USB debugging"));
}

#[test]
fn flows_apps_inventory_filters_search_refresh_failure_and_empty_state() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Apps);
    assert_eq!(app.screen(), Screen::Apps);
    assert_eq!(app.apps_error(), None);
    assert_eq!(app.apps_matches().len(), 10);
    assert!(matches!(
        app.apps_filter_result(),
        FilterResult::Matches {
            total_inventory: 10,
            ..
        }
    ));

    set_type_filter(&mut app, TypeFilter::User);
    assert_eq!(app.apps_matches().len(), 2);
    assert!(
        app.apps_matches()
            .iter()
            .all(|entry| entry.kind == AppKind::User)
    );
    set_type_filter(&mut app, TypeFilter::System);
    assert_eq!(app.apps_matches().len(), 6);
    set_type_filter(&mut app, TypeFilter::Restorable);
    assert_eq!(app.apps_matches().len(), 2);
    set_type_filter(&mut app, TypeFilter::All);

    // Search is case-insensitive and combines with the type filter.
    search_in_apps(&mut app, "GOOGLE");
    assert_eq!(app.apps_query(), "GOOGLE");
    assert_eq!(app.apps_matches().len(), 1);
    assert_eq!(app.apps_matches()[0].package, "com.google.android.gm");
    set_type_filter(&mut app, TypeFilter::System);
    assert_eq!(app.apps_matches().len(), 1);
    set_type_filter(&mut app, TypeFilter::User);
    assert!(matches!(
        app.apps_filter_result(),
        FilterResult::NoMatches {
            total_inventory: 10
        }
    ));
    set_type_filter(&mut app, TypeFilter::All);

    search_in_apps(&mut app, "no-such-package");
    assert!(matches!(
        app.apps_filter_result(),
        FilterResult::NoMatches {
            total_inventory: 10
        }
    ));
    search_in_apps(&mut app, "");

    // Refresh picks up new device state.
    model
        .lock()
        .unwrap()
        .system_apps
        .push("com.example.newapp".to_string());
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert!(
        app.apps_matches()
            .iter()
            .any(|entry| entry.package == "com.example.newapp")
    );
    assert_eq!(app.apps_matches().len(), 11);

    // Query failure keeps the previous inventory and shows an explicit error.
    model.lock().unwrap().add_rule(failure_rule(
        "pm list packages --user 0 -3",
        1,
        "pm list failed",
    ));
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert_eq!(app.screen(), Screen::Apps);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("pm list failed"));
    assert!(
        app.apps_error()
            .is_some_and(|error| error.contains("pm list failed"))
    );
    assert_eq!(app.apps_matches().len(), 11);

    model.lock().unwrap().clear_rules();
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert!(app.apps_error().is_none());
    assert_eq!(app.apps_matches().len(), 11);
    assert_ne!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("refreshed"));
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_apps_empty_inventory_is_distinct_from_no_matches() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    {
        let mut device = model.lock().unwrap();
        device.user_apps.clear();
        device.system_apps.clear();
        device.restorable.clear();
    }
    let (_fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Apps);
    assert_eq!(app.apps_filter_result(), &FilterResult::EmptyInventory);
    assert_eq!(app.apps_matches().len(), 0);
}

#[test]
fn flows_user_uninstall_cancel_confirm_and_failure() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Apps);
    assert_eq!(app.selected_app().unwrap().package, "com.android.chrome");
    assert_eq!(app.selected_app().unwrap().kind, AppKind::User);

    app.handle_key(Key::Char('u'));
    let dialog = app.confirmation().expect("uninstall dialog").clone();
    assert!(matches!(
        dialog.action,
        ConfirmAction::UninstallUserApp { .. }
    ));
    assert_eq!(dialog.device_serial, SERIAL);
    assert!(dialog.target.contains("com.android.chrome"));
    assert!(dialog.irreversible);
    assert!(dialog.consequence.contains("app and all its data"));
    assert!(dialog.consequence.contains("cannot be undone"));
    let calls_before_cancel = fake.recorded_calls().len();
    cancel_dialog_with_esc(&mut app);
    assert_eq!(fake.recorded_calls().len(), calls_before_cancel);

    // Default focused Cancel + Enter also sends nothing.
    app.handle_key(Key::Char('u'));
    assert_eq!(app.confirmation().unwrap().focused, ConfirmButton::Cancel);
    app.handle_key(Key::Enter);
    assert!(app.confirmation().is_none());
    assert!(!app.is_busy());
    assert_eq!(fake.recorded_calls().len(), calls_before_cancel);

    app.handle_key(Key::Char('u'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Success);
    assert!(
        !app.apps_inventory()
            .unwrap()
            .contains_user_app("com.android.chrome")
    );
    let calls = fake.recorded_calls();
    let uninstall = shell_call(
        SERIAL,
        &["pm", "uninstall", "--user", "0", "com.android.chrome"],
    );
    assert!(calls.contains(&uninstall));

    // Failure keeps the app in the active list and shows the device message.
    model.lock().unwrap().add_rule(failure_rule(
        "pm uninstall --user 0 com.chat.app",
        1,
        "Failure [DELETE_FAILED_INTERNAL_ERROR]",
    ));
    assert_eq!(app.selected_app().unwrap().package, "com.chat.app");
    app.handle_key(Key::Char('u'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("DELETE_FAILED_INTERNAL_ERROR"));
    assert!(
        app.apps_inventory()
            .unwrap()
            .contains_user_app("com.chat.app")
    );
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_system_debloat_uses_debloat_dialog_never_standard_uninstall_and_handles_failure() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Apps);
    search_in_apps(&mut app, "com.miui.analytics");
    assert_eq!(app.selected_app().unwrap().kind, AppKind::System);

    app.handle_key(Key::Char('u'));
    let dialog = app.confirmation().expect("debloat dialog").clone();
    assert!(matches!(
        dialog.action,
        ConfirmAction::DebloatSystemApp { .. }
    ));
    assert!(dialog.title.contains("Debloat"));
    assert!(!dialog.irreversible);
    assert!(dialog.consequence.contains("this user only"));
    assert!(dialog.consequence.contains("restored"));
    assert!(dialog.consequence.contains("Apps"));
    let calls_before_cancel = fake.recorded_calls().len();
    cancel_dialog_with_esc(&mut app);
    assert_eq!(fake.recorded_calls().len(), calls_before_cancel);

    app.handle_key(Key::Char('u'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Success);
    let inventory = app.apps_inventory().unwrap();
    assert!(!inventory.contains_active_system("com.miui.analytics"));
    assert!(inventory.contains_restorable("com.miui.analytics"));
    assert!(fake.recorded_calls().contains(&shell_call(
        SERIAL,
        &["pm", "uninstall", "--user", "0", "com.miui.analytics"],
    )));

    // Failure leaves the app active and reports the device message.
    model.lock().unwrap().add_rule(failure_rule(
        "pm uninstall --user 0 com.miui.notes",
        1,
        "Failure [DELETE_FAILED_DEVICE_POLICY_MANAGER]",
    ));
    search_in_apps(&mut app, "com.miui.notes");
    app.handle_key(Key::Char('u'));
    assert!(matches!(
        app.confirmation().unwrap().action,
        ConfirmAction::DebloatSystemApp { .. }
    ));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("DELETE_FAILED_DEVICE_POLICY_MANAGER"));
    assert!(
        app.apps_inventory()
            .unwrap()
            .contains_active_system("com.miui.notes")
    );
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_restore_cancel_confirm_and_failure() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Apps);
    search_in_apps(&mut app, "com.miui.fm");
    assert_eq!(app.selected_app().unwrap().kind, AppKind::Restorable);

    // Standard uninstall is not offered for restorable apps.
    app.handle_key(Key::Char('u'));
    assert!(app.confirmation().is_none());

    app.handle_key(Key::Char('r'));
    let dialog = app.confirmation().expect("restore dialog").clone();
    assert!(matches!(
        dialog.action,
        ConfirmAction::RestoreSystemApp { .. }
    ));
    assert_eq!(dialog.device_serial, SERIAL);
    assert!(dialog.target.contains("com.miui.fm"));
    let calls_before_cancel = fake.recorded_calls().len();
    cancel_dialog_with_esc(&mut app);
    assert_eq!(fake.recorded_calls().len(), calls_before_cancel);

    app.handle_key(Key::Char('r'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Success);
    let inventory = app.apps_inventory().unwrap();
    assert!(inventory.contains_active_system("com.miui.fm"));
    assert!(!inventory.contains_restorable("com.miui.fm"));
    assert!(fake.recorded_calls().contains(&shell_call(
        SERIAL,
        &[
            "cmd",
            "package",
            "install-existing",
            "--user",
            "0",
            "com.miui.fm",
        ],
    )));

    // Restore failure keeps the app restorable and surfaces the device error.
    model.lock().unwrap().add_rule(failure_rule(
        "cmd package install-existing --user 0 com.example.old",
        1,
        "Failure [INSTALL_FAILED_MISSING_SHARED_LIBRARY]",
    ));
    search_in_apps(&mut app, "com.example.old");
    app.handle_key(Key::Char('r'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("INSTALL_FAILED_MISSING_SHARED_LIBRARY"));
    assert!(
        app.apps_inventory()
            .unwrap()
            .contains_restorable("com.example.old")
    );
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_optimize_stats_refresh_unavailable_values_and_load_error() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Optimize);
    assert_eq!(app.screen(), Screen::Optimize);
    let stats = app.optimize_stats().expect("stats loaded");
    assert!(stats.storage.is_available());
    assert!(stats.memory.is_available());
    let tweaks = app.optimize_tweaks().expect("tweaks loaded");
    assert_eq!(
        tweaks.window_animation_scale,
        Metric::Available(TweakValue::AnimationScale(1.0))
    );
    assert_eq!(
        tweaks.stay_awake_while_charging,
        Metric::Available(TweakValue::On)
    );
    assert_eq!(
        tweaks.dont_keep_activities,
        Metric::Available(TweakValue::Off)
    );

    // Refresh replaces displayed values.
    {
        let mut device = model.lock().unwrap();
        device.storage_output = "Filesystem 1K-blocks Used Available Use% Mounted on\n/dev/block/dm-1 1000000 250000 750000 25% /data\n".to_string();
        device.memory_output = "MemTotal: 8000000 kB\nMemAvailable: 4000000 kB\n".to_string();
    }
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    let stats = app.optimize_stats().unwrap();
    let storage = stats.storage.available().unwrap();
    assert_eq!(storage.available_bytes, 750_000 * 1024);
    let memory = stats.memory.available().unwrap();
    assert_eq!(memory.available_bytes, 4_000_000 * 1024);

    // Unparseable metric becomes unavailable with an error; rest stays usable.
    model.lock().unwrap().memory_output = "garbage".to_string();
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    let stats = app.optimize_stats().unwrap();
    assert!(stats.storage.is_available());
    assert!(matches!(stats.memory, Metric::Unavailable(_)));
    assert!(stats.memory.error().is_some());

    // A hard runner error on one refresh read marks the affected metric
    // unavailable instead of leaving stale values, while the other half stays
    // usable and the error is surfaced.
    model.lock().unwrap().memory_output = MEMORY_INITIAL.to_string();
    model.lock().unwrap().add_rule(Rule {
        needle: "df -k /data".to_string(),
        response: Injected::Error(AdbError::Timeout {
            command: "df -k /data".to_string(),
            timeout: Duration::from_secs(5),
        }),
    });
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert_eq!(app.screen(), Screen::Optimize);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("timed out"));
    assert!(
        app.optimize_error()
            .is_some_and(|error| error.contains("timed out"))
    );
    let stats = app.optimize_stats().unwrap();
    assert!(matches!(
        &stats.storage,
        Metric::Unavailable(error) if error.contains("timed out")
    ));
    assert!(stats.memory.is_available());
    assert_eq!(
        app.optimize_tweaks().unwrap().window_animation_scale,
        Metric::Available(TweakValue::AnimationScale(1.0))
    );

    // Successful retry clears the stale failure status and error.
    model.lock().unwrap().clear_rules();
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert!(app.optimize_error().is_none());
    assert!(app.optimize_stats().unwrap().storage.is_available());
    assert_ne!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("refreshed"));
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_optimize_tweak_timeout_marks_tweak_unavailable_and_keeps_stats() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Optimize);
    assert_eq!(
        app.optimize_selected_tweak(),
        Some(TweakKind::WindowAnimationScale)
    );

    model.lock().unwrap().add_rule(Rule {
        needle: "settings get global window_animation_scale".to_string(),
        response: Injected::Error(AdbError::Timeout {
            command: "-s SER1 shell settings get global window_animation_scale".to_string(),
            timeout: Duration::from_secs(5),
        }),
    });
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("timed out"));
    assert!(app.optimize_stats().unwrap().storage.is_available());
    assert!(app.optimize_stats().unwrap().memory.is_available());
    let tweaks = app.optimize_tweaks().unwrap();
    assert!(matches!(
        &tweaks.window_animation_scale,
        Metric::Unavailable(error) if error.contains("timed out")
    ));
    assert!(tweaks.transition_animation_scale.is_available());
    assert!(tweaks.stay_awake_while_charging.is_available());

    // Unavailable tweak cannot be edited.
    let calls_before = fake.recorded_calls().len();
    app.handle_key(Key::Enter);
    assert!(app.confirmation().is_none());
    assert_eq!(fake.recorded_calls().len(), calls_before);
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_trim_caches_cancel_confirm_reread_and_failure() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Optimize);
    let initial_available = app
        .optimize_stats()
        .unwrap()
        .storage
        .available()
        .unwrap()
        .available_bytes;
    assert_eq!(initial_available, 600_000 * 1024);

    app.handle_key(Key::Char('c'));
    let dialog = app.confirmation().expect("trim dialog").clone();
    assert!(matches!(dialog.action, ConfirmAction::TrimCaches));
    assert_eq!(dialog.device_serial, SERIAL);
    assert!(dialog.consequence.contains("Cached files"));
    assert!(
        dialog
            .consequence
            .contains("app data and settings are kept")
    );
    assert!(!dialog.irreversible);
    let calls_before = fake.recorded_calls().len();
    cancel_dialog_with_esc(&mut app);
    assert_eq!(fake.recorded_calls().len(), calls_before);
    assert_eq!(
        app.optimize_stats()
            .unwrap()
            .storage
            .available()
            .unwrap()
            .available_bytes,
        initial_available
    );

    app.handle_key(Key::Char('c'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Success);
    let updated_available = app
        .optimize_stats()
        .unwrap()
        .storage
        .available()
        .unwrap()
        .available_bytes;
    assert_eq!(updated_available, 700_000 * 1024);
    let calls = fake.recorded_calls();
    let trim_index = calls
        .iter()
        .position(|call| call == &shell_call(SERIAL, &["pm", "trim-caches", "999G"]))
        .expect("trim command sent");
    assert!(
        calls
            .iter()
            .skip(trim_index + 1)
            .any(|call| call == &shell_call(SERIAL, &["df", "-k", "/data"])),
        "storage re-read after trim"
    );

    // Failure reports the device message and leaves stats unchanged.
    model
        .lock()
        .unwrap()
        .add_rule(failure_rule("pm trim-caches 999G", 1, "trim denied"));
    let before_failed_trim = app.optimize_stats().unwrap().storage.clone();
    app.handle_key(Key::Char('c'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("trim denied"));
    assert_eq!(app.optimize_stats().unwrap().storage, before_failed_trim);
    assert_eq!(app.screen(), Screen::Optimize);
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_stop_background_apps_cancel_confirm_and_failure() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Optimize);

    app.handle_key(Key::Char('b'));
    let dialog = app.confirmation().expect("stop dialog").clone();
    assert!(matches!(dialog.action, ConfirmAction::StopBackgroundApps));
    assert_eq!(dialog.device_serial, SERIAL);
    assert!(dialog.consequence.contains("Background processes"));
    assert!(dialog.consequence.contains("may make open apps reload"));
    assert!(dialog.consequence.contains("App data is not cleared"));
    let calls_before = fake.recorded_calls().len();
    cancel_dialog_with_esc(&mut app);
    assert_eq!(fake.recorded_calls().len(), calls_before);

    app.handle_key(Key::Char('b'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Success);
    assert!(
        fake.recorded_calls()
            .contains(&shell_call(SERIAL, &["am", "kill-all"]))
    );

    model
        .lock()
        .unwrap()
        .add_rule(failure_rule("am kill-all", 1, "kill-all refused"));
    app.handle_key(Key::Char('b'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("kill-all refused"));
    assert_eq!(app.screen(), Screen::Optimize);
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_tweak_edit_cancel_confirm_cycle_toggle_and_reread() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Optimize);

    // Window animation starts at 1x; next value is off (0x).
    assert_eq!(
        app.optimize_selected_tweak(),
        Some(TweakKind::WindowAnimationScale)
    );
    app.handle_key(Key::Enter);
    let dialog = app.confirmation().expect("tweak dialog").clone();
    assert!(matches!(
        dialog.action,
        ConfirmAction::ChangeTweak {
            kind: TweakKind::WindowAnimationScale,
            target: TweakTarget::AnimationScale(AnimationScale::Off),
        }
    ));
    assert_eq!(dialog.device_serial, SERIAL);
    assert!(dialog.target.contains("window_animation_scale"));
    assert!(dialog.target.contains("0x"));
    let calls_before = fake.recorded_calls().len();
    cancel_dialog_with_esc(&mut app);
    assert_eq!(fake.recorded_calls().len(), calls_before);

    app.handle_key(Key::Enter);
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Success);
    assert_eq!(
        app.optimize_tweaks().unwrap().window_animation_scale,
        Metric::Available(TweakValue::AnimationScale(0.0))
    );
    let calls = fake.recorded_calls();
    let put = shell_call(
        SERIAL,
        &["settings", "put", "global", "window_animation_scale", "0"],
    );
    let put_index = calls.iter().position(|call| call == &put).unwrap();
    let reread = shell_call(
        SERIAL,
        &["settings", "get", "global", "window_animation_scale"],
    );
    assert!(calls.iter().skip(put_index + 1).any(|call| call == &reread));

    // 0x cycles to 0.5x.
    app.handle_key(Key::Enter);
    assert!(matches!(
        app.confirmation().unwrap().action,
        ConfirmAction::ChangeTweak {
            target: TweakTarget::AnimationScale(AnimationScale::Half),
            ..
        }
    ));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(
        app.optimize_tweaks().unwrap().window_animation_scale,
        Metric::Available(TweakValue::AnimationScale(0.5))
    );

    // Stay-awake toggle is On (7) -> invert to off, writing 0 and re-reading.
    for _ in 0..3 {
        app.handle_key(Key::Down);
    }
    assert_eq!(
        app.optimize_selected_tweak(),
        Some(TweakKind::StayAwakeWhileCharging)
    );
    app.handle_key(Key::Enter);
    assert!(matches!(
        app.confirmation().unwrap().action,
        ConfirmAction::ChangeTweak {
            kind: TweakKind::StayAwakeWhileCharging,
            target: TweakTarget::Toggle(false),
        }
    ));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(
        app.optimize_tweaks().unwrap().stay_awake_while_charging,
        Metric::Available(TweakValue::Off)
    );
    assert!(fake.recorded_calls().contains(&shell_call(
        SERIAL,
        &["settings", "put", "global", "stay_on_while_plugged_in", "0",],
    )));

    // Don't-keep-activities warning appears and invert writes 1.
    app.handle_key(Key::Down);
    assert_eq!(
        app.optimize_selected_tweak(),
        Some(TweakKind::DontKeepActivities)
    );
    app.handle_key(Key::Enter);
    let dialog = app.confirmation().unwrap().clone();
    assert!(matches!(
        dialog.action,
        ConfirmAction::ChangeTweak {
            kind: TweakKind::DontKeepActivities,
            target: TweakTarget::Toggle(true),
        }
    ));
    assert!(dialog.target.contains("always_finish_activities"));
    assert!(dialog.consequence.contains("unsaved screen state"));
    assert!(dialog.consequence.contains("discarded"));
    cancel_dialog_with_esc(&mut app);
    app.handle_key(Key::Enter);
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(
        app.optimize_tweaks().unwrap().dont_keep_activities,
        Metric::Available(TweakValue::On)
    );
    assert!(fake.recorded_calls().contains(&shell_call(
        SERIAL,
        &["settings", "put", "global", "always_finish_activities", "1"],
    )));

    // Unavailable tweak cannot be edited (no dialog, no command).
    model
        .lock()
        .unwrap()
        .tweaks
        .insert("window_animation_scale".to_string(), "null".to_string());
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    for _ in 0..10 {
        app.handle_key(Key::Up);
    }
    assert!(matches!(
        app.optimize_tweaks().unwrap().window_animation_scale,
        Metric::Unavailable(_)
    ));
    let calls_before = fake.recorded_calls().len();
    app.handle_key(Key::Enter);
    assert!(app.confirmation().is_none());
    assert_eq!(fake.recorded_calls().len(), calls_before);
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_reset_tweaks_cancel_success_and_partial_failure_reporting() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Optimize);

    app.handle_key(Key::Char('x'));
    let dialog = app.confirmation().expect("reset dialog").clone();
    assert!(matches!(dialog.action, ConfirmAction::ResetTweaks));
    assert_eq!(dialog.device_serial, SERIAL);
    assert!(dialog.consequence.contains("defaults"));
    assert!(
        dialog
            .consequence
            .contains("MIUI Optimization is not changed")
    );
    let calls_before = fake.recorded_calls().len();
    cancel_dialog_with_esc(&mut app);
    assert_eq!(fake.recorded_calls().len(), calls_before);

    // Partial failure: always_finish_activities write is rejected.
    {
        let mut device = model.lock().unwrap();
        device
            .tweaks
            .insert("window_animation_scale".to_string(), "0".to_string());
        device
            .tweaks
            .insert("transition_animation_scale".to_string(), "0.5".to_string());
        device
            .tweaks
            .insert("stay_on_while_plugged_in".to_string(), "7".to_string());
        device
            .tweaks
            .insert("always_finish_activities".to_string(), "1".to_string());
        device.add_rule(failure_rule(
            "settings put global always_finish_activities",
            1,
            "write denied",
        ));
    }
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    app.handle_key(Key::Char('x'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("Reset tweaks completed with failures"));
    assert!(status_message(&app).contains("Don't keep activities"));
    let tweaks = app.optimize_tweaks().unwrap();
    assert_eq!(
        tweaks.window_animation_scale,
        Metric::Available(TweakValue::AnimationScale(1.0))
    );
    assert_eq!(
        tweaks.transition_animation_scale,
        Metric::Available(TweakValue::AnimationScale(1.0))
    );
    assert_eq!(
        tweaks.animator_duration_scale,
        Metric::Available(TweakValue::AnimationScale(1.0))
    );
    assert_eq!(
        tweaks.stay_awake_while_charging,
        Metric::Available(TweakValue::Off)
    );
    // Actual re-read value for the failed tweak is still On.
    assert_eq!(
        tweaks.dont_keep_activities,
        Metric::Available(TweakValue::On)
    );
    let calls = fake.recorded_calls();
    for (key, value) in [
        ("window_animation_scale", "1"),
        ("transition_animation_scale", "1"),
        ("animator_duration_scale", "1"),
        ("stay_on_while_plugged_in", "0"),
        ("always_finish_activities", "0"),
    ] {
        assert!(
            calls.contains(&shell_call(
                SERIAL,
                &["settings", "put", "global", key, value]
            )),
            "missing reset write for {key}"
        );
        assert!(
            calls.contains(&shell_call(SERIAL, &["settings", "get", "global", key])),
            "missing re-read for {key}"
        );
    }
    assert!(
        !calls
            .iter()
            .any(|call| call.iter().any(|arg| arg == "miui_optimization"))
    );

    // All-success reset after clearing the failure rule.
    model.lock().unwrap().clear_rules();
    app.handle_key(Key::Char('x'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Success);
    assert_eq!(
        app.optimize_tweaks().unwrap().dont_keep_activities,
        Metric::Available(TweakValue::Off)
    );
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_miui_detection_panel_reads_optimization_and_preview_states() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    assert_eq!(app.screen(), Screen::Main);
    let rom = app.rom_info().expect("ROM detected");
    assert_eq!(rom.kind, RomKind::Miui);
    assert_eq!(rom.version, "V14.0.2.0.TMMMIXM");
    assert_eq!(rom.region, "global");
    assert!(app.main_sections().contains(&MainSection::Miui));
    assert!(app.miui_actions_enabled());
    assert!(!app.miui_read_only());
    assert!(app.miui_notice().is_none());

    open_main_section(&mut app, MainSection::Miui);
    assert_eq!(app.screen(), Screen::Miui);
    assert_eq!(
        app.miui_optimization(),
        Some(&Metric::Available(OptimizationValue::Enabled))
    );
    let previews = app.miui_category_previews();
    assert_eq!(previews.len(), 3);
    assert_eq!(previews[0].category, PresetCategory::AdsTelemetry);
    assert_eq!(previews[0].present_count(), 1);
    assert_eq!(previews[0].to_debloat_count(), 1);
    assert_eq!(previews[1].category, PresetCategory::GetAppsPromos);
    assert_eq!(previews[1].present_count(), 2);
    assert_eq!(previews[1].to_debloat_count(), 2);
    assert_eq!(previews[2].category, PresetCategory::OptionalStockApps);
    assert_eq!(previews[2].present_count(), 2);
    assert_eq!(previews[2].to_debloat_count(), 1);
    assert!(fake.recorded_calls().iter().any(
        |call| call == &shell_call(SERIAL, &["settings", "get", "secure", "miui_optimization"])
    ));

    // Open Optional stock apps preview: notes active, fm restorable, others absent.
    app.handle_key(Key::Down); // Ads
    app.handle_key(Key::Down); // GetApps
    app.handle_key(Key::Down); // Optional
    app.handle_key(Key::Enter);
    assert_eq!(app.screen(), Screen::MiuiPreview);
    let preview = app.miui_preview().expect("preview open");
    assert_eq!(preview.category, PresetCategory::OptionalStockApps);
    assert_eq!(preview.rows.len(), 8);
    assert!(
        preview
            .rows
            .iter()
            .all(|row| row.package != "com.miui.securitycenter")
    );
    let notes = preview
        .rows
        .iter()
        .find(|row| row.package == "com.miui.notes")
        .unwrap();
    assert_eq!(notes.state, PreviewState::WillDebloat);
    let fm = preview
        .rows
        .iter()
        .find(|row| row.package == "com.miui.fm")
        .unwrap();
    assert_eq!(fm.state, PreviewState::AlreadyDebloated);
    let absent = preview
        .rows
        .iter()
        .find(|row| row.package == "com.miui.weather2")
        .unwrap();
    assert_eq!(absent.state, PreviewState::NotOnDevice);
    assert!(app.miui_apply_available());
    app.handle_key(Key::Esc);
    assert_eq!(app.screen(), Screen::Miui);
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_miui_optimization_cancel_confirm_permission_failure_and_reread() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Miui);

    app.handle_key(Key::Enter);
    let dialog = app.confirmation().expect("MIUI toggle dialog").clone();
    assert!(matches!(
        dialog.action,
        ConfirmAction::ToggleMiuiOptimization {
            value: OptimizationValue::Disabled
        }
    ));
    assert_eq!(dialog.device_serial, SERIAL);
    assert!(dialog.target.contains("miui_optimization"));
    assert!(dialog.consequence.contains("affects MIUI system behavior"));
    assert!(dialog.consequence.contains("reboot"));
    assert!(
        dialog
            .consequence
            .contains("USB debugging (Security settings)")
    );
    let calls_before = fake.recorded_calls().len();
    cancel_dialog_with_esc(&mut app);
    assert_eq!(fake.recorded_calls().len(), calls_before);
    assert_eq!(
        app.miui_optimization(),
        Some(&Metric::Available(OptimizationValue::Enabled))
    );

    app.handle_key(Key::Enter);
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Success);
    assert_eq!(
        app.miui_optimization(),
        Some(&Metric::Available(OptimizationValue::Disabled))
    );
    assert_eq!(model.lock().unwrap().optimization, "0");
    let calls = fake.recorded_calls();
    let put = shell_call(
        SERIAL,
        &["settings", "put", "secure", "miui_optimization", "0"],
    );
    let put_index = calls.iter().position(|call| call == &put).unwrap();
    let reread = shell_call(SERIAL, &["settings", "get", "secure", "miui_optimization"]);
    assert!(calls.iter().skip(put_index + 1).any(|call| call == &reread));

    // Toggle back to enabled.
    app.handle_key(Key::Enter);
    assert!(matches!(
        app.confirmation().unwrap().action,
        ConfirmAction::ToggleMiuiOptimization {
            value: OptimizationValue::Enabled
        }
    ));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Success);
    assert_eq!(model.lock().unwrap().optimization, "1");
    assert_eq!(
        app.miui_optimization(),
        Some(&Metric::Available(OptimizationValue::Enabled))
    );

    // A runner-level read timeout on refresh replaces the prior enabled state
    // with unavailable and disables the toggle.
    model.lock().unwrap().add_rule(Rule {
        needle: "settings get secure miui_optimization".to_string(),
        response: Injected::Error(AdbError::Timeout {
            command: "-s SER1 shell settings get secure miui_optimization".to_string(),
            timeout: Duration::from_secs(5),
        }),
    });
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert!(matches!(
        app.miui_optimization(),
        Some(Metric::Unavailable(error)) if error.contains("timed out")
    ));
    let calls_before = fake.recorded_calls().len();
    app.handle_key(Key::Enter);
    assert!(app.confirmation().is_none());
    assert_eq!(fake.recorded_calls().len(), calls_before);
    model.lock().unwrap().clear_rules();
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert_eq!(
        app.miui_optimization(),
        Some(&Metric::Available(OptimizationValue::Enabled))
    );

    // Permission failure: failure banner with device message + hint, state re-read.
    model.lock().unwrap().add_rule(failure_rule(
        "settings put secure miui_optimization",
        1,
        "java.lang.SecurityException: Permission denial",
    ));
    app.handle_key(Key::Enter);
    assert!(matches!(
        app.confirmation().unwrap().action,
        ConfirmAction::ToggleMiuiOptimization {
            value: OptimizationValue::Disabled
        }
    ));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("SecurityException"));
    assert!(status_message(&app).contains("USB debugging (Security settings)"));
    assert_eq!(
        app.miui_optimization(),
        Some(&Metric::Available(OptimizationValue::Enabled))
    );
    assert_eq!(model.lock().unwrap().optimization, "1");
    assert_eq!(app.screen(), Screen::Miui);
    let calls = fake.recorded_calls();
    let last_put = calls
        .iter()
        .rposition(|call| {
            call == &shell_call(
                SERIAL,
                &["settings", "put", "secure", "miui_optimization", "0"],
            )
        })
        .unwrap();
    assert!(calls.iter().skip(last_put + 1).any(|call| {
        call == &shell_call(SERIAL, &["settings", "get", "secure", "miui_optimization"])
    }));
    assert_no_reboot(&fake);
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_miui_optimization_unavailable_disables_toggle_and_refresh_recovers() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    model.lock().unwrap().optimization = "unexpected".to_string();
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Miui);
    let optimization = app.miui_optimization().expect("optimization read");
    assert!(matches!(optimization, Metric::Unavailable(_)));
    assert!(
        optimization
            .error()
            .is_some_and(|error| error.contains("unexpected"))
    );
    let calls_before = fake.recorded_calls().len();
    app.handle_key(Key::Enter);
    assert!(app.confirmation().is_none());
    assert_eq!(fake.recorded_calls().len(), calls_before);

    // Failed read also produces unavailable with the error, no confirmation.
    model.lock().unwrap().add_rule(failure_rule(
        "settings get secure miui_optimization",
        1,
        "settings read denied",
    ));
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    let optimization = app.miui_optimization().unwrap();
    assert!(matches!(optimization, Metric::Unavailable(_)));
    assert!(
        optimization
            .error()
            .is_some_and(|error| error.contains("settings read denied"))
    );
    app.handle_key(Key::Enter);
    assert!(app.confirmation().is_none());
    assert_eq!(app.screen(), Screen::Miui);

    // Refresh reads the recovered value and re-enables the toggle.
    {
        let mut device = model.lock().unwrap();
        device.clear_rules();
        device.optimization = "0".to_string();
    }
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert_eq!(
        app.miui_optimization(),
        Some(&Metric::Available(OptimizationValue::Disabled))
    );
    assert_ne!(status_kind(&app), StatusKind::Failure);
    app.handle_key(Key::Enter);
    assert!(matches!(
        app.confirmation().unwrap().action,
        ConfirmAction::ToggleMiuiOptimization {
            value: OptimizationValue::Enabled
        }
    ));
    cancel_dialog_with_esc(&mut app);
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_miui_optimization_write_timeout_and_ignored_write_report_failure() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Miui);
    assert_eq!(
        app.miui_optimization(),
        Some(&Metric::Available(OptimizationValue::Enabled))
    );

    // Write timeout: failure banner includes hint and re-read state.
    model.lock().unwrap().add_rule(Rule {
        needle: "settings put secure miui_optimization".to_string(),
        response: Injected::Error(AdbError::Timeout {
            command: "-s SER1 shell settings put secure miui_optimization 0".to_string(),
            timeout: Duration::from_secs(30),
        }),
    });
    app.handle_key(Key::Enter);
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    let message = status_message(&app);
    assert!(message.contains("timed out"));
    assert!(message.contains("USB debugging (Security settings)"));
    assert!(message.contains("Device now reports enabled"));
    assert_eq!(
        app.miui_optimization(),
        Some(&Metric::Available(OptimizationValue::Enabled))
    );
    assert_eq!(model.lock().unwrap().optimization, "1");
    assert_eq!(app.screen(), Screen::Miui);
    model.lock().unwrap().clear_rules();

    // Write exits 0 without changing the setting: re-read mismatch is failure.
    model.lock().unwrap().add_rule(Rule {
        needle: "settings put secure miui_optimization".to_string(),
        response: Injected::Output(CommandOutput::success("")),
    });
    app.handle_key(Key::Enter);
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    let message = status_message(&app);
    assert!(message.contains("requested disabled"));
    assert!(message.contains("device reports enabled"));
    assert_eq!(
        app.miui_optimization(),
        Some(&Metric::Available(OptimizationValue::Enabled))
    );
    assert_eq!(model.lock().unwrap().optimization, "1");
    assert_no_reboot(&fake);
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_miui_refresh_inventory_failure_preserves_optimization_and_surfaces_error() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Miui);
    {
        let mut device = model.lock().unwrap();
        device.optimization = "0".to_string();
        device.add_rule(failure_rule(
            "pm list packages --user 0 -3",
            1,
            "inventory refresh exploded",
        ));
    }
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert_eq!(
        app.miui_optimization(),
        Some(&Metric::Available(OptimizationValue::Disabled))
    );
    assert!(
        app.miui_error()
            .is_some_and(|error| error.contains("inventory refresh exploded"))
    );
    assert_eq!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("inventory refresh exploded"));

    model.lock().unwrap().clear_rules();
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert!(app.miui_error().is_none());
    assert_ne!(status_kind(&app), StatusKind::Failure);
    assert_eq!(
        app.miui_optimization(),
        Some(&Metric::Available(OptimizationValue::Disabled))
    );
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_miui_preset_apply_cancel_progress_partial_failure_and_restorable() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Miui);
    app.handle_key(Key::Down); // Ads
    app.handle_key(Key::Down); // GetApps
    assert_eq!(
        app.miui_selected_category(),
        Some(PresetCategory::GetAppsPromos)
    );
    app.handle_key(Key::Enter);
    assert_eq!(app.screen(), Screen::MiuiPreview);
    let preview = app.miui_preview().expect("preview");
    assert_eq!(preview.category, PresetCategory::GetAppsPromos);
    assert_eq!(preview.to_debloat_count(), 2);
    assert_eq!(preview.present_count(), 2);
    assert!(app.miui_apply_available());

    app.handle_key(Key::Enter);
    let dialog = app.confirmation().expect("preset dialog").clone();
    assert!(matches!(
        dialog.action,
        ConfirmAction::ApplyPreset {
            category: PresetCategory::GetAppsPromos,
            ..
        }
    ));
    assert_eq!(dialog.device_serial, SERIAL);
    assert_eq!(
        dialog.packages,
        vec![
            "com.xiaomi.mipicks".to_string(),
            "com.xiaomi.glgm".to_string()
        ]
    );
    for package in ["com.xiaomi.mipicks", "com.xiaomi.glgm"] {
        assert!(dialog.target.contains(package));
    }
    assert!(dialog.target.contains("GetApps"));
    assert!(dialog.consequence.contains("this user only"));
    assert!(dialog.consequence.contains("restored"));
    assert!(dialog.consequence.contains("Apps"));
    let calls_before = fake.recorded_calls().len();
    cancel_dialog_with_esc(&mut app);
    assert_eq!(fake.recorded_calls().len(), calls_before);

    // Partial failure with observable progress for each package.
    model.lock().unwrap().add_rule(failure_rule(
        "pm uninstall --user 0 com.xiaomi.mipicks",
        1,
        "Failure [DELETE_FAILED_INTERNAL_ERROR]",
    ));
    let gate1 = fake.block_next();
    let gate2 = fake.block_next();
    app.handle_key(Key::Enter);
    confirm_dialog(&mut app);
    assert!(gate1.wait_until_called(Duration::from_secs(2)));
    wait_until(&mut app, |app| {
        app.busy_text()
            .is_some_and(|text| text.contains("(1/2)") && text.contains("com.xiaomi.mipicks"))
    });
    let busy_one = app.busy_text().unwrap().to_string();
    assert!(busy_one.contains("Debloating GetApps & promos"));
    assert!(busy_one.contains("com.xiaomi.mipicks"));
    assert!(app.is_busy());
    // Second action is blocked while busy and busy text remains.
    app.handle_key(Key::Enter);
    assert!(app.confirmation().is_none());
    app.handle_key(Key::Char('q'));
    assert!(!app.should_quit());
    assert!(status_message(&app).contains("waiting for action to finish"));
    assert_eq!(app.busy_text(), Some(busy_one.as_str()));
    gate1.release();
    assert!(gate2.wait_until_called(Duration::from_secs(2)));
    wait_until(&mut app, |app| {
        app.busy_text()
            .is_some_and(|text| text.contains("(2/2)") && text.contains("com.xiaomi.glgm"))
    });
    let busy_two = app.busy_text().unwrap().to_string();
    assert!(busy_two.contains("Debloating GetApps & promos"));
    assert!(busy_two.contains("com.xiaomi.glgm"));
    gate2.release();
    wait_idle(&mut app);

    assert_eq!(app.screen(), Screen::MiuiPreview);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    let message = status_message(&app);
    assert!(message.contains("1 succeeded, 1 failed"));
    assert!(message.contains("com.xiaomi.mipicks: failed"));
    assert!(message.contains("DELETE_FAILED_INTERNAL_ERROR"));
    assert!(message.contains("com.xiaomi.glgm: debloated"));
    let inventory = app.apps_inventory().unwrap();
    assert!(inventory.contains_active_system("com.xiaomi.mipicks"));
    assert!(inventory.contains_restorable("com.xiaomi.glgm"));
    assert!(!inventory.contains_active_system("com.xiaomi.glgm"));
    let updated_preview = app.miui_preview().unwrap();
    let mipicks = updated_preview
        .rows
        .iter()
        .find(|row| row.package == "com.xiaomi.mipicks")
        .unwrap();
    assert_eq!(mipicks.state, PreviewState::WillDebloat);
    let glgm = updated_preview
        .rows
        .iter()
        .find(|row| row.package == "com.xiaomi.glgm")
        .unwrap();
    assert_eq!(glgm.state, PreviewState::AlreadyDebloated);

    // Skipped/absent packages send no command.
    let calls = fake.recorded_calls();
    assert!(calls.contains(&shell_call(
        SERIAL,
        &["pm", "uninstall", "--user", "0", "com.xiaomi.mipicks"],
    )));
    assert!(calls.contains(&shell_call(
        SERIAL,
        &["pm", "uninstall", "--user", "0", "com.xiaomi.glgm"],
    )));
    for absent in [
        "com.miui.android.fashiongallery",
        "com.miui.hybrid",
        "com.miui.hybrid.accessory",
    ] {
        assert!(
            !calls
                .iter()
                .any(|call| call.iter().any(|arg| arg == absent)),
            "skipped package {absent} received a command"
        );
    }

    // Restorable visibility in Apps: glgm restorable, failed mipicks still active.
    app.handle_key(Key::Esc);
    assert_eq!(app.screen(), Screen::Miui);
    app.handle_key(Key::Esc);
    assert_eq!(app.screen(), Screen::Main);
    open_main_section(&mut app, MainSection::Apps);
    set_type_filter(&mut app, TypeFilter::Restorable);
    assert!(
        app.apps_matches()
            .iter()
            .any(|entry| entry.package == "com.xiaomi.glgm" && entry.kind == AppKind::Restorable)
    );
    set_type_filter(&mut app, TypeFilter::System);
    assert!(
        app.apps_matches()
            .iter()
            .any(|entry| entry.package == "com.xiaomi.mipicks" && entry.kind == AppKind::System)
    );
    assert_no_reboot(&fake);
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_miui_preview_nothing_to_debloat_disables_apply() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    {
        let mut device = model.lock().unwrap();
        device.system_apps = vec!["com.miui.securitycenter".to_string()];
        device.restorable = vec![
            "com.miui.msa.global".to_string(),
            "com.miui.analytics".to_string(),
        ];
    }
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Miui);
    // Ads & telemetry: all curated packages are restorable or absent.
    app.handle_key(Key::Down);
    app.handle_key(Key::Enter);
    assert_eq!(app.screen(), Screen::MiuiPreview);
    let preview = app.miui_preview().unwrap();
    assert_eq!(preview.to_debloat_count(), 0);
    assert!(!preview.apply_available());
    assert!(!app.miui_apply_available());
    assert!(
        preview
            .rows
            .iter()
            .all(|row| row.package != "com.miui.securitycenter")
    );
    assert!(!app.key_hints_text().contains("apply preset"));
    let calls_before = fake.recorded_calls().len();
    app.handle_key(Key::Enter);
    assert!(app.confirmation().is_none());
    assert!(!app.is_busy());
    assert_eq!(fake.recorded_calls().len(), calls_before);
    app.handle_key(Key::Esc);
    assert_eq!(app.screen(), Screen::Miui);
}

#[test]
fn flows_hyperos_panel_is_read_only_and_all_miui_actions_are_disabled() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    model.lock().unwrap().getprop = HYPEROS_PROPERTIES.to_string();
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    let rom = app.rom_info().unwrap();
    assert_eq!(rom.kind, RomKind::HyperOs);
    assert_eq!(rom.version, "1.0.3.0.UNLMIXM");
    assert_eq!(rom.region, "global");
    assert!(app.miui_read_only());
    assert!(!app.miui_actions_enabled());
    let notice = app.miui_notice().expect("HyperOS notice");
    assert!(notice.contains("unavailable"));
    assert!(notice.contains("read-only"));
    assert!(app.main_sections().contains(&MainSection::Miui));

    let calls_before = fake.recorded_calls().len();
    open_main_section(&mut app, MainSection::Miui);
    assert_eq!(app.screen(), Screen::Miui);
    assert_eq!(fake.recorded_calls().len(), calls_before);
    assert!(!app.is_busy());
    assert!(app.miui_optimization().is_none());
    assert!(!app.key_hints_text().contains("Enter"));
    assert!(!app.key_hints_text().contains("toggle"));

    // Optimization row Enter does nothing.
    app.handle_key(Key::Enter);
    assert!(app.confirmation().is_none());
    assert_eq!(fake.recorded_calls().len(), calls_before);
    // Category row Enter does not open a preview or confirmation.
    app.handle_key(Key::Down);
    app.handle_key(Key::Enter);
    assert_eq!(app.screen(), Screen::Miui);
    assert!(app.miui_preview().is_none());
    assert!(app.confirmation().is_none());
    assert!(!app.is_busy());
    // Refresh sends no command either.
    app.handle_key(Key::Char('R'));
    assert!(!app.is_busy());
    assert_eq!(fake.recorded_calls().len(), calls_before);
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_non_xiaomi_has_no_miui_entry_and_screen_is_unreachable() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    model.lock().unwrap().getprop = NON_XIAOMI_PROPERTIES.to_string();
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    assert_eq!(app.rom_info().unwrap().kind, RomKind::NonXiaomi);
    assert_eq!(
        app.main_sections(),
        vec![MainSection::Apps, MainSection::Optimize]
    );
    for _ in 0..10 {
        app.handle_key(Key::Down);
    }
    assert_eq!(app.main_selection(), 1);
    assert!(!app.key_hints_text().contains("MIUI"));
    app.handle_key(Key::Enter);
    wait_idle(&mut app);
    assert_eq!(app.screen(), Screen::Optimize);
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_miui_detection_failure_shows_unavailable_and_keeps_session_usable() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    model.lock().unwrap().add_rule(failure_rule(
        "getprop",
        1,
        "getprop failed: permission denied",
    ));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    assert_eq!(app.screen(), Screen::Main);
    assert!(app.selected_device().is_some());
    assert!(app.rom_info().is_none());
    assert!(
        app.rom_error()
            .is_some_and(|error| error.contains("permission denied"))
    );
    assert_eq!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("MIUI information unavailable"));
    assert!(status_message(&app).contains("permission denied"));
    assert_eq!(
        app.main_sections(),
        vec![MainSection::Apps, MainSection::Optimize]
    );

    // Rest of session remains usable.
    open_main_section(&mut app, MainSection::Apps);
    assert_eq!(app.screen(), Screen::Apps);
    assert_eq!(app.apps_matches().len(), 10);
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_device_switch_clears_all_device_scoped_state_and_pins_new_serial() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    model.lock().unwrap().devices = format!(
        "List of devices attached\n{SERIAL} device model:Poco_M5s\n{SECOND_SERIAL} device model:Second\n"
    );
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    assert_eq!(app.selected_serial(), Some(SERIAL));

    open_main_section(&mut app, MainSection::Apps);
    search_in_apps(&mut app, "com");
    set_type_filter(&mut app, TypeFilter::System);
    assert!(!app.apps_inventory().is_some_and(|inv| inv.is_empty()));
    app.handle_key(Key::Esc);
    assert_eq!(app.screen(), Screen::Main);

    open_main_section(&mut app, MainSection::Optimize);
    assert!(app.optimize_stats().is_some());
    assert!(app.optimize_tweaks().is_some());
    app.handle_key(Key::Esc);
    assert_eq!(app.screen(), Screen::Main);

    open_main_section(&mut app, MainSection::Miui);
    assert_eq!(app.screen(), Screen::Miui);
    assert!(app.miui_preview().is_none());
    assert!(app.miui_optimization().is_some());
    app.handle_key(Key::Esc);
    assert_eq!(app.screen(), Screen::Main);

    // Change device: all old device-scoped state is cleared.
    app.handle_key(Key::Char('d'));
    assert_eq!(app.screen(), Screen::Picker);
    assert!(app.selected_device().is_none());
    assert!(app.rom_info().is_none());
    assert!(app.apps_inventory().is_none());
    assert_eq!(app.apps_query(), "");
    assert_eq!(app.apps_type_filter(), TypeFilter::All);
    assert_eq!(app.apps_filter_result(), &FilterResult::EmptyInventory);
    assert!(app.apps_error().is_none());
    assert!(app.optimize_stats().is_none());
    assert!(app.optimize_tweaks().is_none());
    assert!(app.optimize_error().is_none());
    assert!(app.miui_optimization().is_none());
    assert!(app.miui_preview().is_none());
    assert!(app.miui_error().is_none());
    assert!(app.confirmation().is_none());
    wait_idle(&mut app);
    assert_eq!(app.picker_devices().len(), 2);

    let calls_before_select = fake.recorded_calls().len();
    select_device_at(&mut app, 1);
    assert_eq!(app.selected_serial(), Some(SECOND_SERIAL));
    assert_eq!(app.apps_inventory(), None);
    assert_eq!(app.optimize_stats(), None);
    assert_eq!(app.optimize_tweaks(), None);
    assert_eq!(app.miui_optimization(), None);
    let after_select = &fake.recorded_calls()[calls_before_select..];
    assert!(!after_select.is_empty());
    for call in after_select {
        if call.first().map(String::as_str) == Some("devices") {
            continue;
        }
        assert_eq!(call.first().map(String::as_str), Some("-s"));
        assert_eq!(call.get(1).map(String::as_str), Some(SECOND_SERIAL));
    }

    open_main_section(&mut app, MainSection::Apps);
    assert_eq!(app.apps_matches().len(), 10);
    let after_switch_calls = &fake.recorded_calls()[calls_before_select..];
    for call in after_switch_calls {
        if call.first().map(String::as_str) == Some("devices") {
            continue;
        }
        assert_eq!(
            call.get(1).map(String::as_str),
            Some(SECOND_SERIAL),
            "old serial used after switch: {call:?}"
        );
    }
}

#[test]
fn flows_busy_blocks_second_actions_and_quit_until_action_finishes() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Optimize);

    let gate = fake.block_next();
    app.handle_key(Key::Char('c'));
    confirm_dialog(&mut app);
    assert!(app.is_busy());
    assert!(gate.wait_until_called(Duration::from_secs(2)));
    app.poll();
    let busy = app.busy_text().expect("busy text").to_string();
    assert!(busy.contains("Trimming app caches"));
    assert!(busy.contains(SERIAL));
    let calls_while_blocked = fake.recorded_calls().len();

    // Every other key is ignored while busy; no dialog or second action starts.
    for key in [
        Key::Char('c'),
        Key::Char('b'),
        Key::Char('x'),
        Key::Char('R'),
        Key::Char('d'),
        Key::Esc,
        Key::Enter,
    ] {
        app.handle_key(key);
        assert!(app.confirmation().is_none());
        assert_eq!(app.screen(), Screen::Optimize);
        assert_eq!(app.busy_text(), Some(busy.as_str()));
        assert_eq!(fake.recorded_calls().len(), calls_while_blocked);
    }

    // Quit is blocked with a visible waiting notice.
    app.handle_key(Key::Char('q'));
    assert!(!app.should_quit());
    assert_eq!(status_kind(&app), StatusKind::Info);
    assert!(status_message(&app).contains("waiting for action to finish"));
    assert_eq!(app.busy_text(), Some(busy.as_str()));

    gate.release();
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Success);
    assert_eq!(app.screen(), Screen::Optimize);
    // A later quit request succeeds after the action finished.
    app.handle_key(Key::Char('q'));
    assert!(app.should_quit());
}

#[test]
fn flows_disconnect_during_action_routes_to_refreshed_picker_without_targeting_other_serial() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    model.lock().unwrap().devices = format!(
        "List of devices attached\n{SERIAL} device model:Poco_M5s\n{SECOND_SERIAL} device model:Second\n"
    );
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Apps);
    assert_eq!(app.selected_app().unwrap().package, "com.android.chrome");

    // Device disappears mid-uninstall and device query now reports only SER2.
    {
        let mut device = model.lock().unwrap();
        device.devices = format!("List of devices attached\n{SECOND_SERIAL} device model:Second\n");
        device.add_rule(failure_rule(
            "pm uninstall --user 0 com.android.chrome",
            1,
            "error: device 'SER1' not found",
        ));
    }
    app.handle_key(Key::Char('u'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);

    assert_eq!(app.screen(), Screen::Picker);
    assert!(app.selected_device().is_none());
    assert!(app.apps_inventory().is_none());
    assert!(app.optimize_stats().is_none());
    assert!(app.optimize_tweaks().is_none());
    assert!(app.rom_info().is_none());
    assert!(app.miui_optimization().is_none());
    assert!(app.confirmation().is_none());
    assert_eq!(status_kind(&app), StatusKind::Failure);
    assert!(status_message(&app).contains("SER1 disconnected"));
    assert_eq!(app.picker_devices().len(), 1);
    assert_eq!(app.picker_devices()[0].serial, SECOND_SERIAL);

    let calls = fake.recorded_calls();
    // No command was ever sent to the other serial; no retry of the mutation.
    assert!(
        !calls
            .iter()
            .any(|call| call.first().map(String::as_str) == Some("-s")
                && call.get(1).map(String::as_str) == Some(SECOND_SERIAL)),
        "command was sent to another device after disconnect: {calls:?}"
    );
    assert!(
        calls
            .iter()
            .filter(|call| call.iter().any(|arg| arg == "com.android.chrome")
                && call.iter().any(|arg| arg == "uninstall"))
            .count()
            == 1,
        "failed mutation must not be retried"
    );
    // The picker was refreshed after the disconnect.
    assert_eq!(
        calls.last(),
        Some(&vec!["devices".to_string(), "-l".to_string()])
    );
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_app_mutations_report_success_with_refresh_failure_warning() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Apps);

    model.lock().unwrap().add_rule(failure_rule(
        "pm list packages --user 0 -3",
        1,
        "refresh exploded",
    ));
    assert_eq!(app.selected_app().unwrap().package, "com.android.chrome");
    app.handle_key(Key::Char('u'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Success);
    let message = status_message(&app);
    assert!(message.contains("Uninstalled com.android.chrome"));
    assert!(message.contains("refreshing the app list failed"));
    assert!(message.contains("refresh exploded"));
    assert!(!message.contains("Failed to uninstall"));
    assert!(
        app.apps_error()
            .is_some_and(|error| error.contains("refresh exploded"))
    );

    model.lock().unwrap().clear_rules();
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert!(app.apps_error().is_none());
    assert!(
        !app.apps_inventory()
            .unwrap()
            .contains_user_app("com.android.chrome")
    );

    // Debloat succeeds but refresh fails.
    search_in_apps(&mut app, "com.miui.notes");
    model.lock().unwrap().add_rule(failure_rule(
        "pm list packages --user 0 -3",
        1,
        "refresh exploded 2",
    ));
    app.handle_key(Key::Char('u'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Success);
    let message = status_message(&app);
    assert!(message.contains("Debloated com.miui.notes"));
    assert!(message.contains("refresh exploded 2"));
    assert!(!message.contains("Failed to debloat"));
    assert!(
        app.apps_error()
            .is_some_and(|error| error.contains("refresh exploded 2"))
    );
    model.lock().unwrap().clear_rules();
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert!(app.apps_error().is_none());

    // Restore succeeds but refresh fails.
    search_in_apps(&mut app, "com.miui.fm");
    assert_eq!(app.selected_app().unwrap().kind, AppKind::Restorable);
    model.lock().unwrap().add_rule(failure_rule(
        "pm list packages --user 0 -3",
        1,
        "refresh exploded 3",
    ));
    app.handle_key(Key::Char('r'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Success);
    let message = status_message(&app);
    assert!(message.contains("Restored com.miui.fm"));
    assert!(message.contains("refresh exploded 3"));
    assert!(!message.contains("Failed to restore"));
    assert!(
        app.apps_error()
            .is_some_and(|error| error.contains("refresh exploded 3"))
    );
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_app_mutation_success_refresh_disconnect_routes_picker_with_success_warning() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Apps);
    model.lock().unwrap().devices =
        format!("List of devices attached\n{SECOND_SERIAL} device model:Second\n");
    model.lock().unwrap().add_rule(failure_rule(
        "pm list packages --user 0 -3",
        1,
        "error: device 'SER1' not found",
    ));
    app.handle_key(Key::Char('u'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(app.screen(), Screen::Picker);
    assert!(app.selected_device().is_none());
    assert_eq!(status_kind(&app), StatusKind::Failure);
    let message = status_message(&app);
    assert!(message.contains("Uninstalled com.android.chrome"));
    assert!(message.contains("refreshing the app list failed"));
    assert!(message.contains("SER1"));
    assert!(!message.contains("Failed to uninstall"));
    assert_eq!(
        fake.recorded_calls().last(),
        Some(&vec!["devices".to_string(), "-l".to_string()])
    );
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_trim_caches_success_stats_refresh_failure_reports_both() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Optimize);
    model.lock().unwrap().add_rule(Rule {
        needle: "df -k /data".to_string(),
        response: Injected::Error(AdbError::Timeout {
            command: "df -k /data".to_string(),
            timeout: Duration::from_secs(5),
        }),
    });
    app.handle_key(Key::Char('c'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(app.screen(), Screen::Optimize);
    let message = status_message(&app);
    assert!(message.contains("App caches trimmed"));
    assert!(message.contains("timed out"));
    assert!(!message.contains("Failed to trim caches"));
    assert!(
        fake.recorded_calls()
            .iter()
            .any(|call| { call == &shell_call(SERIAL, &["pm", "trim-caches", "999G"]) })
    );
    let stats = app.optimize_stats().unwrap();
    assert!(matches!(
        &stats.storage,
        Metric::Unavailable(error) if error.contains("timed out")
    ));
    assert!(matches!(
        &stats.memory,
        Metric::Unavailable(error) if error.contains("timed out")
    ));
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_trim_caches_success_stats_refresh_disconnect_routes_picker_with_success() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Optimize);
    model.lock().unwrap().add_rule(failure_rule(
        "df -k /data",
        1,
        "adb: error: device 'SER1' not found",
    ));
    app.handle_key(Key::Char('c'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(app.screen(), Screen::Picker);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    let message = status_message(&app);
    assert!(message.contains("App caches trimmed"));
    assert!(message.contains("refreshing storage stats failed"));
    assert!(message.contains("SER1"));
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_tweak_change_success_reread_failure_and_mismatch() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Optimize);

    model.lock().unwrap().add_rule(Rule {
        needle: "settings get global window_animation_scale".to_string(),
        response: Injected::Error(AdbError::Timeout {
            command: "-s SER1 shell settings get global window_animation_scale".to_string(),
            timeout: Duration::from_secs(5),
        }),
    });
    app.handle_key(Key::Enter);
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    let message = status_message(&app);
    assert!(message.contains("write succeeded"));
    assert!(message.contains("timed out"));
    assert!(matches!(
        app.optimize_tweaks().unwrap().window_animation_scale,
        Metric::Unavailable(ref error) if error.contains("timed out")
    ));
    model.lock().unwrap().clear_rules();

    // Write exits 0 but the device ignores it: re-read mismatch is failure.
    model
        .lock()
        .unwrap()
        .tweaks
        .insert("window_animation_scale".to_string(), "1".to_string());
    model.lock().unwrap().add_rule(Rule {
        needle: "settings put global window_animation_scale".to_string(),
        response: Injected::Output(CommandOutput::success("")),
    });
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert_eq!(
        app.optimize_tweaks().unwrap().window_animation_scale,
        Metric::Available(TweakValue::AnimationScale(1.0))
    );
    app.handle_key(Key::Enter);
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    let message = status_message(&app);
    assert!(message.contains("requested 0x"));
    assert!(message.contains("device reports 1x"));
    assert_eq!(
        app.optimize_tweaks().unwrap().window_animation_scale,
        Metric::Available(TweakValue::AnimationScale(1.0))
    );
    assert_no_reboot(&fake);
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_tweak_change_write_failure_reread_error_reports_both_and_unavailable() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (_fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Optimize);
    model.lock().unwrap().add_rule(failure_rule(
        "settings put global window_animation_scale",
        1,
        "write denied",
    ));
    model.lock().unwrap().add_rule(Rule {
        needle: "settings get global window_animation_scale".to_string(),
        response: Injected::Error(AdbError::Timeout {
            command: "get".to_string(),
            timeout: Duration::from_secs(5),
        }),
    });
    app.handle_key(Key::Enter);
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    let message = status_message(&app);
    assert!(message.contains("write denied"));
    assert!(message.contains("re-read failed"));
    assert!(message.contains("timed out"));
    assert!(matches!(
        app.optimize_tweaks().unwrap().window_animation_scale,
        Metric::Unavailable(ref error) if error.contains("timed out")
    ));
}

#[test]
fn flows_tweak_change_hard_write_disconnect_does_not_claim_write_succeeded() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (_fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Optimize);
    model.lock().unwrap().add_rule(failure_rule(
        "settings put global window_animation_scale",
        1,
        "adb: error: device 'SER1' not found",
    ));
    app.handle_key(Key::Enter);
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(app.screen(), Screen::Picker);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    let message = status_message(&app);
    assert!(message.contains("Failed to change"), "message: {message}");
    assert!(!message.contains("write succeeded"), "message: {message}");
    assert!(
        app.selected_device().is_none() && app.optimize_tweaks().is_none(),
        "device-scoped state should be cleared after disconnect"
    );
}

#[test]
fn flows_reset_tweaks_reread_failure_keeps_write_failures_and_mismatch_is_failure() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Optimize);

    model.lock().unwrap().add_rule(failure_rule(
        "settings put global always_finish_activities",
        1,
        "write denied",
    ));
    model.lock().unwrap().add_rule(Rule {
        needle: "settings get global window_animation_scale".to_string(),
        response: Injected::Error(AdbError::Timeout {
            command: "get".to_string(),
            timeout: Duration::from_secs(5),
        }),
    });
    app.handle_key(Key::Char('x'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    let message = status_message(&app);
    assert!(message.contains("Don't keep activities"));
    assert!(message.contains("write denied"));
    assert!(message.contains("re-read failed"));
    assert!(message.contains("timed out"));
    assert!(matches!(
        app.optimize_tweaks().unwrap().window_animation_scale,
        Metric::Unavailable(ref error) if error.contains("timed out")
    ));
    assert_eq!(
        app.optimize_tweaks().unwrap().dont_keep_activities,
        Metric::Available(TweakValue::Off)
    );

    // A write accepted with exit 0 but re-read not matching defaults fails.
    let model2 = Arc::new(Mutex::new(DeviceModel::miui()));
    let (_fake2, mut app2) = make_app(&model2);
    select_device_at(&mut app2, 0);
    open_main_section(&mut app2, MainSection::Optimize);
    model2
        .lock()
        .unwrap()
        .tweaks
        .insert("always_finish_activities".to_string(), "1".to_string());
    model2.lock().unwrap().add_rule(Rule {
        needle: "settings put global always_finish_activities".to_string(),
        response: Injected::Output(CommandOutput::success("")),
    });
    app2.handle_key(Key::Char('x'));
    confirm_dialog(&mut app2);
    wait_idle(&mut app2);
    assert_eq!(status_kind(&app2), StatusKind::Failure);
    let message = status_message(&app2);
    assert!(message.contains("Don't keep activities"));
    assert!(message.contains("instead of default"));
    assert_eq!(
        app2.optimize_tweaks().unwrap().dont_keep_activities,
        Metric::Available(TweakValue::On)
    );
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_miui_preset_apply_refresh_failure_reports_summary_and_known_state() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Miui);
    app.handle_key(Key::Down);
    app.handle_key(Key::Down);
    app.handle_key(Key::Enter);
    assert_eq!(app.screen(), Screen::MiuiPreview);
    assert_eq!(
        app.miui_preview().unwrap().packages_to_debloat(),
        vec!["com.xiaomi.mipicks", "com.xiaomi.glgm"]
    );
    model.lock().unwrap().add_rule(failure_rule(
        "pm list packages --user 0 -3",
        1,
        "post-apply refresh exploded",
    ));
    app.handle_key(Key::Enter);
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(app.screen(), Screen::MiuiPreview);
    assert_eq!(status_kind(&app), StatusKind::Failure);
    let message = status_message(&app);
    assert!(message.contains("2 succeeded, 0 failed"));
    assert!(message.contains("com.xiaomi.mipicks: debloated"));
    assert!(message.contains("com.xiaomi.glgm: debloated"));
    assert!(message.contains("Refreshing the app list failed"));
    assert!(message.contains("post-apply refresh exploded"));
    assert!(!message.contains("Failed to apply MIUI preset"));
    assert!(
        app.apps_error()
            .is_some_and(|error| error.contains("post-apply refresh exploded"))
    );
    let inventory = app.apps_inventory().unwrap();
    assert!(!inventory.contains_active_system("com.xiaomi.mipicks"));
    assert!(!inventory.contains_active_system("com.xiaomi.glgm"));
    assert!(inventory.contains_restorable("com.xiaomi.mipicks"));
    assert!(inventory.contains_restorable("com.xiaomi.glgm"));

    model.lock().unwrap().clear_rules();
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert!(app.apps_error().is_none());
    assert_ne!(status_kind(&app), StatusKind::Failure);
    assert_no_reboot(&fake);
    assert_pinned_to(&fake, SERIAL);
}

#[test]
fn flows_miui_preset_apply_disconnect_mid_apply_keeps_partial_summary_and_routes_picker() {
    let mut device = DeviceModel::miui();
    device.system_apps.push("com.miui.msa.global".to_string());
    device
        .system_apps
        .push("com.miui.systemAdSolution".to_string());
    let model = Arc::new(Mutex::new(device));
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    open_main_section(&mut app, MainSection::Miui);
    app.handle_key(Key::Down);
    app.handle_key(Key::Enter);
    assert_eq!(app.screen(), Screen::MiuiPreview);
    assert_eq!(
        app.miui_preview().unwrap().category,
        PresetCategory::AdsTelemetry
    );
    {
        let mut device = model.lock().unwrap();
        device.devices = format!("List of devices attached\n{SECOND_SERIAL} device model:Second\n");
        device.add_rule(failure_rule(
            "pm uninstall --user 0 com.miui.analytics",
            1,
            "error: device 'SER1' not found",
        ));
    }
    app.handle_key(Key::Enter);
    confirm_dialog(&mut app);
    wait_idle(&mut app);
    assert_eq!(app.screen(), Screen::Picker);
    assert!(app.selected_device().is_none());
    assert_eq!(status_kind(&app), StatusKind::Failure);
    let message = status_message(&app);
    assert!(message.contains("1 succeeded, 1 failed"));
    assert!(message.contains("com.miui.msa.global: debloated"));
    assert!(message.contains("com.miui.analytics: failed"));
    assert!(message.contains("com.miui.systemAdSolution: not attempted"));
    assert!(message.contains("SER1"));
    assert!(!message.contains("Failed to apply MIUI preset"));
    let calls = fake.recorded_calls();
    let uninstall_count = calls
        .iter()
        .filter(|call| {
            call.iter().any(|arg| arg == "uninstall")
                && call
                    .iter()
                    .any(|arg| arg.starts_with("com.xiaomi.") || arg.starts_with("com.miui."))
        })
        .count();
    assert_eq!(
        uninstall_count, 2,
        "remaining packages must not be attempted"
    );
    assert_eq!(
        calls.last(),
        Some(&vec!["devices".to_string(), "-l".to_string()])
    );
    assert!(
        !calls.iter().any(|call| {
            call.first().map(String::as_str) == Some("-s")
                && call.get(1).map(String::as_str) == Some(SECOND_SERIAL)
        }),
        "no command may target the other device: {calls:?}"
    );
    assert_no_reboot(&fake);
}

#[test]
fn flows_nonzero_user_id_pins_user_and_serial_for_all_operations() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    model.lock().unwrap().user_id = "10".to_string();
    let (fake, mut app) = make_app(&model);
    select_device_at(&mut app, 0);
    assert_eq!(app.selected_device().unwrap().user_id, 10);

    open_main_section(&mut app, MainSection::Apps);
    assert_eq!(app.screen(), Screen::Apps);

    // Uninstall user app.
    assert_eq!(app.selected_app().unwrap().package, "com.android.chrome");
    app.handle_key(Key::Char('u'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);

    // Debloat system app.
    search_in_apps(&mut app, "com.miui.notes");
    app.handle_key(Key::Char('u'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);

    // Restore system app.
    search_in_apps(&mut app, "com.miui.fm");
    assert_eq!(app.selected_app().unwrap().kind, AppKind::Restorable);
    app.handle_key(Key::Char('r'));
    confirm_dialog(&mut app);
    wait_idle(&mut app);

    // Curated preset apply.
    app.handle_key(Key::Esc);
    assert_eq!(app.screen(), Screen::Main);
    open_main_section(&mut app, MainSection::Miui);
    app.handle_key(Key::Down);
    app.handle_key(Key::Down);
    app.handle_key(Key::Enter);
    assert_eq!(app.screen(), Screen::MiuiPreview);
    app.handle_key(Key::Enter);
    confirm_dialog(&mut app);
    wait_idle(&mut app);

    let calls = fake.recorded_calls();
    let expected = [
        shell_call(
            SERIAL,
            &["pm", "uninstall", "--user", "10", "com.android.chrome"],
        ),
        shell_call(
            SERIAL,
            &["pm", "uninstall", "--user", "10", "com.miui.notes"],
        ),
        shell_call(
            SERIAL,
            &[
                "cmd",
                "package",
                "install-existing",
                "--user",
                "10",
                "com.miui.fm",
            ],
        ),
        shell_call(
            SERIAL,
            &["pm", "uninstall", "--user", "10", "com.xiaomi.mipicks"],
        ),
        shell_call(
            SERIAL,
            &["pm", "uninstall", "--user", "10", "com.xiaomi.glgm"],
        ),
    ];
    for command in &expected {
        assert!(
            calls.contains(command),
            "missing expected command {command:?}; calls: {calls:?}"
        );
    }
    let listing_calls: Vec<_> = calls
        .iter()
        .filter(|call| call.iter().any(|arg| arg == "pm") && call.iter().any(|arg| arg == "list"))
        .collect();
    assert!(!listing_calls.is_empty());
    let mut saw_user = false;
    for call in &calls {
        for (index, arg) in call.iter().enumerate() {
            if arg == "--user" {
                saw_user = true;
                assert_eq!(
                    call.get(index + 1).map(String::as_str),
                    Some("10"),
                    "command used wrong user id: {call:?}"
                );
            }
        }
    }
    assert!(saw_user);
    assert_pinned_to(&fake, SERIAL);
    assert_no_reboot(&fake);
}
