//! SQLite 迁移和业务仓储。各用例负责事务边界，仓储负责读写与持久化约束。

use std::{collections::HashSet, fs, path::Path, time::Duration};

use rusqlite::{
    backup::{Backup, StepResult},
    params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::{reports, timer, AppError, AppResult};

const DEFAULT_TAG: &str = "uncategorized";
const SCHEMA_VERSION: i64 = 3;

/// 打开数据库并原子初始化 schema，测试可使用同一入口打开内存库。
pub fn open(path: &Path) -> AppResult<Connection> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(|error| {
            eprintln!("创建 FineDO 数据目录失败: {:?}", error.kind());
            AppError::new("STORAGE_ERROR", "无法创建本地数据目录")
        })?;
    }

    let mut conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(2))?;
    conn.pragma_update(None, "foreign_keys", true)?;
    migrate(&mut conn)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    Ok(conn)
}

/// 用 SQLite 的一致快照保存备份，调用方先核对目标与运行库是否为同一文件。
pub fn backup(conn: &Connection, path: &Path) -> AppResult<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let temporary = tempfile::NamedTempFile::new_in(parent).map_err(backup_file_error)?;
    backup_snapshot(conn, temporary.path())?;
    // SQLite 关闭目标连接后同步完整副本，再将文件发布到用户选择的位置。
    temporary.as_file().sync_all().map_err(backup_file_error)?;
    temporary
        .persist_noclobber(path)
        .map_err(|error| backup_file_error(error.error))?;
    #[cfg(unix)]
    fs::File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(backup_file_error)?;
    Ok(())
}

/// 在线复制包含已提交 WAL 内容的快照，使目标只需一个数据库文件。
fn backup_snapshot(source: &Connection, destination: &Path) -> AppResult<()> {
    let mut target = Connection::open(destination).map_err(backup_sqlite_error)?;
    let copier = Backup::new(source, &mut target).map_err(backup_sqlite_error)?;
    let result = copier.step(-1).map_err(backup_sqlite_error)?;
    drop(copier);
    if result != StepResult::Done {
        return Err(db_error("BACKUP_FAILED", "数据库暂忙，请重试备份"));
    }
    target
        .pragma_update(None, "journal_mode", "DELETE")
        .map_err(backup_sqlite_error)?;
    target
        .close()
        .map_err(|(_, error)| backup_sqlite_error(error))
}

/// 返回清晰的写入错误，保留已存在的备份。
fn backup_file_error(error: std::io::Error) -> AppError {
    eprintln!("FineDO 备份文件错误：{:?}", error.kind());
    let message = if error.kind() == std::io::ErrorKind::AlreadyExists {
        "同名文件已存在，请选择新文件名"
    } else {
        "无法保存备份，请检查保存位置后重试"
    };
    AppError::new("BACKUP_FAILED", message)
}

/// 将 SQLite 备份错误转换为不含文件路径的业务错误。
fn backup_sqlite_error(error: rusqlite::Error) -> AppError {
    eprintln!("FineDO SQLite 备份错误：{:?}", error.sqlite_error_code());
    AppError::new("BACKUP_FAILED", "无法复制本地数据库，请重试")
}

/// 在迁移事务内检查数据库版本，失败时保留原库。
fn migrate(conn: &mut Connection) -> AppResult<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if current == SCHEMA_VERSION {
        return Ok(());
    }
    if !(0..SCHEMA_VERSION).contains(&current) {
        eprintln!("FineDO 数据库版本不受支持: {current}");
        return Err(db_error(
            "MIGRATION_FAILED",
            "数据库版本不受支持，请更新 Findo",
        ));
    }
    if current == 0 {
        tx.execute_batch(include_str!("../migrations/001_init.sql"))?;
    }
    if current < 2 {
        tx.execute_batch(include_str!("../migrations/002_preferences.sql"))?;
    }
    if current == 1 {
        // 已有用户沿用自己的设置，首次设置只向新库展示。
        tx.execute(
            "UPDATE settings SET onboarding_completed_at = unixepoch() WHERE singleton_id = 1",
            [],
        )?;
    }
    tx.execute_batch(include_str!("../migrations/003_start_allocated_tasks.sql"))?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub reminder_interval_minutes: i64,
    pub always_on_top: bool,
    pub tray_resident: bool,
    pub autostart_initialized_at: Option<i64>,
    pub onboarding_completed_at: Option<i64>,
}

/// 读取存储偏好。实际自启状态由平台查询。
pub fn settings_get(conn: &Connection) -> AppResult<Settings> {
    Ok(conn.query_row(
        "SELECT reminder_interval_minutes, always_on_top, tray_resident,
         autostart_initialized_at, onboarding_completed_at FROM settings WHERE singleton_id = 1",
        [],
        |row| {
            Ok(Settings {
                reminder_interval_minutes: row.get(0)?,
                always_on_top: row.get(1)?,
                tray_resident: row.get(2)?,
                autostart_initialized_at: row.get(3)?,
                onboarding_completed_at: row.get(4)?,
            })
        },
    )?)
}

/// 更新提醒间隔、置顶与托盘驻留偏好。
pub fn settings_update(
    conn: &Connection,
    reminder_interval_minutes: i64,
    always_on_top: bool,
    tray_resident: bool,
) -> AppResult<Settings> {
    settings_validate_reminder_interval(reminder_interval_minutes)?;
    conn.execute(
        "UPDATE settings SET reminder_interval_minutes = ?1, always_on_top = ?2, tray_resident = ?3
         WHERE singleton_id = 1",
        params![reminder_interval_minutes, always_on_top, tray_resident],
    )?;
    settings_get(conn)
}

/// 保存首次设置完成时间及当时选择的间隔，可复用调用方事务。
pub fn settings_complete_onboarding(
    conn: &Connection,
    reminder_interval_minutes: i64,
    now: i64,
) -> AppResult<()> {
    settings_validate_reminder_interval(reminder_interval_minutes)?;
    conn.execute(
        "UPDATE settings SET reminder_interval_minutes = ?1, onboarding_completed_at = ?2
         WHERE singleton_id = 1 AND onboarding_completed_at IS NULL",
        params![reminder_interval_minutes, now],
    )?;
    Ok(())
}

/// 校验设置页和首次设置使用的提醒间隔。
fn settings_validate_reminder_interval(reminder_interval_minutes: i64) -> AppResult<()> {
    if !(1..=240).contains(&reminder_interval_minutes) {
        return Err(input_error("提醒间隔应为 1 到 240 分钟"));
    }
    Ok(())
}

/// 保存平台成功完成首次自启初始化的时间。
pub fn settings_mark_autostart_initialized(conn: &Connection, now: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE settings SET autostart_initialized_at = ?1
         WHERE singleton_id = 1 AND autostart_initialized_at IS NULL",
        [now],
    )?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    /// 新建且尚未开始。
    NotStarted,
    /// 用户手动开始，或已确认一笔正时长分配。
    InProgress,
    /// 用户显式标记完成。
    Completed,
    /// 从常用任务中归档，保留流水。
    Archived,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskInput {
    pub name: String,
    pub tag_id: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub name: String,
    pub tag_id: String,
    pub status: TaskStatus,
    pub note: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub completed_at: Option<i64>,
    pub archived_at: Option<i64>,
    pub total_seconds: i64,
    pub latest_entry_at: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TagInput {
    pub name: String,
    pub color: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub id: String,
    pub name: String,
    pub color: String,
    pub archived_at: Option<i64>,
}

const TASK_SELECT: &str = "SELECT t.id, t.name, t.tag_id, t.status, t.note,
    t.created_at, t.updated_at, t.completed_at, t.archived_at,
    COALESCE(SUM(a.duration_seconds), 0), MAX(e.ended_at)
    FROM tasks t LEFT JOIN time_allocations a ON a.task_id = t.id
    LEFT JOIN time_entries e ON e.id = a.time_entry_id";

/// 将查询行转换为任务视图。
fn task_from_row(row: &Row<'_>) -> rusqlite::Result<Task> {
    Ok(Task {
        id: row.get(0)?,
        name: row.get(1)?,
        tag_id: row.get(2)?,
        status: enum_from_row(row, 3)?,
        note: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
        completed_at: row.get(7)?,
        archived_at: row.get(8)?,
        total_seconds: row.get(9)?,
        latest_entry_at: row.get(10)?,
    })
}

/// 读取任务看板，同时由分配明细计算耗时和最近结束时刻。
pub fn task_list(conn: &Connection) -> AppResult<Vec<Task>> {
    let mut statement = conn.prepare(&format!(
        "{TASK_SELECT} GROUP BY t.id ORDER BY t.updated_at DESC, t.id DESC"
    ))?;
    let rows = statement
        .query_map([], task_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// 读取单条任务及其耗时视图。
fn task_get(conn: &Connection, id: &str) -> AppResult<Task> {
    conn.query_row(
        &format!("{TASK_SELECT} WHERE t.id = ?1 GROUP BY t.id"),
        [id],
        task_from_row,
    )
    .optional()?
    .ok_or_else(|| missing("任务不存在"))
}

/// 新建任务，可在确认和补录的写事务中复用。
pub fn task_create_in(conn: &Connection, input: &TaskInput, now: i64) -> AppResult<Task> {
    let name = checked_name(&input.name)?;
    let tag_id = input.tag_id.as_deref().unwrap_or(DEFAULT_TAG);
    task_validate_tag(conn, tag_id, None)?;
    let id = Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO tasks (id, name, tag_id, status, note, created_at, updated_at)
         VALUES (?1, ?2, ?3, 'not_started', ?4, ?5, ?5)",
        params![id, name, tag_id, input.note, now],
    )?;
    task_get(conn, &id)
}

/// 编辑任务，原有已归档标签可以保留。
pub fn task_update(conn: &Connection, id: &str, input: &TaskInput, now: i64) -> AppResult<Task> {
    let previous = task_get(conn, id)?;
    let name = checked_name(&input.name)?;
    let tag_id = input.tag_id.as_deref().unwrap_or(DEFAULT_TAG);
    task_validate_tag(conn, tag_id, Some(&previous.tag_id))?;
    conn.execute(
        "UPDATE tasks SET name = ?1, tag_id = ?2, note = ?3, updated_at = ?4 WHERE id = ?5",
        params![name, tag_id, input.note, now, id],
    )?;
    task_get(conn, id)
}

/// 在确认或补标事务中修改任务标签，保留其他字段。
pub fn task_set_tag_in(conn: &Connection, task_id: &str, tag_id: &str, now: i64) -> AppResult<()> {
    let previous = task_get(conn, task_id)?;
    if previous.tag_id == tag_id {
        return Ok(());
    }
    task_validate_tag(conn, tag_id, Some(&previous.tag_id))?;
    conn.execute(
        "UPDATE tasks SET tag_id = ?1, updated_at = ?2 WHERE id = ?3",
        params![tag_id, now, task_id],
    )?;
    Ok(())
}

/// 校验目标标签允许绑定，已有归档关联可继续显示。
fn task_validate_tag(conn: &Connection, id: &str, previous_id: Option<&str>) -> AppResult<()> {
    if previous_id == Some(id) {
        return Ok(());
    }
    let tag = tag_get(conn, id)?;
    if tag.archived_at.is_some() {
        return Err(input_error("请选择未归档的标签"));
    }
    Ok(())
}

/// 修改任务状态，重复完成时保留现有完成时间。
pub fn task_status_set_in(
    conn: &Connection,
    id: &str,
    status: TaskStatus,
    now: i64,
) -> AppResult<Task> {
    let previous = task_get(conn, id)?;
    if previous.status == status {
        return Ok(previous);
    }
    let (value, completed_at, archived_at) = match status {
        TaskStatus::NotStarted => ("not_started", None, None),
        TaskStatus::InProgress => ("in_progress", None, None),
        TaskStatus::Completed => ("completed", previous.completed_at.or(Some(now)), None),
        TaskStatus::Archived => ("archived", previous.completed_at, Some(now)),
    };
    conn.execute(
        "UPDATE tasks SET status = ?1, completed_at = ?2, archived_at = ?3, updated_at = ?4 WHERE id = ?5",
        params![value, completed_at, archived_at, now, id],
    )?;
    task_get(conn, id)
}

/// 首次确认任务耗时后将待开始任务置为进行中。
pub(crate) fn task_mark_started_in(conn: &Connection, id: &str, now: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE tasks SET status = 'in_progress', updated_at = ?2
         WHERE id = ?1 AND status = 'not_started'",
        params![id, now],
    )?;
    Ok(())
}

/// 将查询行转换为标签视图。
fn tag_from_row(row: &Row<'_>) -> rusqlite::Result<Tag> {
    Ok(Tag {
        id: row.get(0)?,
        name: row.get(1)?,
        color: row.get(2)?,
        archived_at: row.get(3)?,
    })
}

/// 按活跃与归档次序读取标签。
pub fn tag_list(conn: &Connection) -> AppResult<Vec<Tag>> {
    let mut statement = conn
        .prepare("SELECT id, name, color, archived_at FROM tags ORDER BY archived_at, name, id")?;
    let rows = statement
        .query_map([], tag_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// 读取当前标签，归档标签仍保留历史可读性。
fn tag_get(conn: &Connection, id: &str) -> AppResult<Tag> {
    conn.query_row(
        "SELECT id, name, color, archived_at FROM tags WHERE id = ?1",
        [id],
        tag_from_row,
    )
    .optional()?
    .ok_or_else(|| missing("标签不存在"))
}

/// 创建一个供任务选择的标签。
pub fn tag_create(conn: &Connection, input: &TagInput) -> AppResult<Tag> {
    let name = checked_name(&input.name)?;
    let color = checked_color(&input.color)?;
    let id = Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO tags (id, name, color) VALUES (?1, ?2, ?3)",
        params![id, name, color],
    )?;
    tag_get(conn, &id)
}

/// 更新标签名和色值，历史按当前标签展示。
pub fn tag_update(conn: &Connection, id: &str, input: &TagInput) -> AppResult<Tag> {
    let name = checked_name(&input.name)?;
    let color = checked_color(&input.color)?;
    let changed = conn.execute(
        "UPDATE tags SET name = ?1, color = ?2 WHERE id = ?3",
        params![name, color, id],
    )?;
    if changed == 0 {
        return Err(missing("标签不存在"));
    }
    tag_get(conn, id)
}

/// 隐藏标签的未来选择入口，保留任务关联。
pub fn tag_archive(conn: &Connection, id: &str, now: i64) -> AppResult<Tag> {
    if id == DEFAULT_TAG {
        return Err(input_error("默认标签需要保持可用"));
    }
    let changed = conn.execute(
        "UPDATE tags SET archived_at = COALESCE(archived_at, ?1) WHERE id = ?2",
        params![now, id],
    )?;
    if changed == 0 {
        return Err(missing("标签不存在"));
    }
    tag_get(conn, id)
}

/// 任务和标签共用非空名称约束。
fn checked_name(name: &str) -> AppResult<&str> {
    let name = name.trim();
    if name.is_empty() {
        return Err(input_error("请输入名称"));
    }
    Ok(name)
}

/// 标签颜色接受浏览器可直接显示的六位十六进制色值。
fn checked_color(color: &str) -> AppResult<&str> {
    if color.len() != 7
        || !color
            .strip_prefix('#')
            .is_some_and(|digits| digits.bytes().all(|digit| digit.is_ascii_hexdigit()))
    {
        return Err(input_error("请输入有效的标签颜色"));
    }
    Ok(color)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntrySource {
    /// 活动区间直接确认或被宿主收口。
    DynamicConfirmation,
    /// 用户为已有空档创建记录。
    ManualBackfill,
}

impl EntrySource {
    /// 返回数据库中的固定来源值。
    fn as_str(self) -> &'static str {
        match self {
            Self::DynamicConfirmation => "dynamic_confirmation",
            Self::ManualBackfill => "manual_backfill",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkStatus {
    /// 区间已收口，尚未提交标记。
    Undefined,
    /// 区间和分配均已确认。
    Confirmed,
}

impl MarkStatus {
    /// 返回数据库中的固定标记值。
    fn as_str(self) -> &'static str {
        match self {
            Self::Undefined => "undefined",
            Self::Confirmed => "confirmed",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllocationInput {
    pub task_id: String,
    pub duration_seconds: i64,
    pub note: Option<String>,
}

#[derive(Debug, Clone)]
pub struct EntryWrite {
    pub id: String,
    pub source: EntrySource,
    pub mark_status: MarkStatus,
    pub started_at: i64,
    pub ended_at: i64,
    pub rest_seconds: i64,
    pub rest_note: Option<String>,
    pub note: Option<String>,
    pub allocations: Vec<AllocationInput>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeEntry {
    pub id: String,
    pub source: EntrySource,
    pub mark_status: MarkStatus,
    pub started_at: i64,
    pub ended_at: i64,
    pub rest_seconds: i64,
    pub rest_note: Option<String>,
    pub note: Option<String>,
    pub allocations: Vec<AllocationInput>,
    pub created_at: i64,
    pub updated_at: i64,
    pub unallocated_seconds: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryDetail {
    pub entry: TimeEntry,
    pub draft: Option<Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryListInput {
    pub limit: Option<i64>,
    pub before_started_at: Option<i64>,
    pub before_id: Option<String>,
    pub task_id: Option<String>,
    pub tag_id: Option<String>,
    pub start_at: Option<i64>,
    pub end_at: Option<i64>,
    pub source: Option<EntrySource>,
    pub mark_status: Option<MarkStatus>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryChanges {
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub expected_mark_status: Option<MarkStatus>,
    #[serde(flatten)]
    pub edits: timer::ConfirmationEdits,
}

const ENTRY_SELECT: &str = "SELECT e.id, e.source, e.mark_status, e.started_at, e.ended_at,
    e.rest_seconds, e.rest_note, e.note, e.created_at, e.updated_at FROM time_entries e";

/// 读取流水主行，分配由同一连接随后填入。
fn entry_from_row(row: &Row<'_>) -> rusqlite::Result<TimeEntry> {
    Ok(TimeEntry {
        id: row.get(0)?,
        source: enum_from_row(row, 1)?,
        mark_status: enum_from_row(row, 2)?,
        started_at: row.get(3)?,
        ended_at: row.get(4)?,
        rest_seconds: row.get(5)?,
        rest_note: row.get(6)?,
        note: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
        allocations: Vec::new(),
        unallocated_seconds: None,
    })
}

/// 在查询页或详情中补齐各任务分配及可推导的未分配秒数。
fn entry_add_allocations(conn: &Connection, entry: &mut TimeEntry) -> AppResult<()> {
    if entry.mark_status == MarkStatus::Undefined {
        return Ok(());
    }
    let mut statement = conn.prepare_cached(
        "SELECT task_id, duration_seconds, note FROM time_allocations
         WHERE time_entry_id = ?1 ORDER BY position",
    )?;
    entry.allocations = statement
        .query_map([&entry.id], |row| {
            Ok(AllocationInput {
                task_id: row.get(0)?,
                duration_seconds: row.get(1)?,
                note: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let allocated_seconds = entry_sum_seconds(entry.rest_seconds, &entry.allocations)?;
    entry.unallocated_seconds = Some(entry.ended_at - entry.started_at - allocated_seconds);
    Ok(())
}

/// 按起点和 ID 的稳定游标查询历史，筛选任务和标签时仍返回整条分配。
pub fn entry_list(conn: &Connection, input: &EntryListInput) -> AppResult<Vec<TimeEntry>> {
    if input.before_started_at.is_some() != input.before_id.is_some() {
        return Err(input_error("请同时指定流水游标的时间和 ID"));
    }
    if let (Some(started_at), Some(ended_at)) = (input.start_at, input.end_at) {
        entry_duration(started_at, ended_at)?;
    }
    let mut statement = conn.prepare(&format!(
        "{ENTRY_SELECT} WHERE (?1 IS NULL OR (e.started_at, e.id) < (?1, ?2))
         AND (?3 IS NULL OR e.ended_at > ?3) AND (?4 IS NULL OR e.started_at < ?4)
         AND (?5 IS NULL OR e.source = ?5) AND (?6 IS NULL OR e.mark_status = ?6)
         AND ((?7 IS NULL AND ?8 IS NULL) OR EXISTS (
            SELECT 1 FROM time_allocations a JOIN tasks t ON t.id = a.task_id
            WHERE a.time_entry_id = e.id AND (?7 IS NULL OR t.id = ?7)
            AND (?8 IS NULL OR t.tag_id = ?8)))
         ORDER BY e.started_at DESC, e.id DESC LIMIT ?9"
    ))?;
    let mut entries = statement
        .query_map(
            params![
                input.before_started_at,
                input.before_id,
                input.start_at,
                input.end_at,
                input.source.map(EntrySource::as_str),
                input.mark_status.map(MarkStatus::as_str),
                input.task_id,
                input.tag_id,
                input.limit.unwrap_or(50).clamp(1, 100),
            ],
            entry_from_row,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for entry in &mut entries {
        entry_add_allocations(conn, entry)?;
    }
    Ok(entries)
}

/// 读取单条流水，不附带确认草稿。
pub fn entry_get(conn: &Connection, id: &str) -> AppResult<TimeEntry> {
    let mut entry = conn
        .query_row(
            &format!("{ENTRY_SELECT} WHERE e.id = ?1"),
            [id],
            entry_from_row,
        )
        .optional()?
        .ok_or_else(|| missing("时间流水不存在"))?;
    entry_add_allocations(conn, &mut entry)?;
    Ok(entry)
}

/// 读取历史详情，未定义区间可以取回同 ID 的补标预填草稿。
pub fn entry_get_detail(conn: &Connection, id: &str) -> AppResult<EntryDetail> {
    let entry = entry_get(conn, id)?;
    let draft = if entry.mark_status == MarkStatus::Undefined {
        draft_get(conn, id)?
    } else {
        None
    };
    Ok(EntryDetail { entry, draft })
}

/// 按半开区间查找冲突，历史编辑可以排除当前记录。
pub fn entry_find_overlap(
    conn: &Connection,
    started_at: i64,
    ended_at: i64,
    except_id: Option<&str>,
) -> AppResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT id FROM time_entries WHERE started_at < ?2 AND ended_at > ?1
         AND (?3 IS NULL OR id <> ?3) ORDER BY started_at DESC, id DESC LIMIT 1",
            params![started_at, ended_at, except_id],
            |row| row.get(0),
        )
        .optional()?)
}

/// 加总休息与任务的整数秒数，避免未校验的输入溢出。
fn entry_sum_seconds(rest_seconds: i64, allocations: &[AllocationInput]) -> AppResult<i64> {
    allocations
        .iter()
        .try_fold(rest_seconds, |assigned, allocation| {
            assigned
                .checked_add(allocation.duration_seconds)
                .ok_or_else(|| input_error("时间分配超出有效范围"))
        })
}

/// 返回正时长，拒绝反向、零长和无法表示的范围。
fn entry_duration(started_at: i64, ended_at: i64) -> AppResult<i64> {
    ended_at
        .checked_sub(started_at)
        .filter(|duration| *duration > 0)
        .ok_or_else(|| input_error("结束时间必须晚于开始时间"))
}

/// 检查正式流水和分配跨行约束，供各写用例共用。
fn entry_validate(conn: &Connection, entry: &EntryWrite, now: i64) -> AppResult<()> {
    let duration = entry_duration(entry.started_at, entry.ended_at)?;
    if entry.ended_at > now {
        return Err(input_error("流水结束时间不能晚于当前时间"));
    }
    if entry_find_overlap(conn, entry.started_at, entry.ended_at, Some(&entry.id))?.is_some() {
        return Err(range_conflict("所选区间与一条已有流水重叠"));
    }
    if entry.mark_status == MarkStatus::Undefined
        && (entry.rest_seconds != 0 || !entry.allocations.is_empty())
    {
        return Err(input_error("未定义流水只能保留待提交草稿"));
    }
    if entry.rest_seconds < 0 || (entry.rest_seconds == 0 && entry.rest_note.is_some()) {
        return Err(input_error("休息时长或备注无效"));
    }
    let mut seen = HashSet::new();
    for allocation in &entry.allocations {
        if allocation.duration_seconds <= 0 || !seen.insert(allocation.task_id.as_str()) {
            return Err(input_error("每个任务必须单独分配正时长"));
        }
    }
    if entry_sum_seconds(entry.rest_seconds, &entry.allocations)? > duration {
        return Err(input_error("任务与休息合计超过区间时长"));
    }
    Ok(())
}

/// 在调用者事务内写入一条流水和完整分配，更新时保留创建时间。
pub fn entry_write(tx: &Transaction<'_>, entry: &EntryWrite, now: i64) -> AppResult<TimeEntry> {
    entry_validate(tx, entry, now)?;
    tx.execute(
        "INSERT INTO time_entries (id, source, mark_status, started_at, ended_at, rest_seconds,
         rest_note, note, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)
         ON CONFLICT (id) DO UPDATE SET source = excluded.source, mark_status = excluded.mark_status,
         started_at = excluded.started_at, ended_at = excluded.ended_at, rest_seconds = excluded.rest_seconds,
         rest_note = excluded.rest_note, note = excluded.note, updated_at = excluded.updated_at",
        params![entry.id, entry.source.as_str(), entry.mark_status.as_str(), entry.started_at, entry.ended_at,
            entry.rest_seconds, entry.rest_note, entry.note, now],
    )?;
    tx.execute(
        "DELETE FROM time_allocations WHERE time_entry_id = ?1",
        [&entry.id],
    )?;
    let mut statement = tx.prepare_cached(
        "INSERT INTO time_allocations (time_entry_id, task_id, position, duration_seconds, note)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for (position, allocation) in entry.allocations.iter().enumerate() {
        statement.execute(params![
            entry.id,
            allocation.task_id,
            position,
            allocation.duration_seconds,
            allocation.note
        ])?;
    }
    entry_get(tx, &entry.id)
}

/// 读取指定区间的草稿，归属由业务入口校验。
pub fn draft_get(conn: &Connection, interval_id: &str) -> AppResult<Option<Value>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT payload_json FROM confirmation_drafts WHERE interval_id = ?1",
            [interval_id],
            |row| row.get(0),
        )
        .optional()?;
    raw.map(|payload| serde_json::from_str(&payload))
        .transpose()
        .map_err(AppError::from)
}

/// 保存或替换仍属于活动段或未定义流水的完整草稿。
pub fn draft_put(conn: &Connection, interval_id: &str, payload: &Value, now: i64) -> AppResult<()> {
    let changed = conn.execute(
        "INSERT INTO confirmation_drafts (interval_id, payload_json, updated_at)
         SELECT ?1, ?2, ?3 WHERE EXISTS (SELECT 1 FROM timer_state WHERE active_interval_id = ?1)
         OR EXISTS (SELECT 1 FROM time_entries WHERE id = ?1 AND mark_status = 'undefined')
         ON CONFLICT (interval_id) DO UPDATE SET payload_json = excluded.payload_json, updated_at = excluded.updated_at",
        params![interval_id, serde_json::to_string(payload)?, now],
    )?;
    if changed == 0 {
        return Err(db_error("CONFLICT", "这段时间已无法保存草稿"));
    }
    Ok(())
}

/// 清理已提交、已移除或无时长区间的草稿。
pub fn draft_clear(conn: &Connection, interval_id: &str) -> AppResult<()> {
    conn.execute(
        "DELETE FROM confirmation_drafts WHERE interval_id = ?1",
        [interval_id],
    )?;
    Ok(())
}

/// 在同一事务内拒绝跟当前活动区间重叠的历史写入。
fn entry_check_active(
    conn: &Connection,
    started_at: i64,
    ended_at: i64,
    now: i64,
) -> AppResult<()> {
    let active: Option<i64> = conn.query_row(
        "SELECT active_started_at FROM timer_state WHERE singleton_id = 1",
        [],
        |row| row.get(0),
    )?;
    if active.is_some_and(|active_start| {
        active_start < now && started_at < now && ended_at > active_start
    }) {
        return Err(range_conflict("所选区间与当前计时重叠"));
    }
    Ok(())
}

/// 统一校验历史提交范围，再解析分配及明确勾选的任务动作。
fn entry_write_history(
    tx: &Transaction<'_>,
    entry: &mut EntryWrite,
    edits: &timer::ConfirmationEdits,
    now: i64,
) -> AppResult<TimeEntry> {
    let duration = entry_duration(entry.started_at, entry.ended_at)?;
    if entry.ended_at > now {
        return Err(input_error("流水结束时间不能晚于当前时间"));
    }
    entry_check_active(tx, entry.started_at, entry.ended_at, now)?;
    let resolved = timer::resolve_edits(tx, edits, duration, now)?;
    entry.allocations = resolved.allocations;
    entry.rest_seconds = resolved.rest_seconds;
    entry.rest_note = resolved.rest_note;
    entry.note = resolved.note;
    entry_write(tx, entry, now)
}

/// 为已有空档提交一条手动流水。
pub fn entry_create_manual(
    conn: &mut Connection,
    input: EntryChanges,
    now: i64,
) -> AppResult<TimeEntry> {
    let mut entry = EntryWrite {
        id: Uuid::new_v4().to_string(),
        source: EntrySource::ManualBackfill,
        mark_status: MarkStatus::Confirmed,
        started_at: input
            .started_at
            .ok_or_else(|| input_error("请选择开始时间"))?,
        ended_at: input
            .ended_at
            .ok_or_else(|| input_error("请选择结束时间"))?,
        rest_seconds: 0,
        rest_note: None,
        note: None,
        allocations: Vec::new(),
    };
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let updated = entry_write_history(&tx, &mut entry, &input.edits, now)?;
    tx.commit()?;
    Ok(updated)
}

/// 更新已确认流水，或使用原 ID 和固定端点为未定义流水补标。
pub fn entry_update(
    conn: &mut Connection,
    id: &str,
    input: EntryChanges,
    now: i64,
) -> AppResult<TimeEntry> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let previous = entry_get(&tx, id)?;
    if input
        .expected_mark_status
        .is_some_and(|expected| expected != previous.mark_status)
    {
        return Err(db_error("CONFLICT", "这条流水已更新，请重新打开"));
    }

    let mut entry = EntryWrite {
        started_at: input.started_at.unwrap_or(previous.started_at),
        ended_at: input.ended_at.unwrap_or(previous.ended_at),
        id: previous.id,
        source: previous.source,
        mark_status: MarkStatus::Confirmed,
        rest_seconds: 0,
        rest_note: None,
        note: None,
        allocations: Vec::new(),
    };
    if previous.mark_status == MarkStatus::Undefined
        && (entry.started_at != previous.started_at || entry.ended_at != previous.ended_at)
    {
        return Err(input_error("补标只能使用原始的开始和结束时间"));
    }
    let updated = entry_write_history(&tx, &mut entry, &input.edits, now)?;
    draft_clear(&tx, id)?;
    tx.commit()?;
    Ok(updated)
}

/// 按统计的稳定类别顺序拆分，再按原任务顺序恢复两个子段的布局。
fn entry_split_parts(original: &TimeEntry, split_at: i64) -> AppResult<(EntryWrite, EntryWrite)> {
    let left_duration = entry_duration(original.started_at, split_at)?;
    entry_duration(split_at, original.ended_at)?;
    let total_duration = entry_duration(original.started_at, original.ended_at)?;
    let mut sorted = original.allocations.iter().enumerate().collect::<Vec<_>>();
    sorted.sort_by_key(|(_, allocation)| allocation.task_id.as_str());
    let unallocated = original
        .unallocated_seconds
        .ok_or_else(|| input_error("请先补标这段时间"))?;
    let categories = sorted
        .iter()
        .map(|(_, allocation)| allocation.duration_seconds)
        .chain([original.rest_seconds, unallocated])
        .collect::<Vec<_>>();
    let apportioned = reports::split_seconds(total_duration, left_duration, &categories)?;
    let mut left_task_seconds = vec![0; sorted.len()];
    for (position, (original_index, _)) in sorted.into_iter().enumerate() {
        left_task_seconds[original_index] = apportioned[position];
    }
    let rest_left = apportioned[original.allocations.len()];

    let mut left = EntryWrite {
        id: original.id.clone(),
        source: original.source,
        mark_status: MarkStatus::Confirmed,
        started_at: original.started_at,
        ended_at: split_at,
        rest_seconds: rest_left,
        rest_note: original.rest_note.clone().filter(|_| rest_left > 0),
        note: original.note.clone(),
        allocations: Vec::new(),
    };
    let rest_right = original.rest_seconds - rest_left;
    let mut right = EntryWrite {
        id: Uuid::new_v4().to_string(),
        started_at: split_at,
        ended_at: original.ended_at,
        rest_seconds: rest_right,
        rest_note: original.rest_note.clone().filter(|_| rest_right > 0),
        ..left.clone()
    };
    for (allocation, duration_left) in original.allocations.iter().zip(left_task_seconds) {
        if duration_left > 0 {
            left.allocations.push(AllocationInput {
                duration_seconds: duration_left,
                ..allocation.clone()
            });
        }
        let duration_right = allocation.duration_seconds - duration_left;
        if duration_right > 0 {
            right.allocations.push(AllocationInput {
                duration_seconds: duration_right,
                ..allocation.clone()
            });
        }
    }
    Ok((left, right))
}

/// 原子拆分已确认流水，左段保留原 ID，右段使用新 ID。
pub fn entry_split(
    conn: &mut Connection,
    id: &str,
    split_at: i64,
    now: i64,
) -> AppResult<Vec<TimeEntry>> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let original = entry_get(&tx, id)?;
    let (left, right) = entry_split_parts(&original, split_at)?;
    entry_check_active(&tx, original.started_at, original.ended_at, now)?;
    let left = entry_write(&tx, &left, now)?;
    let right = entry_write(&tx, &right, now)?;
    tx.commit()?;
    Ok(vec![left, right])
}

/// 删除目标流水和草稿，任务分配由外键级联删除。
pub fn entry_delete(conn: &mut Connection, id: &str) -> AppResult<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let changed = tx.execute("DELETE FROM time_entries WHERE id = ?1", [id])?;
    if changed == 0 {
        return Err(missing("时间流水不存在"));
    }
    draft_clear(&tx, id)?;
    tx.commit()?;
    Ok(())
}

/// 读取受 SQL CHECK 保护的字符串枚举，并保留底层转换错误。
fn enum_from_row<T: serde::de::DeserializeOwned>(
    row: &Row<'_>,
    index: usize,
) -> rusqlite::Result<T> {
    let raw: String = row.get(index)?;
    T::deserialize(serde::de::value::StringDeserializer::<
        serde::de::value::Error,
    >::new(raw))
    .map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

/// 给预期的表单校验失败附上错误分类。
fn input_error(message: &str) -> AppError {
    db_error("INVALID_INPUT", message)
}

/// 区分已不存在的对象，允许调用方刷新视图。
fn missing(message: &str) -> AppError {
    db_error("NOT_FOUND", message)
}

/// 区间冲突可由用户缩小区间或编辑已有流水解决。
fn range_conflict(message: &str) -> AppError {
    db_error("CONFLICT", message)
}

/// 日志只记录错误类别，输入和备注明细留在界面。
fn db_error(code: &str, message: &str) -> AppError {
    eprintln!("FineDO 数据层：{code}");
    AppError::new(code, message)
}
