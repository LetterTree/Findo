//! FineDO 权威计时和确认用例。宿主传入秒级墙钟，本模块在 SQLite 事务内维护计时边界与流水。

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{db, AppError, AppResult};

/// 界面可读的计时状态。待确认由提醒时点推导。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TimerStatus {
    /// 有活动段，尚未到提醒点。
    Running,
    /// 活动段已到提醒点或已经手动请求确认。
    WaitingConfirmation,
    /// 主动暂停，不再累计当前段。
    Paused,
    /// 无活动段且未暂停，例如正常退出已完成收口。
    Idle,
}

/// 宿主调度与界面共用的计时快照。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimerSnapshot {
    pub status: TimerStatus,
    pub active_segment_id: Option<String>,
    pub started_at: Option<i64>,
    pub reminder_at: Option<i64>,
    pub checkpoint_at: Option<i64>,
    pub now: i64,
}

/// 暂停时若有正时长，固定流水 ID 可用于打开补标。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PauseResult {
    pub timer: TimerSnapshot,
    pub entry_id: Option<String>,
}

/// 活动段提交后返回已保存的原流水和下一段快照。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmitResult {
    pub entry_id: String,
    pub timer: TimerSnapshot,
}

/// 查询当前确认窗，读取同一流程锚点下的最近一条未定义流水。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmationCurrent {
    pub timer: TimerSnapshot,
    pub draft: Option<ConfirmationEdits>,
    pub pending_gap: Option<PendingGap>,
    pub lower_bound_at: Option<i64>,
}

/// 已结算但尚未补标的固定时段摘要。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingGap {
    pub id: String,
    pub started_at: i64,
    pub ended_at: i64,
}

/// 一份完整草稿，内部边界用距起点的绝对秒表示。
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmationEdits {
    #[serde(default)]
    pub new_tasks: Vec<NewTask>,
    #[serde(default)]
    pub segments: Vec<AllocationSegment>,
    #[serde(default)]
    pub boundaries_seconds: Vec<i64>,
    #[serde(default)]
    pub complete_tasks: Vec<TaskRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub task_tags: Vec<TaskTagChange>,
    pub note: Option<String>,
}

/// 草稿中的已有任务改签意图，提交时才生效。
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskTagChange {
    pub task_id: String,
    pub tag_id: String,
}

/// 未提交的任务只在表单中使用客户端键。
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewTask {
    pub client_key: String,
    pub name: String,
    pub tag_id: Option<String>,
}

/// 分段和完成意图共用的任务引用。
#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum TaskRef {
    /// 引用已保存的任务。
    Existing { task_id: String },
    /// 引用本次标记才创建的任务。
    Draft { client_key: String },
}

/// 界面中的有序分段，正式写入只保存任务分配和至多一段休息。
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AllocationSegment {
    /// 分给指定任务，可填写该段备注。
    Task { task: TaskRef, note: Option<String> },
    /// 休息时长，可填写休息备注。
    Rest { note: Option<String> },
    /// 主动保留未分配的时间。
    Unallocated,
}

/// 动态确认和固定补标复用的正式分配结果。
pub(crate) struct ResolvedEdits {
    pub allocations: Vec<db::AllocationInput>,
    pub rest_seconds: i64,
    pub rest_note: Option<String>,
    pub note: Option<String>,
}

/// 已持久化的活动计时段和最近检查点。
struct TimerInterval {
    id: String,
    started_at: i64,
    checkpoint_at: i64,
    reminder_override_at: Option<i64>,
}

/// 数据库单行中只有计时流程必要的状态。
struct TimerState {
    interval: Option<TimerInterval>,
    paused_at: Option<i64>,
    resume_on_startup: bool,
}

/// 读取计时快照，供调度器和界面判断下一次动作。
pub fn snapshot(db_conn: &Connection, now: i64) -> AppResult<TimerSnapshot> {
    let state = timer_read_state(db_conn)?;
    let Some(interval) = state.interval else {
        return Ok(TimerSnapshot {
            status: if state.paused_at.is_some() {
                TimerStatus::Paused
            } else {
                TimerStatus::Idle
            },
            active_segment_id: None,
            started_at: None,
            reminder_at: None,
            checkpoint_at: None,
            now,
        });
    };

    let reminder_at = match interval.reminder_override_at {
        Some(override_at) => override_at,
        None => timer_next_reminder_at(db_conn, interval.started_at)?,
    };
    Ok(TimerSnapshot {
        status: if now >= reminder_at {
            TimerStatus::WaitingConfirmation
        } else {
            TimerStatus::Running
        },
        active_segment_id: Some(interval.id),
        started_at: Some(interval.started_at),
        reminder_at: Some(reminder_at),
        checkpoint_at: Some(interval.checkpoint_at),
        now,
    })
}

/// 应用启动时恢复原有计时意图，空闲用户等显式开始。
pub fn startup(db_conn: &mut Connection, now: i64) -> AppResult<TimerSnapshot> {
    let tx = db_conn.transaction()?;
    let state = timer_read_state(&tx)?;
    if let Some(interval) = &state.interval {
        timer_validate_clock(interval, now)?;
        timer_close_undefined(&tx, interval, interval.checkpoint_at, now)?;
    }

    // 只为曾经处于运行中的用户续开新区间。
    if state.interval.is_some() || state.resume_on_startup {
        timer_open_interval(&tx, now)?;
    }
    timer_commit_snapshot(tx, now)
}

/// 保存首次选择的提醒间隔，并按用户选择开启第一个计时段。
pub fn complete_onboarding(
    db_conn: &mut Connection,
    now: i64,
    reminder_interval_minutes: i64,
    start_timer: bool,
) -> AppResult<TimerSnapshot> {
    let tx = db_conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if db::settings_get(&tx)?.onboarding_completed_at.is_some() {
        return timer_commit_snapshot(tx, now);
    }

    // 设置与计时段一起落盘，开段失败时仍可重新提交首次设置。
    db::settings_complete_onboarding(&tx, reminder_interval_minutes, now)?;
    if start_timer && timer_read_state(&tx)?.interval.is_none() {
        timer_open_interval(&tx, now)?;
    }
    timer_commit_snapshot(tx, now)
}

/// 在已有宿主调度中保存最近检查点，未运行时直接返回。
pub fn checkpoint(db_conn: &mut Connection, now: i64) -> AppResult<()> {
    let tx = db_conn.transaction()?;
    if let Some(interval) = timer_read_state(&tx)?.interval {
        timer_checkpoint_interval(&tx, &interval, now)?;
    }
    Ok(tx.commit()?)
}

/// 暂停时原子收口为未定义流水，并把固定补标 ID 交给宿主。
pub fn pause(db_conn: &mut Connection, now: i64) -> AppResult<PauseResult> {
    let tx = db_conn.transaction()?;
    let state = timer_read_state(&tx)?;
    let entry_id = match state.interval {
        Some(interval) => timer_close_undefined(&tx, &interval, now, now)?,
        None => None,
    };
    if state.paused_at.is_none() {
        timer_clear_interval(&tx, Some(now), false)?;
    }
    Ok(PauseResult {
        timer: timer_commit_snapshot(tx, now)?,
        entry_id,
    })
}

/// 继续从当前时点开启活动段，历史待补标可以独立处理。
pub fn resume(db_conn: &mut Connection, now: i64) -> AppResult<TimerSnapshot> {
    let tx = db_conn.transaction()?;
    let state = timer_read_state(&tx)?;
    if state.interval.is_none() {
        if state.paused_at.is_some_and(|paused_at| now < paused_at) {
            return Err(timer_error(
                "CLOCK_ROLLBACK",
                "系统时间早于暂停时点，请校准后继续。",
            ));
        }
        timer_open_interval(&tx, now)?;
    }
    timer_commit_snapshot(tx, now)
}

/// 立即确认通过覆盖提醒时点触发当前阶段，无需创建第二个活动段。
pub fn confirm_now(db_conn: &mut Connection, now: i64) -> AppResult<TimerSnapshot> {
    let tx = db_conn.transaction()?;
    let state = timer_read_state(&tx)?;
    let interval = timer_require_interval(&state)?;
    timer_write_reminder(&tx, interval, now, now)?;
    timer_commit_snapshot(tx, now)
}

/// 关窗和稍后处理统一按当时的提醒配置延后原活动段。
pub fn dismiss(
    db_conn: &mut Connection,
    now: i64,
    active_segment_id: &str,
    edits: Option<&ConfirmationEdits>,
) -> AppResult<TimerSnapshot> {
    let tx = db_conn.transaction()?;
    let state = timer_read_state(&tx)?;
    let interval = timer_match_interval(&state, active_segment_id)?;
    let reminder_at = timer_next_reminder_at(&tx, now)?;
    timer_write_reminder(&tx, interval, now, reminder_at)?;
    if let Some(edits) = edits {
        timer_put_draft(&tx, interval, edits, now)?;
    }
    timer_commit_snapshot(tx, now)
}

/// 保存表单原始布局，提交时才校验最终时间和任务。
pub fn save_draft(
    db_conn: &mut Connection,
    now: i64,
    active_segment_id: &str,
    edits: &ConfirmationEdits,
) -> AppResult<TimerSnapshot> {
    let tx = db_conn.transaction()?;
    let state = timer_read_state(&tx)?;
    let interval = timer_match_interval(&state, active_segment_id)?;
    timer_checkpoint_interval(&tx, interval, now)?;
    timer_put_draft(&tx, interval, edits, now)?;
    timer_commit_snapshot(tx, now)
}

/// 读取当前草稿和实际未定义流水，已有下界只在当前确认流程复用。
pub fn current(
    db_conn: &Connection,
    now: i64,
    active_segment_id: Option<&str>,
    lower_bound_at: Option<i64>,
) -> AppResult<ConfirmationCurrent> {
    let timer = snapshot(db_conn, now)?;
    if active_segment_id.is_some() && active_segment_id != timer.active_segment_id.as_deref() {
        return Err(timer_stale_interval());
    }
    let (Some(interval_id), Some(started_at)) =
        (timer.active_segment_id.as_deref(), timer.started_at)
    else {
        return Ok(ConfirmationCurrent {
            timer,
            draft: None,
            pending_gap: None,
            lower_bound_at: None,
        });
    };

    let draft = db::draft_get(db_conn, interval_id)?
        .map(serde_json::from_value)
        .transpose()
        .map_err(|error| timer_error("STORAGE_ERROR", format!("无法读取确认草稿（{error}）。")))?;
    let lower_bound_at = match lower_bound_at {
        Some(anchor) if anchor <= started_at => Some(anchor),
        Some(_) => {
            return Err(timer_error(
                "INVALID_INPUT",
                "补标范围下界晚于当前区间起点。",
            ))
        }
        None => timer_find_gap_anchor(db_conn, started_at)?,
    };
    let pending_gap = match lower_bound_at {
        Some(anchor) => timer_find_pending_gap(db_conn, anchor, started_at)?,
        None => None,
    };
    Ok(ConfirmationCurrent {
        timer,
        draft,
        pending_gap,
        lower_bound_at,
    })
}

/// 原子确认原活动段，在同一个宿主时点开启下一段。
pub fn submit(
    db_conn: &mut Connection,
    now: i64,
    active_segment_id: &str,
    edits: &ConfirmationEdits,
) -> AppResult<SubmitResult> {
    let tx = db_conn.transaction()?;
    let state = timer_read_state(&tx)?;
    if state.interval.as_ref().map(|interval| interval.id.as_str()) != Some(active_segment_id) {
        return timer_retry_submission(tx, active_segment_id, now);
    }
    let interval = timer_require_interval(&state)?;
    timer_validate_clock(interval, now)?;
    let duration = now - interval.started_at;
    if duration == 0 {
        return Err(timer_error(
            "INTERVAL_TOO_SHORT",
            "这个时段还没有可确认的时长。",
        ));
    }

    // 实时末段按事务使用的终点计算，任务动作与流水统一提交。
    let resolved = resolve_edits(&tx, edits, duration, now)?;
    db::entry_write(
        &tx,
        &db::EntryWrite {
            id: interval.id.clone(),
            source: db::EntrySource::DynamicConfirmation,
            mark_status: db::MarkStatus::Confirmed,
            started_at: interval.started_at,
            ended_at: now,
            rest_seconds: resolved.rest_seconds,
            rest_note: resolved.rest_note,
            note: resolved.note,
            allocations: resolved.allocations,
        },
        now,
    )?;
    db::draft_clear(&tx, active_segment_id)?;
    timer_open_interval(&tx, now)?;
    Ok(SubmitResult {
        entry_id: active_segment_id.to_owned(),
        timer: timer_commit_snapshot(tx, now)?,
    })
}

/// 正常退出只结算到离开时点，下一次启动跳过停机空档。
pub fn shutdown(db_conn: &mut Connection, now: i64) -> AppResult<()> {
    let tx = db_conn.transaction()?;
    if let Some(interval) = timer_read_state(&tx)?.interval {
        timer_close_undefined(&tx, &interval, now, now)?;
        timer_clear_interval(&tx, None, true)?;
    }
    Ok(tx.commit()?)
}

/// 将内部边界解析成最终任务与休息秒数。固定补标传入固定区间总长。
pub(crate) fn resolve_edits(
    tx: &Transaction<'_>,
    edits: &ConfirmationEdits,
    duration: i64,
    now: i64,
) -> AppResult<ResolvedEdits> {
    timer_validate_layout(edits, duration)?;
    timer_apply_task_tags(tx, edits, now)?;
    let task_ids = timer_create_draft_tasks(tx, &edits.new_tasks, now)?;
    let mut resolved = ResolvedEdits {
        allocations: Vec::new(),
        rest_seconds: 0,
        rest_note: None,
        note: edits.note.clone(),
    };

    // 内部边界固定，最终端点直接接在最后一个边界之后。
    let mut previous = 0;
    let ends = edits
        .boundaries_seconds
        .iter()
        .copied()
        .chain(std::iter::once(duration));
    for (segment, end) in edits.segments.iter().zip(ends) {
        let seconds = end - previous;
        previous = end;
        match segment {
            AllocationSegment::Task { task, note } => {
                let task_id = timer_resolve_task(task, &task_ids)?;
                resolved.allocations.push(db::AllocationInput {
                    task_id: task_id.to_owned(),
                    duration_seconds: seconds,
                    note: note.clone(),
                });
            }
            AllocationSegment::Rest { note } => {
                resolved.rest_seconds = seconds;
                resolved.rest_note = note.clone();
            }
            AllocationSegment::Unallocated => {}
        }
    }
    // 显式完成优先，只有仍待开始且分到正时长的任务自动进入进行中。
    for task in &edits.complete_tasks {
        let task_id = timer_resolve_task(task, &task_ids)?;
        db::task_status_set_in(tx, task_id, db::TaskStatus::Completed, now)?;
    }
    for allocation in &resolved.allocations {
        db::task_mark_started_in(tx, &allocation.task_id, now)?;
    }
    Ok(resolved)
}

/// 仅为本次分段中的已有任务应用明确的改签意图。
fn timer_apply_task_tags(
    tx: &Transaction<'_>,
    edits: &ConfirmationEdits,
    now: i64,
) -> AppResult<()> {
    if edits.task_tags.is_empty() {
        return Ok(());
    }

    let mut selected = edits
        .segments
        .iter()
        .filter_map(|segment| match segment {
            AllocationSegment::Task {
                task: TaskRef::Existing { task_id },
                ..
            } => Some(task_id.as_str()),
            _ => None,
        })
        .collect::<HashSet<_>>();

    // 消费已选任务的 ID，拒绝不在本次分段中或重复的改签请求。
    for change in &edits.task_tags {
        if !selected.remove(change.task_id.as_str()) {
            return Err(timer_error(
                "INVALID_INPUT",
                "仅可为本次选中的已有任务修改一次标签。",
            ));
        }
        db::task_set_tag_in(tx, &change.task_id, &change.tag_id, now)?;
    }
    Ok(())
}

/// 读取 SQLite 的单行状态，入口之间共享相同的状态解释。
fn timer_read_state(db_conn: &Connection) -> AppResult<TimerState> {
    let state = db_conn.query_row(
        "SELECT active_interval_id, active_started_at, active_checkpoint_at,
                reminder_override_at, paused_at, resume_on_startup
         FROM timer_state WHERE singleton_id = 1",
        [],
        |row| {
            let interval = match row.get::<_, Option<String>>(0)? {
                Some(id) => Some(TimerInterval {
                    id,
                    started_at: row.get(1)?,
                    checkpoint_at: row.get(2)?,
                    reminder_override_at: row.get(3)?,
                }),
                None => None,
            };
            Ok(TimerState {
                interval,
                paused_at: row.get(4)?,
                resume_on_startup: row.get(5)?,
            })
        },
    )?;
    Ok(state)
}

/// 创建新区间，起点不能落到已经持久化的流水内。
fn timer_open_interval(tx: &Transaction<'_>, now: i64) -> AppResult<()> {
    let last_end: Option<i64> =
        tx.query_row("SELECT MAX(ended_at) FROM time_entries", [], |row| {
            row.get(0)
        })?;
    if last_end.is_some_and(|ended_at| now < ended_at) {
        return Err(timer_error(
            "CLOCK_ROLLBACK",
            "系统时间早于最近一条时间流水，请校准后重试。",
        ));
    }
    tx.execute(
        "UPDATE timer_state SET active_interval_id = ?1, active_started_at = ?2,
                active_checkpoint_at = ?2, paused_at = NULL, reminder_override_at = NULL, resume_on_startup = 0
         WHERE singleton_id = 1",
        params![Uuid::new_v4().to_string(), now],
    )?;
    Ok(())
}

/// 清除当前段并保存暂停或启动继续意图。
fn timer_clear_interval(
    tx: &Transaction<'_>,
    paused_at: Option<i64>,
    resume_on_startup: bool,
) -> AppResult<()> {
    tx.execute(
        "UPDATE timer_state SET active_interval_id = NULL, active_started_at = NULL,
                active_checkpoint_at = NULL, reminder_override_at = NULL, paused_at = ?1, resume_on_startup = ?2
         WHERE singleton_id = 1",
        params![paused_at, resume_on_startup],
    )?;
    Ok(())
}

/// 使用原活动 ID 保存未定义流水。空段只清理无可补标的原草稿。
fn timer_close_undefined(
    tx: &Transaction<'_>,
    interval: &TimerInterval,
    ended_at: i64,
    now: i64,
) -> AppResult<Option<String>> {
    timer_validate_clock(interval, ended_at)?;
    if ended_at == interval.started_at {
        db::draft_clear(tx, &interval.id)?;
        return Ok(None);
    }

    db::entry_write(
        tx,
        &db::EntryWrite {
            id: interval.id.clone(),
            source: db::EntrySource::DynamicConfirmation,
            mark_status: db::MarkStatus::Undefined,
            started_at: interval.started_at,
            ended_at,
            rest_seconds: 0,
            rest_note: None,
            note: None,
            allocations: Vec::new(),
        },
        now,
    )?;
    Ok(Some(interval.id.clone()))
}

/// 活动写入共用的时间回拨检查。
fn timer_validate_clock(interval: &TimerInterval, now: i64) -> AppResult<()> {
    if now < interval.checkpoint_at {
        return Err(timer_error(
            "CLOCK_ROLLBACK",
            "系统时间早于已保存的计时点，请校准后重试。",
        ));
    }
    Ok(())
}

/// 覆盖提醒时点，同时顺带保存一次检查点。
fn timer_write_reminder(
    tx: &Transaction<'_>,
    interval: &TimerInterval,
    now: i64,
    reminder_at: i64,
) -> AppResult<()> {
    timer_validate_clock(interval, now)?;
    tx.execute(
        "UPDATE timer_state SET active_checkpoint_at = ?1, reminder_override_at = ?2
         WHERE singleton_id = 1 AND active_interval_id = ?3",
        params![now, reminder_at, interval.id],
    )?;
    Ok(())
}

/// 同秒重复写入复用现有检查点。
fn timer_checkpoint_interval(
    tx: &Transaction<'_>,
    interval: &TimerInterval,
    now: i64,
) -> AppResult<()> {
    timer_validate_clock(interval, now)?;
    if now > interval.checkpoint_at {
        tx.execute(
            "UPDATE timer_state SET active_checkpoint_at = ?1 WHERE singleton_id = 1 AND active_interval_id = ?2",
            params![now, interval.id],
        )?;
    }
    Ok(())
}

/// 从配置推导下一次提醒时点。
fn timer_next_reminder_at(db_conn: &Connection, anchor: i64) -> AppResult<i64> {
    let minutes = db::settings_get(db_conn)?.reminder_interval_minutes;
    anchor
        .checked_add(minutes * 60)
        .ok_or_else(|| timer_error("INVALID_INPUT", "提醒时点超出可支持范围。"))
}

/// 提交前读取当前事务内的新快照。
fn timer_commit_snapshot(tx: Transaction<'_>, now: i64) -> AppResult<TimerSnapshot> {
    let timer = snapshot(&tx, now)?;
    tx.commit()?;
    Ok(timer)
}

/// 读取当前活动段，暂停或退出后的请求提示刷新。
fn timer_require_interval(state: &TimerState) -> AppResult<&TimerInterval> {
    state.interval.as_ref().ok_or_else(timer_stale_interval)
}

/// 按表单携带的活动 ID 拦下迟到保存或关窗请求。
fn timer_match_interval<'state>(
    state: &'state TimerState,
    interval_id: &str,
) -> AppResult<&'state TimerInterval> {
    let interval = timer_require_interval(state)?;
    if interval.id != interval_id {
        return Err(timer_stale_interval());
    }
    Ok(interval)
}

/// 保存尚未提交的表单，序列化错误保持原事务状态。
fn timer_put_draft(
    tx: &Transaction<'_>,
    interval: &TimerInterval,
    edits: &ConfirmationEdits,
    now: i64,
) -> AppResult<()> {
    let payload = serde_json::to_value(edits)
        .map_err(|error| timer_error("INVALID_INPUT", format!("无法保存确认草稿（{error}）。")))?;
    db::draft_put(tx, &interval.id, &payload, now)
}

/// 重复提交只复用原 ID 已确认的动态流水，已收口的未定义流水由历史补标。
fn timer_retry_submission(
    tx: Transaction<'_>,
    interval_id: &str,
    now: i64,
) -> AppResult<SubmitResult> {
    let already_confirmed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM time_entries WHERE id = ?1
                       AND source = 'dynamic_confirmation' AND mark_status = 'confirmed')",
        [interval_id],
        |row| row.get(0),
    )?;
    if !already_confirmed {
        return Err(timer_stale_interval());
    }
    Ok(SubmitResult {
        entry_id: interval_id.to_owned(),
        timer: timer_commit_snapshot(tx, now)?,
    })
}

/// 查当前起点以前最近确认流水的结束时点。
fn timer_find_gap_anchor(db_conn: &Connection, started_at: i64) -> AppResult<Option<i64>> {
    let anchor = db_conn.query_row(
        "SELECT MAX(ended_at) FROM time_entries WHERE mark_status = 'confirmed' AND ended_at <= ?1",
        [started_at],
        |row| row.get(0),
    )?;
    Ok(anchor)
}

/// 只查持久化的未定义段，空白时隙不会出现在结果中。
fn timer_find_pending_gap(
    db_conn: &Connection,
    anchor: i64,
    started_at: i64,
) -> AppResult<Option<PendingGap>> {
    let gap = db_conn
        .query_row(
            "SELECT id, started_at, ended_at FROM time_entries
         WHERE mark_status = 'undefined' AND started_at >= ?1 AND ended_at <= ?2
         ORDER BY started_at DESC, id DESC LIMIT 1",
            params![anchor, started_at],
            |row| {
                Ok(PendingGap {
                    id: row.get(0)?,
                    started_at: row.get(1)?,
                    ended_at: row.get(2)?,
                })
            },
        )
        .optional()?;
    Ok(gap)
}

/// 校验分段结构、顺序、边界与同一时间轴内的分段唯一性。
fn timer_validate_layout(edits: &ConfirmationEdits, duration: i64) -> AppResult<()> {
    if duration <= 0 || edits.boundaries_seconds.len() != edits.segments.len().saturating_sub(1) {
        return Err(timer_error(
            "INVALID_INPUT",
            "时长或分隔点数量与当前布局不一致。",
        ));
    }
    let capacity = (duration as u64).div_ceil(60);
    if edits.segments.len() as u64 > capacity {
        return Err(timer_error(
            "ALLOCATION_EXCEEDS_ENTRY",
            format!("当前时段最多可分配 {capacity} 项（含休息和未分配）。"),
        ));
    }
    let mut previous = 0;
    for &boundary in &edits.boundaries_seconds {
        // 每个显式分段必须有正时长，保留旧流水的秒级边界与实际末段时长。
        if boundary <= previous || boundary >= duration {
            return Err(timer_error(
                "ALLOCATION_EXCEEDS_ENTRY",
                "请拖动分隔线，为每项分配时间。",
            ));
        }
        previous = boundary;
    }

    let mut tasks = HashSet::new();
    let mut has_rest = false;
    let mut has_unallocated = false;
    for segment in &edits.segments {
        let is_first = match segment {
            AllocationSegment::Task { task, .. } => tasks.insert(task),
            AllocationSegment::Rest { .. } => !std::mem::replace(&mut has_rest, true),
            AllocationSegment::Unallocated => !std::mem::replace(&mut has_unallocated, true),
        };
        if !is_first {
            return Err(timer_error(
                "INVALID_INPUT",
                "同一任务、休息和未分配各只能占一个分段。",
            ));
        }
    }
    Ok(())
}

/// 在当前事务中创建临时输入的任务，并生成草稿键映射。
fn timer_create_draft_tasks<'edits>(
    tx: &Transaction<'_>,
    new_tasks: &'edits [NewTask],
    now: i64,
) -> AppResult<HashMap<&'edits str, String>> {
    let mut task_ids = HashMap::new();
    for task in new_tasks {
        if task.client_key.trim().is_empty() || task_ids.contains_key(task.client_key.as_str()) {
            return Err(timer_error("INVALID_INPUT", "新任务标识为空或重复。"));
        }
        let input = db::TaskInput {
            name: task.name.clone(),
            tag_id: task.tag_id.clone(),
            note: None,
        };
        let saved = db::task_create_in(tx, &input, now)?;
        task_ids.insert(task.client_key.as_str(), saved.id);
    }
    Ok(task_ids)
}

/// 将已有任务或本次草稿任务统一为持久化 ID。
fn timer_resolve_task<'task>(
    task: &'task TaskRef,
    task_ids: &'task HashMap<&str, String>,
) -> AppResult<&'task str> {
    match task {
        TaskRef::Existing { task_id } => Ok(task_id),
        TaskRef::Draft { client_key } => task_ids
            .get(client_key.as_str())
            .map(String::as_str)
            .ok_or_else(|| timer_error("INVALID_INPUT", "找不到分段引用的新任务。")),
    }
}

/// 活动段不一致时引导前端重新读取最新状态。
fn timer_stale_interval() -> AppError {
    timer_error("CONFLICT", "当前计时时段已变化，请刷新后重试。")
}

/// 记录业务错误代码，保留供界面显示的错误信息。
fn timer_error(code: &str, message: impl Into<String>) -> AppError {
    eprintln!("FineDO 计时模块：{code}");
    AppError::new(code, message)
}
