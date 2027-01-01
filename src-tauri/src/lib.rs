mod analyzer;
mod cleaner;
mod state;
mod system;

use analyzer::AnalyzerState;
use cleaner::CleanerState;
use system::AppMeta;
use tauri::Manager;
use tauri::window::{Effect, EffectsBuilder};

/// Configure and run the Tauri desktop application.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AnalyzerState::default())
        .manage(CleanerState::default())
        .setup(|app| {
            let mica = if system::is_win11_or_newer() {
                app.get_webview_window("main").is_some_and(|win| {
                    win.set_effects(EffectsBuilder::new().effect(Effect::Mica).build())
                        .is_ok()
                })
            } else {
                false
            };
            app.manage(AppMeta { mica });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            system::app_info,
            system::list_drives,
            system::pick_folder,
            system::pick_file,
            system::reveal,
            system::open_path,
            system::relaunch_admin,
            analyzer::analyze_scan,
            analyzer::analyze_cancel,
            analyzer::analyze_children,
            analyzer::analyze_ancestors,
            analyzer::analyze_treemap,
            analyzer::analyze_largest,
            analyzer::analyze_extensions,
            analyzer::analyze_search,
            analyzer::analyze_delete,
            analyzer::analyze_rescan,
            analyzer::analyze_export,
            analyzer::analyze_history,
            analyzer::analyze_compare,
            cleaner::cleaner_settings,
            cleaner::cleaner_save_settings,
            cleaner::cleaner_scan,
            cleaner::cleaner_clean,
            cleaner::cleaner_compact,
            cleaner::validate_target,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
