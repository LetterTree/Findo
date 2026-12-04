//! Tauri 命令把窗口动作交给宿主，把业务动作交给所属模块。

use crate::{db, platform, reports, timer, transfer, AppError, AppResult};
use platform::Host;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::{DialogExt, FilePath};

/// 提醒各窗口按需重读已提交的数据。
fn publish_change(app: &AppHandle) {
    if let Err(error) = app.emit("finedo:changed", ()) {
        eprintln!("FineDO 状态通知失败: {error}");
    }
}

/// 查询权威计时快照。
#[tauri::command]
pub(crate) fn timer_get_state(host: State<'_, Host>) -> AppResult<timer::TimerSnapshot> {
    host.with_db(|conn| timer::snapshot(conn, platform::now()))
}

/// 停表并打开固定时段的确认窗。
#[tauri::command]
pub(crate) fn timer_pause(app: AppHandle, host: State<'_, Host>) -> AppResult<timer::PauseResult> {
    let result = host.with_db(|conn| timer::pause(conn, platform::now()))?;
    if let Some(id) = result.entry_id.as_deref() {
        if let Err(error) = platform::show_confirmation(&app, Some(id)) {
            eprintln!("FineDO 已暂停，补标窗口打开失败: {error}");
        }
    }
    host.notify_timer_changed(&app);
    Ok(result)
}

/// 从操作时点开始新的活动段。
#[tauri::command]
pub(crate) fn timer_resume(app: AppHandle, host: State<'_, Host>) -> AppResult<timer::TimerSnapshot> {
    let result = host.with_db(|conn| timer::resume(conn, platform::now()))?;
    host.notify_timer_changed(&app);
    Ok(result)
}

/// 在本次活动段提前打开确认窗。
#[tauri::command]
pub(crate) fn timer_confirm_now(app: AppHandle, host: State<'_, Host>) -> AppResult<timer::TimerSnapshot> {
    let result = host.with_db(|conn| timer::confirm_now(conn, platform::now()))?;
    host.notify_timer_changed(&app);
    platform::show_live_confirmation(&app)?;
    Ok(result)
}

/// 读取当前草稿及最近可补标区间。
#[tauri::command]
pub(crate) fn confirmation_get_current(host: State<'_, Host>, active_segment_id: Option<String>, lower_bound_at: Option<i64>) -> AppResult<timer::ConfirmationCurrent> {
    host.with_db(|conn| timer::current(conn, platform::now(), active_segment_id.as_deref(), lower_bound_at))
}

/// 将最新编辑关联到当前活动段。
#[tauri::command]
pub(crate) fn confirmation_save_draft(host: State<'_, Host>, active_segment_id: String, edits: timer::ConfirmationEdits) -> AppResult<timer::TimerSnapshot> {
    host.with_db(|conn| timer::save_draft(conn, platform::now(), &active_segment_id, &edits))
}

/// 原子提交一次确认并启动下一段。
#[tauri::command]
pub(crate) fn confirmation_submit(app: AppHandle, host: State<'_, Host>, active_segment_id: String, edits: timer::ConfirmationEdits) -> AppResult<timer::SubmitResult> {
    let result = host.with_db(|conn| timer::submit(conn, platform::now(), &active_segment_id, &edits))?;
    if let Err(error) = platform::hide_confirmation(&app) {
        eprintln!("FineDO 确认已提交，关闭窗口失败: {error}");
    }
    host.notify_timer_changed(&app);
    Ok(result)
}

/// 即时保存草稿，并以当前设置重排同一个提醒。
#[tauri::command]
pub(crate) fn confirmation_dismiss(
    app: AppHandle,
    active_segment_id: String,
    edits: Option<timer::ConfirmationEdits>,
) -> AppResult<timer::TimerSnapshot> {
    platform::dismiss_confirmation(&app, Some(&active_segment_id), edits.as_ref())
}

/// 在固定补标与活动确认之间切换目标。
#[tauri::command]
pub(crate) fn platform_show_confirmation(app: AppHandle, entry_id: Option<String>) -> AppResult<()> {
    platform::show_confirmation(&app, entry_id.as_deref())
}

/// 隐藏补标界面并释放确认窗位置。
#[tauri::command]
pub(crate) fn platform_hide_confirmation(app: AppHandle) -> AppResult<()> {
    platform::hide_confirmation(&app)
}

/// 读确认窗目标，用于首次加载和监听补偿。
#[tauri::command]
pub(crate) fn platform_get_confirmation_mode(host: State<'_, Host>) -> AppResult<Option<String>> {
    host.confirmation_entry_id()
}

/// 获取任务看板。
#[tauri::command]
pub(crate) fn task_list(host: State<'_, Host>) -> AppResult<Vec<db::Task>> {
    host.with_db(|conn| {
        db::task_archive_expired(conn, platform::now())?;
        db::task_list(conn)
    })
}

/// 查询确认窗可选的任务。
#[tauri::command]
pub(crate) fn task_list_selectable(host: State<'_, Host>, query: Option<String>) -> AppResult<Vec<db::Task>> {
    let query = query.unwrap_or_default().to_lowercase();
    host.with_db(|conn| {
        db::task_archive_expired(conn, platform::now())?;
        let mut tasks = db::task_list(conn)?;
        tasks.retain(|task| task.status != db::TaskStatus::Archived && task.name.to_lowercase().contains(&query));
        Ok(tasks)
    })
}

/// 创建任务并刷新看板。
#[tauri::command]
pub(crate) fn task_create(app: AppHandle, host: State<'_, Host>, input: db::TaskInput) -> AppResult<db::Task> {
    let result = host.with_db(|conn| db::task_create_in(conn, &input, platform::now()))?;
    publish_change(&app);
    Ok(result)
}

/// 保存任务属性。
#[tauri::command]
pub(crate) fn task_update(app: AppHandle, host: State<'_, Host>, id: String, input: db::TaskInput) -> AppResult<db::Task> {
    let result = host.with_db(|conn| db::task_update(conn, &id, &input, platform::now()))?;
    publish_change(&app);
    Ok(result)
}

/// 独立更新任务状态。
#[tauri::command]
pub(crate) fn task_set_status(app: AppHandle, host: State<'_, Host>, id: String, status: db::TaskStatus) -> AppResult<db::Task> {
    let result = host.with_db(|conn| db::task_status_set_in(conn, &id, status, platform::now()))?;
    publish_change(&app);
    Ok(result)
}

/// 读取标签列表。
#[tauri::command]
pub(crate) fn tag_list(host: State<'_, Host>) -> AppResult<Vec<db::Tag>> {
    host.with_db(|conn| db::tag_list(conn))
}

/// 创建一个用户标签。
#[tauri::command]
pub(crate) fn tag_create(app: AppHandle, host: State<'_, Host>, input: db::TagInput) -> AppResult<db::Tag> {
    let result = host.with_db(|conn| db::tag_create(conn, &input))?;
    publish_change(&app);
    Ok(result)
}

/// 更新标签名称和颜色。
#[tauri::command]
pub(crate) fn tag_update(app: AppHandle, host: State<'_, Host>, id: String, input: db::TagInput) -> AppResult<db::Tag> {
    let result = host.with_db(|conn| db::tag_update(conn, &id, &input))?;
    publish_change(&app);
    Ok(result)
}

/// 从新分配入口归档标签。
#[tauri::command]
pub(crate) fn tag_archive(app: AppHandle, host: State<'_, Host>, id: String) -> AppResult<db::Tag> {
    let result = host.with_db(|conn| db::tag_archive(conn, &id, platform::now()))?;
    publish_change(&app);
    Ok(result)
}

/// 按范围、任务或状态查找流水。
#[tauri::command]
pub(crate) fn time_entry_list(host: State<'_, Host>, input: Option<db::EntryListInput>) -> AppResult<Vec<db::TimeEntry>> {
    host.with_db(|conn| db::entry_list(conn, &input.unwrap_or_default()))
}

/// 读取流水和可恢复的历史草稿。
#[tauri::command]
pub(crate) fn time_entry_get(host: State<'_, Host>, id: String) -> AppResult<db::EntryDetail> {
    host.with_db(|conn| db::entry_get_detail(conn, &id))
}

/// 保存一条手动补录。
#[tauri::command]
pub(crate) fn time_entry_create_manual(app: AppHandle, host: State<'_, Host>, input: db::EntryChanges) -> AppResult<db::TimeEntry> {
    let result = host.with_db(|conn| db::entry_create_manual(conn, input, platform::now()))?;
    publish_change(&app);
    Ok(result)
}

/// 保存流水编辑或补标。
#[tauri::command]
pub(crate) fn time_entry_update(app: AppHandle, host: State<'_, Host>, id: String, input: db::EntryChanges) -> AppResult<db::TimeEntry> {
    let result = host.with_db(|conn| db::entry_update(conn, &id, input, platform::now()))?;
    publish_change(&app);
    Ok(result)
}

/// 在区间内部拆分流水。
#[tauri::command]
pub(crate) fn time_entry_split(app: AppHandle, host: State<'_, Host>, id: String, split_at: i64) -> AppResult<Vec<db::TimeEntry>> {
    let result = host.with_db(|conn| db::entry_split(conn, &id, split_at, platform::now()))?;
    publish_change(&app);
    Ok(result)
}

/// 删除已明确选择的历史记录。
#[tauri::command]
pub(crate) fn time_entry_delete(app: AppHandle, host: State<'_, Host>, id: String) -> AppResult<()> {
    host.with_db(|conn| db::entry_delete(conn, &id))?;
    publish_change(&app);
    Ok(())
}

/// 将报表计算移到阻塞任务，避免卡住窗口。
#[tauri::command]
pub(crate) async fn statistics_query(app: AppHandle, input: reports::StatisticsInput) -> AppResult<reports::StatisticsResult> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Host>().with_db(|conn| reports::statistics_query(conn, input))
    }).await.map_err(|error| {
        eprintln!("FineDO 统计任务失败: {error}");
        AppError::new("REPORT_ERROR", "统计查询未完成")
    })?
}

/// 查询今日堆叠柱和时间去向使用的夜间休息扣除量。
#[tauri::command]
pub(crate) async fn today_activity_query(app: AppHandle, input: reports::StatisticsInput) -> AppResult<reports::TodayActivityResult> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Host>().with_db(|conn| reports::today_activity_query(conn, input))
    }).await.map_err(|error| {
        eprintln!("FineDO 今日时间分配查询失败: {error}");
        AppError::new("REPORT_ERROR", "今日时间分配查询未完成")
    })?
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum ExportResponse {
    Saved(reports::ExportResult),
    Cancelled { status: &'static str },
}

/// 让用户选择导出位置，再以独立连接读取同一份数据快照。
#[tauri::command]
pub(crate) async fn export_time_entries(app: AppHandle, input: reports::StatisticsInput) -> AppResult<ExportResponse> {
    tauri::async_runtime::spawn_blocking(move || {
        let target = app.dialog().file()
            .set_file_name("Findo-时间流水.csv")
            .add_filter("CSV", &["csv"])
            .blocking_save_file();
        let Some(FilePath::Path(path)) = target else {
            return Ok(ExportResponse::Cancelled { status: "cancelled" });
        };
        let conn = db::open(app.state::<Host>().database_path())?;
        reports::export_time_entries(&conn, input, &path).map(ExportResponse::Saved)
    }).await.map_err(|error| {
        eprintln!("FineDO 导出任务失败: {error}");
        AppError::new("EXPORT_ERROR", "导出未完成")
    })?
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preferences {
    reminder_interval_minutes: i64,
    always_on_top: bool,
    autostart: bool,
    tray_resident: bool,
    #[serde(default)]
    onboarding_required: bool,
}

/// 读取应用设置和操作系统自启状态。
#[tauri::command]
pub(crate) fn settings_get(app: AppHandle, host: State<'_, Host>) -> AppResult<Preferences> {
    read_preferences(&app, &host)
}

/// 合并数据库偏好和自启状态，供设置和首次使用复用。
fn read_preferences(app: &AppHandle, host: &Host) -> AppResult<Preferences> {
    let result = host.with_db(|conn| db::settings_get(conn))?;
    Ok(Preferences {
        reminder_interval_minutes: result.reminder_interval_minutes,
        always_on_top: result.always_on_top,
        autostart: result.onboarding_completed_at.is_none() || platform::get_autostart(app)?,
        tray_resident: result.tray_resident,
        onboarding_required: result.onboarding_completed_at.is_none(),
    })
}

/// 保存间隔和系统偏好，并让宿主核对下一次提醒。
#[tauri::command]
pub(crate) fn settings_update(app: AppHandle, host: State<'_, Host>, input: Preferences) -> AppResult<Preferences> {
    host.with_db(|conn| db::settings_update(conn, input.reminder_interval_minutes, input.always_on_top, input.tray_resident))?;
    let platform_result = host.apply_preferences(&app, input.always_on_top, input.autostart);
    host.notify_timer_changed(&app);
    platform_result?;
    read_preferences(&app, &host)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OnboardingInput {
    reminder_interval_minutes: i64,
    autostart: bool,
    start_timer: bool,
}

/// 保存首次使用选择，根据用户选择开始计时。
#[tauri::command]
pub(crate) fn complete_onboarding(app: AppHandle, host: State<'_, Host>, input: OnboardingInput) -> AppResult<Preferences> {
    let settings = host.with_db(|conn| db::settings_get(conn))?;
    if settings.onboarding_completed_at.is_some() {
        return read_preferences(&app, &host);
    }
    let _ = host.with_db(|conn| timer::complete_onboarding(conn, platform::now(), input.reminder_interval_minutes, input.start_timer))?;
    let preferences = host.apply_preferences(&app, settings.always_on_top, input.autostart);
    host.notify_timer_changed(&app);
    preferences?;
    host.with_db(|conn| db::settings_mark_autostart_initialized(conn, platform::now()))?;
    read_preferences(&app, &host)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BackupResponse {
    status: &'static str,
    file_name: Option<String>,
}

/// 在独立读连接中保存可完整恢复的 Findo 文件，避免长时间占用宿主锁。
#[tauri::command]
pub(crate) async fn backup_findo(app: AppHandle) -> AppResult<BackupResponse> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(FilePath::Path(path)) = app.dialog().file()
            .set_file_name("Findo-完整备份.findo")
            .add_filter("Findo 数据", &["findo"])
            .blocking_save_file() else {
                return Ok(BackupResponse { status: "cancelled", file_name: None });
            };
        let conn = db::open(app.state::<Host>().database_path())?;
        transfer::export_backup(&conn, &path)?;
        Ok(BackupResponse { status: "saved", file_name: path.file_name().map(|name| name.to_string_lossy().into_owned()) })
    }).await.map_err(|error| {
        eprintln!("FineDO CSV 备份任务失败: {error}");
        AppError::new("BACKUP_ERROR", "备份未完成")
    })?
}

/// 校验 Findo 文件并强制保存旧数据，备份成功才在同一宿主锁内替换业务数据。
#[tauri::command]
pub(crate) async fn import_data(app: AppHandle) -> AppResult<BackupResponse> {
    tauri::async_runtime::spawn_blocking(move || {
        let host = app.state::<Host>();
        if host.confirmation_entry_id()?.is_some() || host.with_db(|conn| timer::snapshot(conn, platform::now()))?.active_segment_id.is_some() {
            return Err(AppError::new("IMPORT_BUSY", "请先暂停计时并关闭确认窗，再导入数据。"));
        }
        let cancelled = || BackupResponse { status: "cancelled", file_name: None };
        let Some(FilePath::Path(source)) = app.dialog().file()
            .add_filter("Findo 数据", &["findo"])
            .blocking_pick_file() else { return Ok(cancelled()); };
        let data = transfer::read_import(&source)?;
        let Some(FilePath::Path(backup)) = app.dialog().file()
            .set_file_name("Findo-导入前备份.findo")
            .add_filter("Findo 数据", &["findo"])
            .blocking_save_file() else { return Ok(cancelled()); };
        if host.confirmation_entry_id()?.is_some() {
            return Err(AppError::new("IMPORT_BUSY", "请关闭确认窗后重试。"));
        }
        host.with_db(|conn| {
            let now = platform::now();
            if timer::snapshot(conn, now)?.active_segment_id.is_some() {
                return Err(AppError::new("IMPORT_BUSY", "计时已重新开始，请暂停后重试。"));
            }
            transfer::export_backup(conn, &backup)?;
            transfer::replace_data(conn, data, now)
        })?;
        host.notify_timer_changed(&app);
        Ok(BackupResponse { status: "saved", file_name: backup.file_name().map(|name| name.to_string_lossy().into_owned()) })
    }).await.map_err(|error| {
        eprintln!("FineDO 导入任务失败: {error}");
        AppError::new("IMPORT_ERROR", "导入未完成")
    })?
}
