//! 声明应用模块，并为宿主及桌面窗口提供统一错误类型。

use serde::Serialize;
use std::fmt;

pub mod db;
pub mod reports;
pub mod timer;
pub mod transfer;

#[cfg(feature = "desktop")]
mod commands;
#[cfg(feature = "desktop")]
mod platform;

pub type AppResult<T> = Result<T, AppError>;

#[derive(Debug, Clone, Serialize)]
pub struct AppError {
    pub code: String,
    pub message: String,
}

impl AppError {
    /// 构建宿主和窗口共用的结构化错误。
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into() }
    }
}

impl fmt::Display for AppError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for AppError {}

impl From<rusqlite::Error> for AppError {
    fn from(error: rusqlite::Error) -> Self {
        let code = error.sqlite_error_code().map(|value| format!("{value:?}"));
        eprintln!("FineDO SQLite: {code:?}");
        Self::new("STORAGE_ERROR", "本地数据库操作失败，请重试")
    }
}

impl From<serde_json::Error> for AppError {
    fn from(error: serde_json::Error) -> Self {
        eprintln!("FineDO 草稿格式错误: {:?}", error.classify());
        Self::new("INVALID_DRAFT", "无法读取确认草稿")
    }
}

/// 装配桌面命令和宿主。
#[cfg(feature = "desktop")]
pub fn run() {
    use commands::*;
    platform::run(tauri::generate_handler![
        timer_get_state, timer_pause, timer_resume, timer_confirm_now,
        confirmation_get_current, confirmation_save_draft, confirmation_submit,
        confirmation_dismiss, platform_show_confirmation, platform_hide_confirmation,
        platform_get_confirmation_mode,
        task_list, task_list_selectable, task_create, task_update, task_set_status,
        tag_list, tag_create, tag_update, tag_archive,
        time_entry_list, time_entry_get, time_entry_create_manual, time_entry_update,
        time_entry_split, time_entry_delete, statistics_query, today_activity_query, export_time_entries,
        settings_get, settings_update, complete_onboarding, backup_findo, import_data,
    ]);
}
