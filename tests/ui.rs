mod support;

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::{Buffer, Cell};
use ratatui::style::Color;

use android_maintenance::adb::{AdbError, AdbRunner, CommandOutput};
use android_maintenance::app::{App, HYPEROS_READ_ONLY_NOTICE, Key, MainSection, Screen};
use android_maintenance::device::{EMPTY_DEVICES_TEXT, UNAUTHORIZED_GUIDANCE};
use android_maintenance::ui::{self, TOO_SMALL_HEADING, TerminalGuard};
use support::FakeAdb;

const SERIAL: &str = "SER1";
const STORAGE: &str = "Filesystem 1K-blocks Used Available Use% Mounted on\n/dev/block/dm-1 1000000 400000 600000 40% /data\n";
const MEMORY: &str = "MemTotal: 8000000 kB\nMemAvailable: 3000000 kB\n";
const MIUI_PROPERTIES: &str =
    "[ro.miui.ui.version.name]: [V14.0.2.0.TMMMIXM]\n[ro.miui.build.region]: [global]\n";
const HYPEROS_PROPERTIES: &str = "[ro.mi.os.version.name]: [1.0.3.0.UNLMIXM]\n[ro.miui.ui.version.name]: [V14.0]\n[ro.miui.region]: [global]\n";
const NON_XIAOMI_PROPERTIES: &str = "[ro.build.version.release]: [14]\n";

enum Injected {
    Output(CommandOutput),
    Error(AdbError),
}

struct Rule {
    needle: String,
    response: Injected,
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
                "List of devices attached\n{SERIAL} device model:Poco_M5s\nSER2 unauthorized model:Other\n"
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
            storage_output: STORAGE.to_string(),
            memory_output: MEMORY.to_string(),
        }
    }

    fn hyperos() -> Self {
        let mut model = Self::miui();
        model.getprop = HYPEROS_PROPERTIES.to_string();
        model
    }

    fn non_xiaomi() -> Self {
        let mut model = Self::miui();
        model.getprop = NON_XIAOMI_PROPERTIES.to_string();
        model
    }

    fn add_rule(&mut self, needle: &str, response: Injected) {
        self.rules.push(Rule {
            needle: needle.to_string(),
            response,
        });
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
                if let Some(index) = self.system_apps.iter().position(|p| *p == package) {
                    self.system_apps.remove(index);
                    self.restorable.push(package);
                    CommandOutput::success("Success\n")
                } else if let Some(index) = self.user_apps.iter().position(|p| *p == package) {
                    self.user_apps.remove(index);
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
            ["pm", "trim-caches", "999G"] => CommandOutput::success("Success\n"),
            ["am", "kill-all"] => CommandOutput::success(""),
            ["df", "-k", "/data"] => CommandOutput::success(self.storage_output.clone()),
            ["cat", "/proc/meminfo"] => CommandOutput::success(self.memory_output.clone()),
            _ => CommandOutput::success(""),
        };
        Ok(out)
    }
}

fn package_lines(packages: &[String]) -> String {
    packages
        .iter()
        .map(|package| format!("package:{package}\n"))
        .collect()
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

fn select_first_device(app: &mut App) {
    app.handle_key(Key::Enter);
    wait_idle(app);
    assert_eq!(app.screen(), Screen::Main);
}

fn open_section(app: &mut App, section: MainSection) {
    let sections = app.main_sections();
    let index = sections
        .iter()
        .position(|candidate| *candidate == section)
        .unwrap_or_else(|| panic!("section {section:?} unavailable"));
    for _ in 0..10 {
        app.handle_key(Key::Up);
    }
    for _ in 0..index {
        app.handle_key(Key::Down);
    }
    app.handle_key(Key::Enter);
    wait_idle(app);
}

fn draw(app: &App, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|frame| ui::render(frame, app)).unwrap();
    terminal.backend().buffer().clone()
}

fn buffer_lines(buf: &Buffer) -> Vec<String> {
    (0..buf.area.height)
        .map(|y| {
            let mut line = String::new();
            for x in 0..buf.area.width {
                line.push_str(buf[(x, y)].symbol());
            }
            line.trim_end().to_string()
        })
        .collect()
}

fn buffer_text(buf: &Buffer) -> String {
    buffer_lines(buf).join("\n")
}

fn rendered(app: &App, width: u16, height: u16) -> String {
    buffer_text(&draw(app, width, height))
}

#[track_caller]
fn assert_contains(text: &str, needle: &str) {
    assert!(
        text.contains(needle),
        "expected rendered output to contain {needle:?}\n--- output ---\n{text}\n--------------"
    );
}

#[track_caller]
fn assert_not_contains(text: &str, needle: &str) {
    assert!(
        !text.contains(needle),
        "expected rendered output NOT to contain {needle:?}\n--- output ---\n{text}\n--------------"
    );
}

fn flat_text(buf: &Buffer) -> String {
    buffer_lines(buf)
        .iter()
        .map(|line| line.trim().trim_matches('│').trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn panel_text(buf: &Buffer) -> String {
    let mut parts = Vec::new();
    for line in buffer_lines(buf) {
        if let (Some(start), Some(end)) = (line.find('│'), line.rfind('│'))
            && end > start
        {
            parts.push(line[start + '│'.len_utf8()..end].trim().to_string());
        }
    }
    parts.join(" ")
}

fn find_cell<'a>(buf: &'a Buffer, needle: &str) -> Option<&'a Cell> {
    let lines = buffer_lines(buf);
    for (y, line) in lines.iter().enumerate() {
        if let Some(byte_index) = line.find(needle) {
            let x = line[..byte_index].chars().count() as u16;
            if x < buf.area.width {
                return Some(&buf[(x, y as u16)]);
            }
        }
    }
    None
}

#[test]
fn ui_renders_picker_devices_guidance_empty_and_error() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (_fake, mut app) = make_app(&model);
    let buf = draw(&app, 100, 30);
    let text = buffer_text(&buf);
    assert_contains(&text, "Android Maintenance - Device picker");
    assert_contains(&text, "SER1 [device] model: Poco_M5s");
    assert_contains(&text, "SER2 [unauthorized] model: Other");
    assert_contains(&text, "Up/Down or k/j: select device");
    assert_contains(&text, "Enter: connect to device");
    assert_contains(&text, "R: refresh devices");
    assert_contains(&text, "q: quit");
    let selected = find_cell(&buf, "> SER1").expect("selected device row");
    assert_eq!(selected.bg, Color::Blue);

    app.handle_key(Key::Down);
    let text = rendered(&app, 100, 30);
    assert_contains(&text, UNAUTHORIZED_GUIDANCE);

    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    model.lock().unwrap().devices = "List of devices attached\n".to_string();
    let (_fake, app) = make_app(&model);
    let text = rendered(&app, 100, 30);
    assert_contains(&text, EMPTY_DEVICES_TEXT);

    let mut model = DeviceModel::miui();
    model.add_rule(
        "devices -l",
        Injected::Output(CommandOutput::failure(1, "adb server error detail")),
    );
    let model = Arc::new(Mutex::new(model));
    let (_fake, app) = make_app(&model);
    let text = rendered(&app, 100, 30);
    assert_contains(&text, "Error:");
    assert_contains(&text, "adb server error detail");
    assert_contains(&text, "Press R to refresh devices.");
}

#[test]
fn ui_renders_main_sections_and_rom_detection() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    let text = rendered(&app, 120, 30);
    assert_contains(&text, "Device: SER1 (Poco_M5s)");
    assert_contains(&text, "Apps - ");
    assert_contains(&text, "Optimize - ");
    assert_contains(&text, "MIUI - ");
    assert_contains(&text, "MIUI V14.0.2.0.TMMMIXM | Region: global");
    assert_contains(&text, "Enter: open section");
    assert_contains(&text, "d: change device");
    assert_contains(&text, "q: quit");

    let model = Arc::new(Mutex::new(DeviceModel::non_xiaomi()));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    let text = rendered(&app, 120, 30);
    assert_contains(&text, "Device: SER1 (Poco_M5s)");
    assert_contains(&text, "Apps - ");
    assert_contains(&text, "Optimize - ");
    assert_contains(&text, "Detected ROM: Non-Xiaomi");
    assert_not_contains(&text, "MIUI - ");
    assert_eq!(app.main_sections().len(), 2);

    let model = Arc::new(Mutex::new(DeviceModel::hyperos()));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    let text = rendered(&app, 120, 30);
    assert_contains(&text, "MIUI - ");
    assert_contains(&text, "HyperOS 1.0.3.0.UNLMIXM");
}

#[test]
fn ui_renders_apps_filter_editing_empty_and_no_matches() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Apps);
    let buf = draw(&app, 120, 30);
    let text = buffer_text(&buf);
    assert_contains(&text, "Device: SER1");
    assert_contains(&text, "Search: \"\" | Type: all | Matches: 10/10");
    assert_contains(&text, "com.android.chrome [user]");
    assert_contains(&text, "com.miui.notes [system]");
    assert_contains(&text, "com.example.old [restorable]");
    assert_contains(&text, "Up/Down or k/j: select app");
    assert_contains(&text, "/: search");
    assert_contains(&text, "t: cycle type filter");
    assert_contains(&text, "u: uninstall user app / debloat system app");
    assert_contains(&text, "r: restore debloated app");
    assert_contains(&text, "R: refresh inventory");
    assert_contains(&text, "Esc: back");
    let selected = find_cell(&buf, "> com.android.chrome [user]").expect("selected app row");
    assert_eq!(selected.bg, Color::Blue);

    app.handle_key(Key::Char('/'));
    let text = rendered(&app, 120, 30);
    assert_contains(&text, "EDITING search");
    assert_contains(&text, "Search: \"\"_");
    assert_contains(&text, "Enter/Esc: finish search");
    assert_contains(&text, "Backspace: delete character");
    for ch in "chrome".chars() {
        app.handle_key(Key::Char(ch));
    }
    let text = rendered(&app, 120, 30);
    assert_contains(&text, "Search: \"chrome\"_ | Type: all | Matches: 1/10");
    assert_contains(&text, "com.android.chrome [user]");
    assert_not_contains(&text, "com.chat.app");
    app.handle_key(Key::Enter);
    let text = rendered(&app, 120, 30);
    assert_not_contains(&text, "EDITING search");
    assert_contains(&text, "Search: \"chrome\" | Type: all | Matches: 1/10");

    app.handle_key(Key::Char('t'));
    app.handle_key(Key::Char('t'));
    let text = rendered(&app, 120, 30);
    assert_contains(&text, "Type: system | Matches: 0/10");
    assert_contains(&text, "No apps match the current search/type filter");
    assert_contains(&text, "inventory is not empty");
    assert_contains(&text, "10 apps total");

    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    {
        let mut device = model.lock().unwrap();
        device.user_apps.clear();
        device.system_apps.clear();
        device.restorable.clear();
    }
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Apps);
    let text = rendered(&app, 120, 30);
    assert_contains(&text, "Matches: 0/0");
    assert_contains(&text, "Inventory is empty");
    assert_not_contains(&text, "No apps match");
}

#[test]
fn ui_renders_apps_error_instead_of_empty_inventory() {
    let mut model = DeviceModel::miui();
    model.add_rule(
        "pm list packages --user 0 -3",
        Injected::Output(CommandOutput::failure(1, "inventory failure detail")),
    );
    let model = Arc::new(Mutex::new(model));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Apps);
    let text = rendered(&app, 140, 32);
    assert_contains(&text, "Error:");
    assert_contains(&text, "inventory failure detail");
    assert_contains(&text, "Press R to retry loading the app inventory.");
    assert_contains(&text, "[FAILURE]");
    assert_not_contains(&text, "Inventory is empty");
}

#[test]
fn ui_renders_optimize_stats_tweaks_and_unavailable_errors() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Optimize);
    let buf = draw(&app, 140, 34);
    let text = buffer_text(&buf);
    assert_contains(&text, "Device: SER1");
    assert_contains(
        &text,
        "Storage: total 976.6 MB, used 390.6 MB, available 585.9 MB",
    );
    assert_contains(&text, "RAM: total 7.6 GB");
    assert_contains(&text, "used 4.8 GB");
    assert_contains(&text, "available 2.9 GB");
    assert_contains(&text, "Window animation scale (window_animation_scale): 1x");
    assert_contains(
        &text,
        "Transition animation scale (transition_animation_scale): 0.5x",
    );
    assert_contains(
        &text,
        "Animator duration scale (animator_duration_scale): 0x",
    );
    assert_contains(
        &text,
        "Stay awake while charging (stay_on_while_plugged_in): On",
    );
    assert_contains(
        &text,
        "Don't keep activities (always_finish_activities): Off",
    );
    assert_contains(&text, "c: trim caches");
    assert_contains(&text, "b: stop background apps");
    assert_contains(&text, "x: reset tweaks");
    assert_contains(&text, "Enter: change tweak");
    let selected = find_cell(&buf, "> Window animation scale").expect("selected tweak row");
    assert_eq!(selected.bg, Color::Blue);

    let mut model = DeviceModel::miui();
    model.storage_output = "garbage output".to_string();
    model.memory_output = "MemTotal: 100 kB\n".to_string();
    model.tweaks.remove("window_animation_scale");
    let model = Arc::new(Mutex::new(model));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Optimize);
    let text = rendered(&app, 160, 34);
    assert_contains(
        &text,
        "Storage: unavailable - failed to parse df -k /data output",
    );
    assert_contains(&text, "garbage output");
    assert_contains(
        &text,
        "RAM: unavailable - failed to parse cat /proc/meminfo output",
    );
    assert_contains(
        &text,
        "Window animation scale (window_animation_scale): unavailable - ",
    );
    assert_contains(&text, "[not editable]");
}

#[test]
fn ui_renders_optimize_refresh_error() {
    let mut model = DeviceModel::miui();
    model.add_rule(
        "df -k /data",
        Injected::Error(AdbError::Timeout {
            command: "-s SER1 shell df -k /data".to_string(),
            timeout: Duration::from_secs(5),
        }),
    );
    let model = Arc::new(Mutex::new(model));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Optimize);
    let text = rendered(&app, 140, 34);
    assert_contains(&text, "Error:");
    assert_contains(&text, "timed out");
    assert_contains(&text, "Press R to refresh.");
    assert_contains(&text, "[FAILURE]");
}

#[test]
fn ui_renders_miui_panel_states_and_hyperos_read_only() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Miui);
    let text = rendered(&app, 140, 34);
    assert_contains(&text, "Device: SER1");
    assert_contains(&text, "ROM: MIUI V14.0.2.0.TMMMIXM | Region: global");
    assert_contains(&text, "MIUI Optimization: enabled");
    assert_contains(&text, "Ads & telemetry - 1 present, 1 to debloat");
    assert_contains(&text, "GetApps & promos - 2 present, 2 to debloat");
    assert_contains(&text, "Optional stock apps - 2 present, 1 to debloat");
    assert_contains(&text, "Enter: toggle MIUI Optimization / open preview");
    assert_contains(&text, "R: refresh");

    model.lock().unwrap().optimization = "0".to_string();
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    let text = rendered(&app, 140, 34);
    assert_contains(&text, "MIUI Optimization: disabled");

    model.lock().unwrap().optimization = "unexpected".to_string();
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    let text = rendered(&app, 160, 34);
    assert_contains(
        &text,
        "MIUI Optimization: unavailable - Unexpected MIUI Optimization value",
    );
    assert_contains(&text, "[toggle disabled]");

    // A refresh failure shows an error with a retry hint.
    model.lock().unwrap().add_rule(
        "settings get secure miui_optimization",
        Injected::Error(AdbError::Timeout {
            command: "-s SER1 shell settings get secure miui_optimization".to_string(),
            timeout: Duration::from_secs(5),
        }),
    );
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    let text = rendered(&app, 160, 34);
    assert_contains(&text, "Error:");
    assert_contains(&text, "timed out");
    assert_contains(&text, "Press R to retry refreshing MIUI information.");

    // HyperOS is detected and kept read-only with all actions disabled.
    let model = Arc::new(Mutex::new(DeviceModel::hyperos()));
    let (fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Miui);
    let text = rendered(&app, 160, 34);
    assert_contains(&text, "ROM: HyperOS 1.0.3.0.UNLMIXM | Region: global");
    assert_contains(&text, HYPEROS_READ_ONLY_NOTICE);
    assert_contains(&text, "MIUI Optimization: disabled on HyperOS (read-only)");
    assert_contains(
        &text,
        "Ads & telemetry - 0 present, 0 to debloat [disabled on HyperOS]",
    );
    assert_contains(&text, "Esc: back");
    assert_not_contains(&text, "Enter: toggle MIUI Optimization");
    assert_not_contains(&text, "R: refresh");

    let calls_before_enter = fake.recorded_calls().len();
    app.handle_key(Key::Down);
    app.handle_key(Key::Enter);
    app.handle_key(Key::Char('R'));
    wait_idle(&mut app);
    assert_eq!(app.screen(), Screen::Miui);
    assert!(app.confirmation().is_none());
    assert_eq!(fake.recorded_calls().len(), calls_before_enter);
    assert!(
        !fake
            .recorded_calls()
            .iter()
            .any(|call| call.iter().any(|arg| arg == "miui_optimization"))
    );
}

#[test]
fn ui_renders_miui_preview_states_and_apply_availability() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Miui);

    // GetApps & promos (selection index 2).
    app.handle_key(Key::Down);
    app.handle_key(Key::Down);
    app.handle_key(Key::Enter);
    wait_idle(&mut app);
    assert_eq!(app.screen(), Screen::MiuiPreview);
    let text = rendered(&app, 140, 34);
    assert_contains(&text, "Device: SER1");
    assert_contains(&text, "Category: GetApps & promos");
    assert_contains(&text, "Present: 2 | Will debloat: 2 | Already debloated: 0");
    assert_contains(&text, "com.xiaomi.mipicks (GetApps) - will debloat");
    assert_contains(
        &text,
        "com.xiaomi.glgm (Games (Game Center)) - will debloat",
    );
    assert_contains(
        &text,
        "com.miui.android.fashiongallery (Wallpaper Carousel) - not on this device (skipped)",
    );
    assert_contains(&text, "Apply available");
    assert_contains(&text, "Enter: apply preset");
    assert_contains(&text, "Esc: back to MIUI");

    // Optional stock apps has active, restorable and absent packages.
    app.handle_key(Key::Esc);
    wait_idle(&mut app);
    app.handle_key(Key::Char('j'));
    app.handle_key(Key::Enter);
    wait_idle(&mut app);
    let text = rendered(&app, 140, 34);
    assert_contains(&text, "Category: Optional stock apps");
    assert_contains(&text, "com.miui.notes (Mi Notes) - will debloat");
    assert_contains(
        &text,
        "com.miui.fm (Mi FM radio) - already debloated (skipped)",
    );
    assert_contains(
        &text,
        "com.miui.weather2 (Mi Weather) - not on this device (skipped)",
    );
    assert_contains(&text, "Apply available");

    // A category with nothing active shows apply unavailable and ignores Enter.
    let mut empty_model = DeviceModel::miui();
    empty_model.system_apps = vec!["com.miui.securitycenter".to_string()];
    empty_model.restorable = vec!["com.miui.fm".to_string()];
    let model = Arc::new(Mutex::new(empty_model));
    let (fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Miui);
    for _ in 0..3 {
        app.handle_key(Key::Down);
    }
    app.handle_key(Key::Enter);
    wait_idle(&mut app);
    let text = rendered(&app, 140, 34);
    assert_contains(&text, "Category: Optional stock apps");
    assert_contains(
        &text,
        "com.miui.fm (Mi FM radio) - already debloated (skipped)",
    );
    assert_contains(
        &text,
        "Apply unavailable: nothing to debloat in this category on this device.",
    );
    assert_not_contains(&text, "Apply available");
    assert_not_contains(&text, "Enter: apply preset");
    let calls = fake.recorded_calls().len();
    app.handle_key(Key::Enter);
    wait_idle(&mut app);
    assert!(app.confirmation().is_none());
    assert_eq!(fake.recorded_calls().len(), calls);
}

#[test]
fn ui_confirmation_dialogs_show_action_serial_target_consequence_and_buttons() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Apps);

    // Uninstall user app: irreversible warning.
    app.handle_key(Key::Char('u'));
    assert!(app.confirmation().is_some());
    let buf = draw(&app, 140, 34);
    let text = buffer_text(&buf);
    assert_contains(&text, "Uninstall user app");
    assert_contains(&text, "Action: Uninstall user app com.android.chrome");
    assert!(
        text.matches("Device: SER1").count() >= 2,
        "serial expected in header and dialog:\n{text}"
    );
    assert_contains(&text, "Target: com.android.chrome");
    assert_contains(
        &text,
        "The app and all its data will be removed. This cannot be undone",
    );
    assert_contains(&text, "WARNING: IRREVERSIBLE - this cannot be undone.");
    assert_contains(&text, "> Cancel <");
    assert_contains(&text, "Confirm");
    assert_contains(&text, "Left/Right/Tab: switch button");
    assert_contains(&text, "Enter: activate focused button");
    assert_contains(&text, "Esc: cancel");
    let cancel = find_cell(&buf, "> Cancel <").expect("focused cancel button");
    assert_eq!(cancel.bg, Color::Blue);

    app.handle_key(Key::Tab);
    let buf = draw(&app, 140, 34);
    let text = buffer_text(&buf);
    assert_contains(&text, "> Confirm <");
    assert_not_contains(&text, "> Cancel <");
    let confirm = find_cell(&buf, "> Confirm <").expect("focused confirm button");
    assert_eq!(confirm.bg, Color::Blue);
    app.handle_key(Key::Left);
    let text = rendered(&app, 140, 34);
    assert_contains(&text, "> Cancel <");
    app.handle_key(Key::Esc);
    assert!(app.confirmation().is_none());
    let text = rendered(&app, 140, 34);
    assert_not_contains(&text, "WARNING: IRREVERSIBLE");

    // System app debloat dialog.
    app.handle_key(Key::Esc);
    wait_idle(&mut app);
    open_section(&mut app, MainSection::Apps);
    for _ in 0..2 {
        app.handle_key(Key::Down);
    }
    assert_eq!(
        app.selected_app().map(|entry| entry.package.as_str()),
        Some("com.google.android.gm")
    );
    app.handle_key(Key::Char('u'));
    let text = rendered(&app, 140, 34);
    assert_contains(&text, "Debloat system app");
    assert_contains(&text, "Action: Debloat system app com.google.android.gm");
    assert_contains(&text, "Target: com.google.android.gm");
    assert_contains(&text, "removed for this user only and can be restored");
    assert_not_contains(&text, "IRREVERSIBLE");
    app.handle_key(Key::Esc);

    // Restore dialog.
    app.handle_key(Key::Esc);
    wait_idle(&mut app);
    open_section(&mut app, MainSection::Apps);
    for _ in 0..10 {
        app.handle_key(Key::Up);
    }
    for _ in 0..8 {
        app.handle_key(Key::Down);
    }
    assert_eq!(
        app.selected_app().map(|entry| entry.package.as_str()),
        Some("com.example.old")
    );
    app.handle_key(Key::Char('r'));
    let text = rendered(&app, 140, 34);
    assert_contains(&text, "Restore system app");
    assert_contains(&text, "Action: Restore system app com.example.old");
    assert_contains(
        &text,
        "Reinstalls the existing system package for this user",
    );
    app.handle_key(Key::Esc);

    // Optimize dialogs.
    app.handle_key(Key::Esc);
    wait_idle(&mut app);
    open_section(&mut app, MainSection::Optimize);
    app.handle_key(Key::Char('c'));
    let text = rendered(&app, 140, 34);
    assert_contains(&text, "Trim app caches");
    assert_contains(&text, "Target: Cached files across all apps");
    assert_contains(
        &text,
        "Cached files across apps are removed while app data and settings are kept.",
    );
    app.handle_key(Key::Esc);

    app.handle_key(Key::Char('b'));
    let text = rendered(&app, 140, 34);
    assert_contains(&text, "Stop background apps");
    assert_contains(&text, "Background processes are ended");
    app.handle_key(Key::Esc);

    app.handle_key(Key::Char('x'));
    let text = rendered(&app, 140, 34);
    assert_contains(&text, "Reset tweaks");
    assert_contains(&text, "Restores all managed tweaks to defaults");
    assert_contains(&text, "MIUI Optimization is not changed.");
    app.handle_key(Key::Esc);

    app.handle_key(Key::Enter);
    let text = rendered(&app, 140, 34);
    assert_contains(&text, "Change tweak");
    assert_contains(
        &text,
        "Window animation scale (window_animation_scale) -> 0x",
    );
    assert_contains(
        &text,
        "Changes Window animation scale (window_animation_scale) to 0x",
    );
    app.handle_key(Key::Esc);

    // MIUI Optimization dialog.
    app.handle_key(Key::Esc);
    wait_idle(&mut app);
    open_section(&mut app, MainSection::Miui);
    app.handle_key(Key::Enter);
    let buf = draw(&app, 160, 36);
    let text = buffer_text(&buf);
    let flat = flat_text(&buf);
    assert_contains(&text, "Change MIUI Optimization");
    assert_contains(&text, "Action: Change MIUI Optimization to disabled");
    assert_contains(
        &text,
        "MIUI Optimization (secure setting miui_optimization) -> disabled",
    );
    assert_contains(&flat, "affects MIUI system behavior");
    assert_contains(&flat, "may require a reboot");
    assert_contains(&flat, "USB debugging (Security settings)");
    assert_contains(&flat, "will not reboot the phone");
    app.handle_key(Key::Esc);
}

#[test]
fn ui_preset_apply_dialog_lists_packages_and_cancel_is_default() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Miui);
    app.handle_key(Key::Down);
    app.handle_key(Key::Down);
    app.handle_key(Key::Enter);
    wait_idle(&mut app);
    app.handle_key(Key::Enter);
    assert!(app.confirmation().is_some());
    let buf = draw(&app, 160, 40);
    let text = buffer_text(&buf);
    assert_contains(&text, "Apply MIUI preset: GetApps & promos");
    assert_contains(
        &text,
        "Action: Apply MIUI preset GetApps & promos (2 packages)",
    );
    assert!(text.matches("Device: SER1").count() >= 2);
    assert_contains(&text, "Category: GetApps & promos");
    assert_contains(&text, "Packages to debloat (2):");
    assert_contains(&text, "com.xiaomi.mipicks (GetApps)");
    assert_contains(&text, "com.xiaomi.glgm (Games (Game Center))");
    assert_contains(
        &text,
        "removed for this user only and can be restored later",
    );
    assert_contains(&text, "> Cancel <");
    let cancel = find_cell(&buf, "> Cancel <").expect("focused cancel");
    assert_eq!(cancel.bg, Color::Blue);

    app.handle_key(Key::Tab);
    let text = rendered(&app, 160, 40);
    assert_contains(&text, "> Confirm <");
    assert_not_contains(&text, "> Cancel <");
    app.handle_key(Key::Esc);
    assert!(app.confirmation().is_none());
}

#[test]
fn ui_busy_indicator_banners_and_progress() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);

    // Busy refresh on the picker; quit is blocked with an info banner.
    let block = fake.block_next();
    app.handle_key(Key::Char('R'));
    assert!(block.wait_until_called(Duration::from_secs(2)));
    let text = rendered(&app, 120, 30);
    assert_contains(&text, "Busy: Refreshing devices: adb devices");
    assert_contains(&text, "q: request quit (waits for action to finish)");
    app.handle_key(Key::Char('q'));
    let text = rendered(&app, 120, 30);
    assert_contains(&text, "[INFO] Quit blocked: waiting for action to finish.");
    assert_contains(&text, "Busy: Refreshing devices: adb devices");
    assert!(!app.should_quit());
    block.release();
    drop(block);
    wait_idle(&mut app);

    // Success banner styling.
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Optimize);
    app.handle_key(Key::Char('b'));
    app.handle_key(Key::Tab);
    app.handle_key(Key::Enter);
    wait_idle(&mut app);
    let buf = draw(&app, 140, 32);
    let text = buffer_text(&buf);
    assert_contains(&text, "[SUCCESS] Background apps stopped.");
    let cell = find_cell(&buf, "[SUCCESS]").expect("success banner");
    assert_eq!(cell.fg, Color::Green);

    // Failure banner styling with error detail.
    model.lock().unwrap().add_rule(
        "am kill-all",
        Injected::Output(CommandOutput::failure(1, "kill failed detail")),
    );
    app.handle_key(Key::Char('b'));
    app.handle_key(Key::Tab);
    app.handle_key(Key::Enter);
    wait_idle(&mut app);
    let buf = draw(&app, 140, 32);
    let text = buffer_text(&buf);
    assert_contains(&text, "[FAILURE] Failed to stop background apps");
    assert_contains(&text, "kill failed detail");
    let cell = find_cell(&buf, "[FAILURE]").expect("failure banner");
    assert_eq!(cell.fg, Color::Red);

    // Preset apply busy indicator names the category and current package.
    app.handle_key(Key::Esc);
    wait_idle(&mut app);
    open_section(&mut app, MainSection::Miui);
    app.handle_key(Key::Down);
    app.handle_key(Key::Down);
    app.handle_key(Key::Enter);
    wait_idle(&mut app);
    app.handle_key(Key::Enter);
    app.handle_key(Key::Tab);
    let block = fake.block_next();
    app.handle_key(Key::Enter);
    wait_until(&mut app, |app| {
        app.busy_text().is_some_and(|text| {
            text.contains("Debloating GetApps & promos (1/2): com.xiaomi.mipicks")
        })
    });
    let text = rendered(&app, 140, 34);
    assert_contains(
        &text,
        "Busy: Debloating GetApps & promos (1/2): com.xiaomi.mipicks",
    );
    assert_contains(&text, "q: request quit (waits for action to finish)");
    block.release();
    drop(block);
    wait_idle(&mut app);
}

#[test]
fn ui_terminal_too_small_recovers_after_resize() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Apps);
    app.handle_key(Key::Down);

    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|frame| ui::render(frame, &app)).unwrap();
    let normal = buffer_text(terminal.backend().buffer());
    assert_contains(&normal, "Device: SER1");
    assert_contains(&normal, "Apps");
    let selected_row = buffer_lines(terminal.backend().buffer())
        .into_iter()
        .find(|line| line.contains("> com.chat.app [user]"))
        .expect("second app selected");
    assert!(!selected_row.is_empty());

    terminal.backend_mut().resize(59, 15);
    terminal.draw(|frame| ui::render(frame, &app)).unwrap();
    let small = buffer_text(terminal.backend().buffer());
    assert_contains(&small, TOO_SMALL_HEADING);
    assert_contains(&small, "Minimum size: 60x16 (current: 59x15)");
    assert_contains(&small, "Resize the terminal to continue.");
    assert_not_contains(&small, "Device: SER1");
    assert_not_contains(&small, "Search:");

    terminal.backend_mut().resize(60, 16);
    terminal.draw(|frame| ui::render(frame, &app)).unwrap();
    let recovered = buffer_text(terminal.backend().buffer());
    assert_not_contains(&recovered, TOO_SMALL_HEADING);
    assert_contains(&recovered, "Device: SER1");
    assert_contains(&recovered, "Search:");
    assert_eq!(
        app.selected_app().map(|entry| entry.package.as_str()),
        Some("com.chat.app")
    );
    let recovered_buf = terminal.backend().buffer().clone();
    let selected = find_cell(&recovered_buf, "> com.chat.app [user]")
        .expect("selection preserved and visible after resize");
    assert_eq!(selected.bg, Color::Blue);
}

#[test]
fn ui_adb_missing_error_is_actionable() {
    let detail = "adb not found on PATH";
    let text = ui::adb_missing_text(detail);
    assert_contains(&text, "Android SDK platform-tools");
    assert_contains(&text, "ADB=");
    assert_contains(&text, "PATH");
    assert_contains(&text, "ANDROID_HOME");
    assert_contains(&text, "ANDROID_SDK_ROOT");
    assert_contains(&text, "platform-tools/adb");
    assert_contains(&text, detail);

    let backend = TestBackend::new(90, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal
        .draw(|frame| ui::render_adb_missing(frame, detail))
        .unwrap();
    let rendered = buffer_text(terminal.backend().buffer());
    assert_contains(&rendered, "ADB unavailable");
    assert_contains(&rendered, "Android SDK platform-tools");
    assert_contains(&rendered, "ADB=");
}

#[test]
fn terminal_guard_restores_on_normal_exit_error_and_explicit_restore() {
    let count = Arc::new(AtomicUsize::new(0));
    {
        let guard = TerminalGuard::new({
            let count = Arc::clone(&count);
            move || {
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
        assert!(guard.is_armed());
    }
    assert_eq!(count.load(Ordering::SeqCst), 1);

    fn early_error(count: &Arc<AtomicUsize>) -> Result<(), &'static str> {
        let _guard = TerminalGuard::new({
            let count = Arc::clone(count);
            move || {
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
        Err("simulated error path")
    }
    assert!(early_error(&count).is_err());
    assert_eq!(count.load(Ordering::SeqCst), 2);

    let mut guard = TerminalGuard::new({
        let count = Arc::clone(&count);
        move || {
            count.fetch_add(1, Ordering::SeqCst);
        }
    });
    guard.restore();
    assert!(!guard.is_armed());
    guard.restore();
    drop(guard);
    assert_eq!(count.load(Ordering::SeqCst), 3);
}

const OPTIONAL_STOCK_PACKAGES: [&str; 8] = [
    "com.mi.globalbrowser",
    "com.miui.videoplayer",
    "com.miui.player",
    "com.miui.fm",
    "com.xiaomi.midrop",
    "com.xiaomi.scanner",
    "com.miui.notes",
    "com.miui.weather2",
];

fn model_with_optional_stock_packages() -> DeviceModel {
    let mut model = DeviceModel::miui();
    model.system_apps = vec!["com.miui.securitycenter".to_string()];
    for package in OPTIONAL_STOCK_PACKAGES {
        model.system_apps.push(package.to_string());
    }
    model.restorable.clear();
    model
}

#[test]
fn ui_confirm_dialog_at_60x16_shows_uninstall_warning_and_consequence() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Apps);
    app.handle_key(Key::Char('u'));
    assert!(app.confirmation().is_some());
    // The new status-detail key must not affect an open confirmation dialog.
    app.handle_key(Key::Char('s'));
    assert!(app.confirmation().is_some());
    assert!(!app.status_detail_open());

    let buf = draw(&app, 60, 16);
    let panel = panel_text(&buf);
    assert_contains(&panel, "Uninstall user app com.android.chrome");
    assert_contains(&panel, "Device: SER1");
    assert_contains(&panel, "Target: com.android.chrome");
    assert_contains(
        &panel,
        "The app and all its data will be removed. This cannot be undone by the app.",
    );
    assert_contains(&panel, "WARNING: IRREVERSIBLE - this cannot be undone.");
    assert_contains(&panel, "> Cancel <");
    assert_contains(&panel, "Confirm");
    let cancel = find_cell(&buf, "> Cancel <").expect("focused cancel");
    assert_eq!(cancel.bg, Color::Blue);
}

#[test]
fn ui_optional_preset_dialog_at_60x16_scrolls_every_package_and_keeps_actions_visible() {
    let model = Arc::new(Mutex::new(model_with_optional_stock_packages()));
    let (fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Miui);
    for _ in 0..3 {
        app.handle_key(Key::Down);
    }
    app.handle_key(Key::Enter);
    wait_idle(&mut app);
    assert_eq!(app.screen(), Screen::MiuiPreview);
    app.handle_key(Key::Enter);
    assert_eq!(
        app.confirmation().map(|d| d.packages.len()),
        Some(8),
        "optional stock apps dialog lists all eight packages"
    );
    assert!(app.key_hints_text().contains("scroll package list"));

    let mut seen = std::collections::BTreeSet::new();
    let mut saw_scroll_indicator = false;
    for _ in 0..12 {
        let buf = draw(&app, 60, 16);
        let panel = panel_text(&buf);
        assert_contains(
            &panel,
            "Action: Apply MIUI preset Optional stock apps (8 packages)",
        );
        assert_contains(&panel, "Device: SER1");
        assert_contains(&panel, "Category: Optional stock apps");
        assert_contains(&panel, "Packages to debloat (8):");
        assert_contains(
            &panel,
            "removed for this user only and can be restored later",
        );
        assert_contains(&panel, "Other users and the system image are not affected.");
        assert_contains(&panel, "> Cancel <");
        assert_contains(&panel, "Confirm");
        let cancel = find_cell(&buf, "> Cancel <").expect("focused cancel");
        assert_eq!(cancel.bg, Color::Blue);
        if panel.contains("of 8") {
            saw_scroll_indicator = true;
        }
        for package in OPTIONAL_STOCK_PACKAGES {
            if panel.contains(package) {
                seen.insert(package);
            }
        }
        app.handle_key(Key::Down);
    }
    assert!(
        saw_scroll_indicator,
        "package range indicator must be visible"
    );
    assert_eq!(
        seen.len(),
        OPTIONAL_STOCK_PACKAGES.len(),
        "all packages reachable"
    );

    // Reopening resets the package scroll position.
    app.handle_key(Key::Esc);
    assert!(app.confirmation().is_none());
    assert_eq!(app.confirmation_scroll(), 0);
    app.handle_key(Key::Enter);
    assert!(app.confirmation().is_some());
    assert_eq!(app.confirmation_scroll(), 0);
    let buf = draw(&app, 60, 16);
    assert_contains(&panel_text(&buf), OPTIONAL_STOCK_PACKAGES[0]);
    app.handle_key(Key::Esc);
    wait_idle(&mut app);
    assert_no_mutating_call(&fake);
}

fn assert_no_mutating_call(fake: &FakeAdb) {
    for call in fake.recorded_calls() {
        assert!(
            !call.iter().any(|arg| arg == "uninstall" || arg == "put"),
            "cancelling a dialog sent a mutating command: {call:?}"
        );
    }
}

#[test]
fn ui_long_confirm_dialogs_show_full_consequence_at_60x16() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Miui);
    app.handle_key(Key::Enter);
    let buf = draw(&app, 60, 16);
    let panel = panel_text(&buf);
    assert_contains(&panel, "Action: Change MIUI Optimization to disabled");
    assert_contains(&panel, "Device: SER1");
    assert_contains(
        &panel,
        "MIUI Optimization (secure setting miui_optimization) -> disabled",
    );
    assert_contains(&panel, "affects MIUI system behavior");
    assert_contains(&panel, "may require a reboot");
    assert_contains(&panel, "USB debugging (Security settings)");
    assert_contains(&panel, "The app will not reboot the phone.");
    assert_contains(&panel, "> Cancel <");
    assert_contains(&panel, "Confirm");
    app.handle_key(Key::Esc);
    app.handle_key(Key::Esc);

    open_section(&mut app, MainSection::Optimize);
    app.handle_key(Key::Char('x'));
    let buf = draw(&app, 60, 16);
    let panel = panel_text(&buf);
    assert_contains(&panel, "Restores all managed tweaks to defaults");
    assert_contains(&panel, "MIUI Optimization is not changed.");
    assert_contains(&panel, "> Cancel <");
    assert_contains(&panel, "Confirm");
    app.handle_key(Key::Esc);
}

#[test]
fn ui_long_miui_failure_status_is_readable_in_detail_view_at_60x16() {
    let mut model = DeviceModel::miui();
    model.add_rule(
        "settings put secure miui_optimization",
        Injected::Output(CommandOutput::failure(
            1,
            "java.lang.SecurityException: Permission denial",
        )),
    );
    let model = Arc::new(Mutex::new(model));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Miui);
    app.handle_key(Key::Enter);
    app.handle_key(Key::Tab);
    app.handle_key(Key::Enter);
    wait_idle(&mut app);

    let text = rendered(&app, 60, 16);
    assert_contains(&text, "[FAILURE]");
    assert_contains(&text, "more: press s");
    assert_not_contains(&text, "Device now reports enabled");
    assert!(app.key_hints_text().contains("s: view full status"));

    app.handle_key(Key::Char('s'));
    assert!(app.status_detail_open());
    let buf = draw(&app, 60, 16);
    let text = buffer_text(&buf);
    let flat = flat_text(&buf);
    assert_contains(&text, "Status detail");
    assert_contains(&flat, "Failed to change MIUI Optimization");
    assert_contains(&flat, "java.lang.SecurityException: Permission denial");
    assert_contains(&flat, "USB debugging (Security settings)");
    assert_contains(&flat, "Device now reports enabled.");
    app.handle_key(Key::Esc);
    assert!(!app.status_detail_open());
}

#[test]
fn ui_optional_preset_result_summary_is_fully_readable_at_60x16() {
    let long_failure = "Failure [DELETE_FAILED_INTERNAL_ERROR] device policy manager rejected the uninstall because the package is protected by an enterprise profile and cannot be removed for this user without administrator approval; contact the device administrator or try again after removing the work profile policy restriction (detail code 0xDEADBEEF)";
    let mut model = model_with_optional_stock_packages();
    model.add_rule(
        "pm uninstall --user 0 com.miui.weather2",
        Injected::Output(CommandOutput::failure(1, long_failure)),
    );
    let model = Arc::new(Mutex::new(model));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Miui);
    for _ in 0..3 {
        app.handle_key(Key::Down);
    }
    app.handle_key(Key::Enter);
    wait_idle(&mut app);
    app.handle_key(Key::Enter);
    app.handle_key(Key::Tab);
    app.handle_key(Key::Enter);
    wait_idle(&mut app);

    let message = app.status().expect("preset result status").message.clone();
    assert_contains(
        &message,
        "Preset Optional stock apps: 7 succeeded, 1 failed.",
    );
    assert_contains(&message, "com.miui.weather2: failed");
    let compact = rendered(&app, 60, 16);
    assert_contains(&compact, "more: press s");
    assert_not_contains(&compact, "0xDEADBEEF");
    assert_contains(&compact, "[FAILURE]");

    app.handle_key(Key::Char('s'));
    assert!(app.status_detail_open());
    let mut combined = String::new();
    for _ in 0..48 {
        let buf = draw(&app, 60, 16);
        combined.push_str(&panel_text(&buf));
        combined.push('\n');
        app.handle_key(Key::Down);
    }
    assert_contains(&combined, "7 succeeded, 1 failed");
    for package in OPTIONAL_STOCK_PACKAGES {
        assert_contains(&combined, package);
    }
    assert!(combined.matches("debloated").count() >= 7);
    assert_contains(&combined, "DELETE_FAILED_INTERNAL_ERROR");
    assert_contains(&combined, "administrator approval");
    assert_contains(&combined, "0xDEADBEEF");
    app.handle_key(Key::Esc);
    assert!(!app.status_detail_open());
}

#[test]
fn ui_reset_partial_failure_details_are_readable_at_60x16() {
    let mut model = DeviceModel::miui();
    model.add_rule(
        "settings put global window_animation_scale",
        Injected::Output(CommandOutput::failure(1, "window write denied")),
    );
    model.add_rule(
        "settings put global stay_on_while_plugged_in",
        Injected::Output(CommandOutput::failure(
            1,
            "stay awake write denied by policy",
        )),
    );
    model.add_rule(
        "settings put global always_finish_activities",
        Injected::Output(CommandOutput::failure(1, "always finish write denied")),
    );
    let model = Arc::new(Mutex::new(model));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Optimize);
    app.handle_key(Key::Char('x'));
    app.handle_key(Key::Tab);
    app.handle_key(Key::Enter);
    wait_idle(&mut app);

    let compact = rendered(&app, 60, 16);
    assert_contains(&compact, "[FAILURE]");
    assert_contains(&compact, "more: press s");
    app.handle_key(Key::Char('s'));
    let buf = draw(&app, 60, 16);
    let flat = panel_text(&buf);
    assert_contains(&flat, "Reset tweaks completed with failures");
    assert_contains(&flat, "Window animation scale");
    assert_contains(&flat, "window write denied");
    assert_contains(&flat, "Stay awake while charging");
    assert_contains(&flat, "stay awake write denied by policy");
    assert_contains(&flat, "Don't keep activities");
    assert_contains(&flat, "always finish write denied");
    app.handle_key(Key::Char('s'));
    assert!(!app.status_detail_open());
}

#[test]
fn ui_busy_progress_wraps_and_shows_current_package_at_60_cols() {
    let model = Arc::new(Mutex::new(DeviceModel::miui()));
    let (fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Miui);
    app.handle_key(Key::Down);
    app.handle_key(Key::Down);
    app.handle_key(Key::Enter);
    wait_idle(&mut app);
    app.handle_key(Key::Enter);
    app.handle_key(Key::Tab);
    let block = fake.block_next();
    app.handle_key(Key::Enter);
    wait_until(&mut app, |app| {
        app.busy_text().is_some_and(|text| {
            text.contains("Debloating GetApps & promos (1/2): com.xiaomi.mipicks")
        })
    });
    app.poll();
    let buf = draw(&app, 60, 16);
    let text = buffer_text(&buf);
    let flat = flat_text(&buf);
    assert_contains(&text, "Busy: Debloating GetApps & promos");
    assert_contains(
        &flat,
        "Busy: Debloating GetApps & promos (1/2): com.xiaomi.mipicks",
    );
    let busy_cell = find_cell(&buf, "Busy:").expect("busy line visible");
    assert_eq!(busy_cell.fg, Color::Yellow);

    // While busy the status-detail key is ignored.
    app.handle_key(Key::Char('s'));
    assert!(!app.status_detail_open());
    block.release();
    drop(block);
    wait_idle(&mut app);
}

#[test]
fn ui_optimize_selection_scrolls_into_view_at_60x16_with_status_banner() {
    let mut model = DeviceModel::miui();
    model.add_rule(
        "settings put global window_animation_scale",
        Injected::Output(CommandOutput::failure(1, "window write denied")),
    );
    model.add_rule(
        "settings put global stay_on_while_plugged_in",
        Injected::Output(CommandOutput::failure(1, "stay awake write denied")),
    );
    model.add_rule(
        "settings put global always_finish_activities",
        Injected::Output(CommandOutput::failure(1, "always finish write denied")),
    );
    let model = Arc::new(Mutex::new(model));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Optimize);
    app.handle_key(Key::Char('x'));
    app.handle_key(Key::Tab);
    app.handle_key(Key::Enter);
    wait_idle(&mut app);
    for _ in 0..10 {
        app.handle_key(Key::Up);
    }

    let expected = [
        (
            "Window animation scale",
            "Window animation scale (window_animation_scale): 1x",
        ),
        (
            "Transition animation scale",
            "Transition animation scale (transition_animation_scale): 1x",
        ),
        (
            "Animator duration scale",
            "Animator duration scale (animator_duration_scale): 1x",
        ),
        (
            "Stay awake while charging",
            "Stay awake while charging (stay_on_while_plugged_in): On",
        ),
        (
            "Don't keep activities",
            "Don't keep activities (always_finish_activities): Off",
        ),
    ];
    for (index, (label, full)) in expected.iter().enumerate() {
        let buf = draw(&app, 60, 16);
        let text = buffer_text(&buf);
        let flat = flat_text(&buf);
        assert_contains(&text, "[FAILURE]");
        assert_contains(&text, "more: press s");
        assert_contains(&flat, full);
        let selected = find_cell(&buf, &format!("> {label}")).expect("selected tweak visible");
        assert_eq!(selected.bg, Color::Blue);
        assert_eq!(app.optimize_selection(), index);
        app.handle_key(Key::Down);
    }
}

#[test]
fn ui_status_detail_key_is_gated_by_search_and_confirm() {
    let mut model = DeviceModel::miui();
    model.add_rule(
        "am kill-all",
        Injected::Output(CommandOutput::failure(1, "kill failed detail")),
    );
    let model = Arc::new(Mutex::new(model));
    let (_fake, mut app) = make_app(&model);
    select_first_device(&mut app);
    open_section(&mut app, MainSection::Optimize);
    app.handle_key(Key::Char('b'));
    app.handle_key(Key::Tab);
    app.handle_key(Key::Enter);
    wait_idle(&mut app);
    assert!(app.status().is_some());

    app.handle_key(Key::Esc);
    open_section(&mut app, MainSection::Apps);
    app.handle_key(Key::Char('/'));
    app.handle_key(Key::Char('s'));
    assert_eq!(app.apps_query(), "s");
    assert!(!app.status_detail_open());
    app.handle_key(Key::Esc);
    assert!(!app.apps_editing_search());

    app.handle_key(Key::Char('u'));
    assert!(app.confirmation().is_some());
    app.handle_key(Key::Char('s'));
    assert!(app.confirmation().is_some());
    assert!(!app.status_detail_open());
    app.handle_key(Key::Esc);
    assert!(app.confirmation().is_none());

    app.handle_key(Key::Char('s'));
    assert!(app.status_detail_open());
    app.handle_key(Key::Char('s'));
    assert!(!app.status_detail_open());
}
