#![windows_subsystem = "windows"]
#![cfg_attr(not(windows), allow(dead_code))]

use cleanup::engine::{CompactResult, DriveInfo, ScanOptions, ScanReport};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::{env, fs};

const INDEX_HTML: &str = include_str!("../../gui/index.html");
const STYLE_CSS: &str = include_str!("../../gui/style.css");
const APP_JS: &str = include_str!("../../gui/app.js");

fn build_html() -> String {
    INDEX_HTML
        .replace(
            r#"<link rel="stylesheet" href="style.css">"#,
            &format!("<style>\n{STYLE_CSS}\n</style>"),
        )
        .replace(
            r#"<script src="app.js"></script>"#,
            &format!("<script>\n{APP_JS}\n</script>"),
        )
        .replace(r#"<script src="mock.js"></script>"#, "")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Settings {
    dev_roots: Vec<String>,
    paths: Vec<String>,
    dev_caches: bool,
    docker: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dev_roots: Vec::new(),
            paths: Vec::new(),
            dev_caches: true,
            docker: false,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "cmd", rename_all = "camelCase")]
enum Cmd {
    Ready,
    Scan {
        options: ScanOptions,
    },
    Clean {
        ids: Vec<String>,
    },
    Compact,
    PickFolder {
        #[serde(rename = "for")]
        target_for: String,
    },
    PickFile {
        #[serde(rename = "for")]
        target_for: String,
    },
    RelaunchAdmin,
    SaveSettings {
        settings: Settings,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum HostEvent {
    Settings {
        settings: Settings,
    },
    ScanStarted,
    ScanResult {
        report: ScanReport,
    },
    CleanDone {
        #[serde(rename = "freedBytes")]
        freed_bytes: u64,
        drive: DriveInfo,
    },
    CompactStarted,
    CompactDone {
        results: Vec<CompactResult>,
        drive: DriveInfo,
    },
    Picked {
        #[serde(rename = "for")]
        target_for: String,
        target: String,
    },
    Rejected {
        target: String,
        reason: String,
    },
    Error {
        message: String,
    },
}

fn app_data_dir() -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join("cleanup")
}

fn settings_path_in(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

fn load_settings_from(path: &Path) -> Settings {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_settings_to(path: &Path, settings: &Settings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| format!("write {}: {e}", path.display()))
}

fn filter_clean_ids(report: &ScanReport, ids: Vec<String>) -> Vec<String> {
    let known: HashSet<&str> = report
        .groups
        .iter()
        .flat_map(|g| g.items.iter().map(|i| i.id.as_str()))
        .collect();
    ids.into_iter()
        .filter(|id| known.contains(id.as_str()))
        .collect()
}

fn relaunch_ps_script(exe: &Path) -> String {
    let escaped = exe.to_string_lossy().replace('\'', "''");
    format!("Start-Process -FilePath '{escaped}' -Verb RunAs")
}

fn main() {
    #[cfg(windows)]
    win_gui::run();
}

#[cfg(windows)]
mod win_gui {
    use super::*;
    use cleanup::engine::{self, ItemEvent};
    use cleanup::util::run_cmd;
    use cleanup::wsl;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use tao::dpi::{LogicalSize, PhysicalPosition};
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
    use tao::platform::windows::IconExtWindows;
    use tao::window::{Icon, Window, WindowBuilder};
    use wry::{WebContext, WebViewBuilder};

    struct BusyGuard(Arc<AtomicBool>);

    impl Drop for BusyGuard {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }

    fn try_acquire_busy(
        busy: &Arc<AtomicBool>,
        proxy: &EventLoopProxy<String>,
    ) -> Option<BusyGuard> {
        if busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            Some(BusyGuard(Arc::clone(busy)))
        } else {
            send_event(
                proxy,
                &HostEvent::Error {
                    message: "Already working, wait for it to finish.".into(),
                },
            );
            None
        }
    }

    fn send_event<T: Serialize>(proxy: &EventLoopProxy<String>, event: &T) {
        if let Ok(json) = serde_json::to_string(event) {
            let _ = proxy.send_event(json);
        }
    }

    fn center_window(window: &Window) {
        if let Some(monitor) = window
            .current_monitor()
            .or_else(|| window.primary_monitor())
        {
            let mp = monitor.position();
            let ms = monitor.size();
            let ws = window.outer_size();
            let x = mp.x + (ms.width as i32 - ws.width as i32) / 2;
            let y = mp.y + (ms.height as i32 - ws.height as i32) / 2;
            window.set_outer_position(PhysicalPosition::new(x, y));
        }
    }

    fn spawn_picker(
        is_folder: bool,
        target_for: String,
        guard: BusyGuard,
        proxy: EventLoopProxy<String>,
    ) {
        thread::spawn(move || {
            let _guard = guard;
            let picked = if is_folder {
                rfd::FileDialog::new().pick_folder()
            } else {
                rfd::FileDialog::new().pick_file()
            };
            let Some(path) = picked else {
                return;
            };
            let raw = path.to_string_lossy().into_owned();
            let event = match engine::validate_target(&raw, target_for == "dev") {
                Ok(target) => HostEvent::Picked { target_for, target },
                Err(reason) => HostEvent::Rejected {
                    target: raw,
                    reason,
                },
            };
            send_event(&proxy, &event);
        });
    }

    fn handle_ipc(
        body: &str,
        proxy: &EventLoopProxy<String>,
        busy: &Arc<AtomicBool>,
        last_report: &Arc<Mutex<Option<ScanReport>>>,
        should_exit: &Arc<AtomicBool>,
        data_dir: &Path,
    ) {
        let cmd: Cmd = match serde_json::from_str(body) {
            Ok(c) => c,
            Err(e) => {
                send_event(
                    proxy,
                    &HostEvent::Error {
                        message: format!("Invalid command: {e}"),
                    },
                );
                return;
            }
        };

        match cmd {
            Cmd::Ready => {
                let settings = load_settings_from(&settings_path_in(data_dir));
                send_event(proxy, &HostEvent::Settings { settings });
            }
            Cmd::SaveSettings { settings } => {
                if let Err(e) = save_settings_to(&settings_path_in(data_dir), &settings) {
                    send_event(proxy, &HostEvent::Error { message: e });
                }
            }
            Cmd::Scan { options } => {
                let Some(guard) = try_acquire_busy(busy, proxy) else {
                    return;
                };
                let proxy = proxy.clone();
                let last_report = Arc::clone(last_report);
                thread::spawn(move || {
                    let _guard = guard;
                    send_event(&proxy, &HostEvent::ScanStarted);
                    let report = engine::scan(&options);
                    *last_report.lock().unwrap() = Some(report.clone());
                    send_event(&proxy, &HostEvent::ScanResult { report });
                });
            }
            Cmd::Clean { ids } => {
                let Some(guard) = try_acquire_busy(busy, proxy) else {
                    return;
                };
                let Some(report) = last_report.lock().unwrap().clone() else {
                    drop(guard);
                    send_event(
                        proxy,
                        &HostEvent::Error {
                            message: "No scan results available. Scan first.".into(),
                        },
                    );
                    return;
                };
                let valid_ids = filter_clean_ids(&report, ids);
                let proxy = proxy.clone();
                thread::spawn(move || {
                    let _guard = guard;
                    let mut freed_bytes = 0u64;
                    engine::clean(&report, &valid_ids, |ev| {
                        if let ItemEvent::ItemDone { ref result } = ev
                            && result.error.is_none()
                        {
                            freed_bytes += result.freed_bytes;
                        }
                        send_event(&proxy, &ev);
                    });
                    let drive = engine::drive_info();
                    send_event(&proxy, &HostEvent::CleanDone { freed_bytes, drive });
                });
            }
            Cmd::Compact => {
                let Some(guard) = try_acquire_busy(busy, proxy) else {
                    return;
                };
                let (launched_from_wsl, is_admin) = {
                    let guard_rep = last_report.lock().unwrap();
                    match guard_rep.as_ref() {
                        Some(r) => (r.launched_from_wsl, r.admin),
                        None => (wsl::launched_from_wsl(), engine::is_admin()),
                    }
                };
                if launched_from_wsl {
                    drop(guard);
                    send_event(
                        proxy,
                        &HostEvent::Error {
                            message:
                                "Open this app from Windows, not from a WSL terminal, to compact."
                                    .into(),
                        },
                    );
                    return;
                }
                if !is_admin {
                    drop(guard);
                    send_event(
                        proxy,
                        &HostEvent::Error {
                            message: "Administrator rights are required to compact WSL disks."
                                .into(),
                        },
                    );
                    return;
                }
                let proxy = proxy.clone();
                thread::spawn(move || {
                    let _guard = guard;
                    send_event(&proxy, &HostEvent::CompactStarted);
                    let results: Vec<CompactResult> = engine::compact(|_| {});
                    let drive = engine::drive_info();
                    send_event(&proxy, &HostEvent::CompactDone { results, drive });
                });
            }
            Cmd::PickFolder { target_for } => {
                let Some(guard) = try_acquire_busy(busy, proxy) else {
                    return;
                };
                spawn_picker(true, target_for, guard, proxy.clone());
            }
            Cmd::PickFile { target_for } => {
                let Some(guard) = try_acquire_busy(busy, proxy) else {
                    return;
                };
                spawn_picker(false, target_for, guard, proxy.clone());
            }
            Cmd::RelaunchAdmin => {
                let Some(guard) = try_acquire_busy(busy, proxy) else {
                    return;
                };
                let proxy = proxy.clone();
                let should_exit = Arc::clone(should_exit);
                thread::spawn(move || {
                    let _guard = guard;
                    let Ok(exe) = env::current_exe() else {
                        send_event(
                            &proxy,
                            &HostEvent::Error {
                                message: "Could not locate current executable.".into(),
                            },
                        );
                        return;
                    };
                    let ps = relaunch_ps_script(&exe);
                    if run_cmd("powershell", &["-NoProfile", "-Command", &ps])
                        .is_ok_and(|(code, _, _)| code == 0)
                    {
                        should_exit.store(true, Ordering::SeqCst);
                        let _ = proxy.send_event(String::new());
                    } else {
                        send_event(
                            &proxy,
                            &HostEvent::Error {
                                message: "Administrator rights were not granted.".into(),
                            },
                        );
                    }
                });
            }
        }
    }

    pub fn run() {
        let data_dir = app_data_dir();
        let webview_dir = data_dir.join("webview");
        let _ = fs::create_dir_all(&webview_dir);

        let event_loop = EventLoopBuilder::<String>::with_user_event().build();
        let proxy = event_loop.create_proxy();

        let window = WindowBuilder::new()
            .with_title("Cleanup")
            .with_inner_size(LogicalSize::new(980.0, 700.0))
            .with_min_inner_size(LogicalSize::new(720.0, 520.0))
            // Resource 1 = assets/cleanup.ico, embedded by build.rs.
            .with_window_icon(Icon::from_resource(1, None).ok())
            .build(&event_loop)
            .expect("failed to build window");
        center_window(&window);

        let busy = Arc::new(AtomicBool::new(false));
        let last_report: Arc<Mutex<Option<ScanReport>>> = Arc::new(Mutex::new(None));
        let should_exit = Arc::new(AtomicBool::new(false));

        let ipc_proxy = proxy;
        let ipc_busy = Arc::clone(&busy);
        let ipc_report = Arc::clone(&last_report);
        let ipc_exit = Arc::clone(&should_exit);
        let ipc_data_dir = data_dir;

        let mut web_context = WebContext::new(Some(webview_dir));
        let webview = WebViewBuilder::new_with_web_context(&mut web_context)
            .with_html(build_html())
            .with_devtools(cfg!(debug_assertions))
            .with_ipc_handler(move |req| {
                handle_ipc(
                    req.body(),
                    &ipc_proxy,
                    &ipc_busy,
                    &ipc_report,
                    &ipc_exit,
                    &ipc_data_dir,
                );
            })
            .build(&window)
            .expect("failed to build WebView2");

        event_loop.run(move |event, _, control_flow| {
            *control_flow = ControlFlow::Wait;
            match event {
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => {
                    *control_flow = ControlFlow::Exit;
                }
                Event::UserEvent(json) => {
                    if should_exit.load(Ordering::SeqCst) {
                        *control_flow = ControlFlow::Exit;
                    } else if !json.is_empty() {
                        let safe = json
                            .replace('\u{2028}', "\\u2028")
                            .replace('\u{2029}', "\\u2029");
                        let _ = webview.evaluate_script(&format!("window.onEngine({safe})"));
                    }
                }
                _ => {}
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cleanup::engine::{Group, Item};

    #[test]
    fn test_build_html_inlines_assets_and_drops_mock() {
        let html = build_html();
        assert!(html.contains("<style>"));
        assert!(html.contains("<script>"));
        assert!(!html.contains(r#"href="style.css""#));
        assert!(!html.contains(r#"src="app.js""#));
        assert!(!html.contains("mock.js"));
        assert!(html.contains("window.onEngine = handleEngineEvent;"));
    }

    #[test]
    fn test_settings_defaults_and_round_trip() {
        let def = Settings::default();
        assert_eq!(
            def,
            Settings {
                dev_roots: vec![],
                paths: vec![],
                dev_caches: true,
                docker: false,
            }
        );
        let partial: Settings = serde_json::from_str(r#"{"docker":true}"#).unwrap();
        assert!(partial.dev_caches);
        assert!(partial.docker);

        let dir = env::temp_dir().join(format!("cleanup_gui_test_{}", std::process::id()));
        let path = settings_path_in(&dir);
        let saved = Settings {
            dev_roots: vec![r"C:\code".into()],
            paths: vec![r"wsl:Ubuntu:/tmp/x".into()],
            dev_caches: false,
            docker: true,
        };
        save_settings_to(&path, &saved).unwrap();
        assert_eq!(load_settings_from(&path), saved);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_ipc_cmd_and_event_serialization() {
        let cmd: Cmd = serde_json::from_str(r#"{"cmd":"pickFolder","for":"dev"}"#).unwrap();
        assert_eq!(
            cmd,
            Cmd::PickFolder {
                target_for: "dev".into()
            }
        );
        let cmd_ready: Cmd = serde_json::from_str(r#"{"cmd":"ready"}"#).unwrap();
        assert_eq!(cmd_ready, Cmd::Ready);

        let ev = HostEvent::CleanDone {
            freed_bytes: 1234,
            drive: DriveInfo {
                letter: "C:".into(),
                total_bytes: 100,
                free_bytes: 50,
            },
        };
        let json = serde_json::to_string(&ev).unwrap();
        assert!(json.contains(r#""type":"cleanDone""#));
        assert!(json.contains(r#""freedBytes":1234"#));

        let picked = HostEvent::Picked {
            target_for: "path".into(),
            target: r"C:\x".into(),
        };
        let pjson = serde_json::to_string(&picked).unwrap();
        assert!(pjson.contains(r#""type":"picked""#));
        assert!(pjson.contains(r#""for":"path""#));
    }

    #[test]
    fn test_filter_clean_ids_and_relaunch_escape() {
        let report = ScanReport {
            drive: DriveInfo::default(),
            admin: false,
            launched_from_wsl: false,
            groups: vec![Group {
                id: "windows".into(),
                title: "Windows".into(),
                items: vec![Item {
                    id: "win.temp".into(),
                    title: "Temp".into(),
                    location: r"C:\Temp".into(),
                    bytes: 10,
                    selected: true,
                    needs_admin: false,
                    note: None,
                }],
            }],
            wsl_disks: vec![],
            errors: vec![],
        };
        assert_eq!(
            filter_clean_ids(&report, vec!["win.temp".into(), "bogus".into()]),
            vec!["win.temp".to_string()]
        );
        assert_eq!(
            relaunch_ps_script(Path::new(r"C:\Users\O'Brien\cleanup-gui.exe")),
            r"Start-Process -FilePath 'C:\Users\O''Brien\cleanup-gui.exe' -Verb RunAs"
        );
    }
}
