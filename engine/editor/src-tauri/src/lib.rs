mod build_game;
mod models;
pub mod project;
pub mod supervisor;
mod templates;

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use project::ProjectSummary;
use project::settings::{self, ProjectSettings};
use supervisor::{EngineHostStatus, EngineLogMessage, EngineSupervisor};
use tauri::{AppHandle, Manager, RunEvent, State};

#[tauri::command]
fn list_sample_projects() -> Vec<ProjectSummary> {
    project::list_sample_projects()
}

#[tauri::command]
fn create_project_from_template(
    parent_dir: String,
    name: String,
    template: templates::ProjectTemplate,
) -> Result<ProjectSummary, String> {
    templates::create(Path::new(&parent_dir), &name, template).map_err(|err| format!("{err:#}"))
}

#[tauri::command]
fn load_project_metadata(path: String) -> Result<ProjectSummary, String> {
    project::load_project_summary(Path::new(&path)).map_err(|err| format!("{err:#}"))
}

#[tauri::command]
fn load_project_settings(root: String) -> Result<ProjectSettings, String> {
    settings::load(Path::new(&root)).map_err(|err| format!("{err:#}"))
}

#[tauri::command]
fn save_project_settings(
    root: String,
    expected: ProjectSettings,
    next: ProjectSettings,
) -> Result<(), String> {
    settings::save(Path::new(&root), expected, next).map_err(|err| format!("{err:#}"))
}

#[tauri::command]
fn get_engine_status(supervisor: State<'_, EngineSupervisor>) -> EngineHostStatus {
    supervisor.status()
}

#[tauri::command]
fn get_engine_logs(supervisor: State<'_, EngineSupervisor>) -> Vec<EngineLogMessage> {
    supervisor.recent_logs()
}

#[tauri::command]
fn clear_engine_logs(supervisor: State<'_, EngineSupervisor>) {
    supervisor.clear_logs();
}

#[tauri::command]
async fn start_engine_host(
    app: AppHandle,
    supervisor: State<'_, EngineSupervisor>,
    models: State<'_, models::Models>,
    project_path: String,
) -> Result<EngineHostStatus, String> {
    let target_root = project::load_project_summary(Path::new(&project_path))
        .map(|summary| std::path::PathBuf::from(summary.root_dir))
        .unwrap_or_else(|_| std::path::PathBuf::from(&project_path));
    if models.has_live_tabs_for_other_project(&target_root) {
        return Err("Save or close the open Blender model tabs before switching projects".into());
    }
    models.close_tabs_for_other_projects(&target_root);
    let sup = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || sup.start(&app, &project_path))
        .await
        .map_err(|err| format!("Failed to join start_engine_host task: {err}"))?
}

#[tauri::command]
async fn stop_engine_host(
    app: AppHandle,
    supervisor: State<'_, EngineSupervisor>,
    models: State<'_, models::Models>,
) -> Result<EngineHostStatus, String> {
    models.hide_all();
    let sup = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || sup.stop(&app))
        .await
        .map_err(|err| format!("Failed to join stop_engine_host task: {err}"))
}

#[tauri::command]
async fn restart_engine_host(
    app: AppHandle,
    supervisor: State<'_, EngineSupervisor>,
) -> Result<EngineHostStatus, String> {
    let sup = supervisor.inner().clone();
    tauri::async_runtime::spawn_blocking(move || sup.restart(&app))
        .await
        .map_err(|err| format!("Failed to join restart_engine_host task: {err}"))?
}

/// Boots the Bevy9 Tauri v2 desktop application.
pub fn run() {
    #[cfg(target_os = "linux")]
    if std::env::var_os("DISPLAY").is_some() && std::env::var_os("GDK_BACKEND").is_none() {
        gdk::set_allowed_backends("x11,wayland");
    }
    let confirming_close = Arc::new(AtomicBool::new(false));
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.set_zoom(1.0);
            }
            Ok(())
        })
        .manage(EngineSupervisor::new())
        .manage(models::Models::default())
        .on_window_event(move |window, event| match event {
            tauri::WindowEvent::CloseRequested { api, .. } => {
                let models = window.state::<models::Models>();
                if !models.has_live_tabs() {
                    models.clear();
                    return;
                }
                api.prevent_close();
                if confirming_close
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    return;
                }
                use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
                let window = window.clone();
                let flag = Arc::clone(&confirming_close);
                window
                    .dialog()
                    .message(
                        "Quit the editor and discard unsaved model edits? Cancel to save your model tabs first.",
                    )
                    .title("Open Blender models")
                    .buttons(MessageDialogButtons::OkCancel)
                    .show(move |quit| {
                        flag.store(false, Ordering::SeqCst);
                        if quit {
                            window.state::<models::Models>().clear();
                            let _ = window.close();
                        }
                    });
            }
            tauri::WindowEvent::Destroyed => {
                window.state::<models::Models>().clear();
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            build_game::export_game,
            list_sample_projects,
            create_project_from_template,
            load_project_metadata,
            load_project_settings,
            save_project_settings,
            get_engine_status,
            get_engine_logs,
            clear_engine_logs,
            start_engine_host,
            stop_engine_host,
            restart_engine_host,
            models::create_model,
            models::open_model,
            models::model_layout,
            models::hide_model_tabs,
            models::focus_editor_window,
            models::model_status,
            models::save_model,
            models::close_model,
            models::list_model_tabs,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Bevy9 Editor Tauri application");

    app.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            app_handle.state::<models::Models>().clear();
            let supervisor = app_handle.state::<EngineSupervisor>();
            let _ = supervisor.stop(app_handle);
        }
    });
}
