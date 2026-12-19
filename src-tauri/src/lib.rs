pub mod app;
pub mod audio;
pub mod computer;
pub mod core;
pub mod delivery;
pub mod fold;
pub mod index;
pub mod inference;
pub mod languages;
pub mod log;
pub mod pipeline;
pub mod platform;
pub mod session;
pub mod spoken;
pub mod storage;
pub mod timing;
pub fn run() {
    use tauri::Manager;
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(app::setup)
        .invoke_handler(tauri::generate_handler![
            app::view,
            app::indicator_state,
            app::microphones,
            app::request_microphone,
            app::request_accessibility,
            app::repair_accessibility,
            app::restart_for_accessibility,
            app::choose_repository,
            app::shortcut_capture,
            app::set_hotkey,
            app::save_settings,
            app::refresh,
            app::index_terms,
            app::start,
            app::finish,
            app::cancel,
            app::choose_profile,
            app::indicator_menu,
            app::retry,
            app::edit,
            app::accept,
            app::accept_always,
            app::undo,
            app::reject,
            app::copy,
            app::history_page,
            app::history_copy,
            app::history_delete,
            app::history_clear,
            app::logs_page,
            app::logs_note,
            app::dismiss_error,
            app::logs_clear,
            app::logs_reveal,
            app::logs_copy,
            app::download,
            computer::computer_needs,
            computer::computer_driver,
            computer::computer_grant,
            computer::computer_sound,
            computer::computer_enable,
            computer::computer_shortcut,
            computer::computer_open,
            computer::computer_hide,
            computer::computer_drag,
            computer::computer_fit,
            computer::computer_forget,
            computer::computer_look,
            computer::computer_release,
            computer::computer_state,
            computer::computer_submit,
            computer::computer_linger,
            computer::computer_clear,
            computer::computer_mic_off,
            computer::computer_stop,
            computer::computer_drafting,
            computer::computer_answer,
            computer::computer_voice,
            computer::computer_listen,
            computer::computer_choices,
            computer::computer_speech,
            computer::computer_sample,
            computer::computer_wake_model,
            computer::computer_judge,
            update::check_update,
            update::install_update
        ])
        .on_window_event(|window, event| {
            if window.label() == "main"
                && let tauri::WindowEvent::CloseRequested { api, .. } = event
            {
                let app = window.app_handle();
                if app.try_state::<tray::Active>().is_some() {
                    api.prevent_close();
                    tray::hide_main(app);
                } else {
                    app.exit(0);
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("Conch could not start")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen {
                has_visible_windows: false,
                ..
            } = event
            {
                tray::show_main(app);
            }
            if matches!(
                event,
                tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit
            ) {
                let _ = app::cancel(app.clone());
                computer::shutdown(app);
                inference::shutdown(&app.state::<app::AppState>().workers);
            }
        });
}

pub mod assistant;

pub mod indicator;

pub mod accessibility;

pub mod shortcuts;

pub mod chunk;

pub mod tray;

pub mod update;

pub mod history;
pub mod lock;
pub mod wake;
pub mod watch;
