mod book;
mod commands;
mod hardware;
mod kindle;
mod llm;
mod models;
mod pipeline;
mod project;
mod store;

use commands::AppState;
use pipeline::Jobs;
use project::JobStatus;
use std::sync::Arc;
use store::Store;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
  tauri::Builder::default()
    // Native "Open" / "Save as" (src/api/commands.ts); books are read and written by the commands below.
    .plugin(tauri_plugin_dialog::init())
    .plugin(tauri_plugin_fs::init())
    .invoke_handler(tauri::generate_handler![
      hardware::hardware_info,
      commands::settings_get,
      commands::settings_save,
      commands::llm_probe,
      commands::kindle_status,
      commands::server_models,
      commands::model_pull,
      commands::model_pull_cancel,
      commands::model_pulls,
      commands::project_import,
      commands::project_list,
      commands::project_get,
      commands::project_set_options,
      commands::project_delete,
      commands::project_units,
      commands::unit_save,
      commands::units_redo,
      commands::bible_get,
      commands::bible_save,
      commands::job_start,
      commands::job_pause,
      commands::project_log,
      commands::project_export,
      commands::reveal_path,
      commands::scan_pages,
      commands::scan_page,
      commands::scan_page_image,
      commands::scan_block_save,
      commands::scan_page_check,
      commands::scan_page_redo,
      commands::ocr_control_ready,
      commands::ocr_control_result
    ])
    .setup(|app| {
      if cfg!(debug_assertions) {
        app.handle().plugin(tauri_plugin_log::Builder::default().level(log::LevelFilter::Info).build())?;
      }
      let store = Arc::new(Store::new(app.path().app_data_dir()?));
      store.clean_unfinished();
      // Jobs that were running when the app was closed wait for "Продолжить".
      for mut meta in store.list() {
        if meta.status == JobStatus::Running {
          meta.status = JobStatus::Paused;
          let _ = store.save_meta(&meta);
        } else if meta.status == JobStatus::Done
          && meta.scan.is_some()
          && meta.structure_hash.is_none()
          && meta.stage(project::StageKey::Structure).is_none()
        {
          // A scan finished before the structure stage existed: "Продолжить" marks its chapters and contents
          // (headings that change are translated again, the rest of the work stays).
          meta.status = JobStatus::Paused;
          let _ = store.save_meta(&meta);
          let text = "Появился этап «Структура книги»: нажмите «Продолжить» — модель разметит главы и оглавление скана, изменившиеся заголовки переведутся заново, остальной перевод сохранится. Затем сохраните книгу ещё раз.";
          store.log(&meta.id, &project::LogEntry { time: project::now_ms(), level: "info".into(), text: text.into() });
        }
      }
      app.manage(AppState {
        store,
        jobs: Arc::new(Jobs::default()),
        control: Arc::new(pipeline::control::ControlOcr::default()),
        pulls: Arc::new(models::Pulls::default()),
      });
      Ok(())
    })
    .build(tauri::generate_context!())
    .expect("error while building tauri application")
    .run(|app, event| {
      // Nothing translated may be lost when the window closes mid-job.
      if let tauri::RunEvent::Exit = event {
        app.state::<AppState>().jobs.stop_all();
      }
    });
}
