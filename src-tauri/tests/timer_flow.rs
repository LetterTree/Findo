//! 通过生产计时用例和 SQLite 验证提醒、收口与恢复。

use finedo::{db, timer};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::path::Path;

const STARTED_AT: i64 = 1_795_879_200;

/// 初始化生产数据结构和空计时状态。
fn timer_test_open() -> Connection {
    db::open(Path::new(":memory:")).expect("初始化测试库")
}

/// 读取当前活动段，供断言原 ID 和新段 ID。
fn timer_test_active_id(connection: &Connection) -> Option<String> {
    connection
        .query_row("SELECT active_interval_id FROM timer_state", [], |row| row.get(0))
        .expect("读取活动段 ID")
}

/// 读取已结算的正式流水，空档无需单独落盘。
fn timer_test_entries(connection: &Connection) -> Vec<(String, i64, i64, String)> {
    connection
        .prepare("SELECT id, started_at, ended_at, mark_status FROM time_entries ORDER BY started_at")
        .expect("准备查询")
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
        .expect("查询流水")
        .collect::<rusqlite::Result<Vec<_>>>()
        .expect("读取流水")
}

/// 构造含用户备注的真实编辑 DTO 输入。
fn timer_test_edits_json() -> Value {
    json!({
        "newTasks": [],
        "segments": [],
        "boundariesSeconds": [],
        "completeTasks": [],
        "note": "活动草稿"
    })
}

/// TM-01 关闭延后按设置重排，提交按宿主实际时长。
#[test]
fn timer_dismiss_preserves_interval_until_confirmed() {
    let mut connection = timer_test_open();
    timer::complete_onboarding(&mut connection, STARTED_AT, 30, true).expect("首次选择开始计时");
    let segment_id = timer_test_active_id(&connection).expect("活动段");
    let first_reminder = STARTED_AT + 1_800;
    let dismissed_at = STARTED_AT + 1_980;
    let reopened_at = dismissed_at + 420;
    let submitted_at = reopened_at + 1_020;
    let edits = serde_json::from_value(timer_test_edits_json()).expect("解析草稿");

    let before = serde_json::to_value(timer::snapshot(&connection, first_reminder - 1).unwrap()).unwrap();
    assert_eq!(before["reminderAt"], first_reminder);
    db::settings_update(&connection, 7, true, true).expect("修改提醒间隔为七分钟");
    timer::dismiss(&mut connection, dismissed_at, &segment_id, Some(&edits)).expect("关闭确认窗");
    let waiting = serde_json::to_value(timer::snapshot(&connection, reopened_at - 1).unwrap()).unwrap();
    assert_eq!(waiting["reminderAt"], reopened_at);
    assert_eq!(timer_test_active_id(&connection).as_deref(), Some(segment_id.as_str()));
    let context = serde_json::to_value(timer::current(&connection, reopened_at, Some(&segment_id), None).unwrap()).unwrap();
    assert_eq!(context["draft"]["note"], "活动草稿");
    assert!(timer_test_entries(&connection).is_empty());

    timer::submit(&mut connection, submitted_at, &segment_id, &edits).expect("完成动态确认");
    let snapshot = serde_json::to_value(timer::snapshot(&connection, submitted_at).unwrap()).unwrap();
    assert_eq!(snapshot["startedAt"], submitted_at);
    assert_eq!(snapshot["reminderAt"], submitted_at + 420);
    assert_ne!(timer_test_active_id(&connection).as_deref(), Some(segment_id.as_str()));
    assert_eq!(timer_test_entries(&connection), vec![(segment_id, STARTED_AT, submitted_at, "confirmed".into())]);
}

/// TM-07 确认事务推进计时失败时保留草稿，重试和迟到请求不会生成重复流水。
#[test]
fn timer_submit_failure_preserves_draft_and_retry_commits_once() {
    let mut connection = timer_test_open();
    timer::complete_onboarding(&mut connection, STARTED_AT, 30, true).unwrap();
    let segment_id = timer_test_active_id(&connection).unwrap();
    let edits = serde_json::from_value(timer_test_edits_json()).unwrap();
    timer::save_draft(&mut connection, STARTED_AT + 30, &segment_id, &edits).unwrap();
    connection.execute_batch("CREATE TEMP TRIGGER fail_submit BEFORE UPDATE OF active_interval_id ON timer_state BEGIN SELECT RAISE(ABORT, '故障注入'); END;").unwrap();
    let submitted_at = STARTED_AT + 1_800;
    assert!(timer::submit(&mut connection, submitted_at, &segment_id, &edits).is_err());
    assert!(timer_test_entries(&connection).is_empty());
    let current = timer::current(&connection, submitted_at, Some(&segment_id), None).unwrap();
    assert_eq!(current.draft.unwrap().note.as_deref(), Some("活动草稿"));

    connection.execute_batch("DROP TRIGGER fail_submit;").unwrap();
    timer::submit(&mut connection, submitted_at, &segment_id, &edits).unwrap();
    let next_segment_id = timer_test_active_id(&connection);
    let _ = timer::submit(&mut connection, submitted_at + 1, &segment_id, &edits);
    assert_eq!(timer_test_active_id(&connection), next_segment_id);
    assert_eq!(timer_test_entries(&connection), vec![(segment_id, STARTED_AT, submitted_at, "confirmed".into())]);
}

/// TM-02 已有边界固定，宿主按提交结束秒数分配末段。
#[test]
fn timer_submit_uses_actual_time_for_growing_last_segment() {
    let task = json!({"kind":"task","task":{"kind":"draft","clientKey":"task-1"}});
    let rest = json!({"kind":"rest","note":"休息备注"});
    let unallocated = json!({"kind":"unallocated"});
    for (segments, task_seconds, rest_seconds) in [
        ([rest.clone(), unallocated.clone(), task.clone()], 960, 600),
        ([task.clone(), unallocated.clone(), rest.clone()], 600, 960),
        ([task, rest, unallocated], 600, 600),
    ] {
        let mut connection = timer_test_open();
        timer::complete_onboarding(&mut connection, STARTED_AT, 30, true).unwrap();
        let segment_id = timer_test_active_id(&connection).unwrap();
        let edits = serde_json::from_value(json!({
            "newTasks":[{"clientKey":"task-1","name":"完成工作","tagId":"development"}],
            "segments":segments,
            "boundariesSeconds":[600,1200],
            "completeTasks":[{"kind":"draft","clientKey":"task-1"}]
        })).expect("解析分配 DTO");

        timer::submit(&mut connection, STARTED_AT + 2_160, &segment_id, &edits).expect("按真实时点提交");
        let entry = serde_json::to_value(db::entry_get(&connection, &segment_id).unwrap()).unwrap();
        assert_eq!(entry["restSeconds"], rest_seconds);
        assert_eq!(entry["restNote"], "休息备注");
        assert_eq!(entry["allocations"][0]["durationSeconds"], task_seconds);
        assert_eq!(entry["unallocatedSeconds"], 2_160 - rest_seconds - task_seconds);
        let status: String = connection.query_row("SELECT status FROM tasks", [], |row| row.get(0)).unwrap();
        assert_eq!(status, "completed");
    }
}

/// TM-03 暂停生成固定流水，未补标时也可以直接继续。
#[test]
fn timer_pause_seals_undefined_and_resume_begins_new_interval() {
    let mut connection = timer_test_open();
    timer::complete_onboarding(&mut connection, STARTED_AT, 30, true).unwrap();
    let segment_id = timer_test_active_id(&connection).unwrap();
    let edits = serde_json::from_value(timer_test_edits_json()).unwrap();
    timer::dismiss(&mut connection, STARTED_AT + 480, &segment_id, Some(&edits)).unwrap();
    timer::pause(&mut connection, STARTED_AT + 600).unwrap();
    assert_eq!(timer_test_active_id(&connection), None);
    let original = vec![(segment_id.clone(), STARTED_AT, STARTED_AT + 600, "undefined".into())];
    assert_eq!(timer_test_entries(&connection), original);

    timer::resume(&mut connection, STARTED_AT + 1_200).unwrap();
    assert_ne!(timer_test_active_id(&connection).as_deref(), Some(segment_id.as_str()));
    assert_eq!(timer_test_entries(&connection), original);
    let draft = connection.query_row("SELECT payload_json FROM confirmation_drafts WHERE interval_id = ?1", [&segment_id], |row| row.get::<_, String>(0)).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&draft).unwrap()["note"], "活动草稿");
}

/// TM-04 无正时长的暂停不生成流水，重启保持暂停。
#[test]
fn timer_pause_with_no_elapsed_seconds_leaves_no_entry() {
    let mut connection = timer_test_open();
    timer::complete_onboarding(&mut connection, STARTED_AT, 30, true).unwrap();
    timer::pause(&mut connection, STARTED_AT).unwrap();
    timer::startup(&mut connection, STARTED_AT + 600).unwrap();
    let snapshot = serde_json::to_value(timer::snapshot(&connection, STARTED_AT + 600).unwrap()).unwrap();
    assert_eq!(snapshot["status"], "paused");
    assert_eq!(timer_test_active_id(&connection), None);
    assert!(timer_test_entries(&connection).is_empty());
}

/// TM-05 正常收口取离开时点，异常恢复取最后已保存的检查点。
#[test]
fn timer_startup_distinguishes_clean_exit_and_checkpoint_recovery() {
    for clean_exit in [true, false] {
        let directory = tempfile::tempdir().expect("创建隔离数据库目录");
        let database_path = directory.path().join("recovery.sqlite3");
        let mut connection = db::open(&database_path).expect("打开测试库");
        timer::complete_onboarding(&mut connection, STARTED_AT, 30, true).unwrap();
        let original_id = timer_test_active_id(&connection).unwrap();
        let edits = serde_json::from_value(timer_test_edits_json()).unwrap();
        timer::dismiss(&mut connection, STARTED_AT + 1_140, &original_id, Some(&edits)).unwrap();
        timer::checkpoint(&mut connection, STARTED_AT + 1_200).unwrap();
        if clean_exit {
            timer::shutdown(&mut connection, STARTED_AT + 1_243).unwrap();
        }

        drop(connection);
        let mut connection = db::open(&database_path).expect("重开实际数据库文件");

        let restarted_at = STARTED_AT + 3_600;
        timer::startup(&mut connection, restarted_at).unwrap();
        let expected_end = STARTED_AT + if clean_exit { 1_243 } else { 1_200 };
        assert_eq!(timer_test_entries(&connection), vec![(original_id.clone(), STARTED_AT, expected_end, "undefined".into())]);
        let new_id = timer_test_active_id(&connection).unwrap();
        assert_ne!(new_id, original_id);
        let snapshot = serde_json::to_value(timer::snapshot(&connection, restarted_at).unwrap()).unwrap();
        assert_eq!(snapshot["startedAt"], restarted_at);
        let saved_draft = connection.query_row("SELECT payload_json FROM confirmation_drafts WHERE interval_id = ?1", [&original_id], |row| row.get::<_, String>(0)).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&saved_draft).unwrap()["note"], "活动草稿");
    }
}

/// TM-06 中途失败后恢复原运行段，重试不会生成额外流水。
#[test]
fn timer_startup_recovery_rolls_back_before_replacing_active_segment() {
    let mut connection = timer_test_open();
    timer::complete_onboarding(&mut connection, STARTED_AT, 30, true).unwrap();
    let original_id = timer_test_active_id(&connection).unwrap();
    timer::checkpoint(&mut connection, STARTED_AT + 60).unwrap();
    connection.execute_batch("CREATE TEMP TRIGGER fail_recovery BEFORE UPDATE OF active_interval_id ON timer_state BEGIN SELECT RAISE(ABORT, '故障注入'); END;").unwrap();
    let restarted_at = STARTED_AT + 600;
    assert!(timer::startup(&mut connection, restarted_at).is_err());
    assert!(timer_test_entries(&connection).is_empty());
    assert_eq!(timer_test_active_id(&connection).as_deref(), Some(original_id.as_str()));

    connection.execute_batch("DROP TRIGGER fail_recovery;").unwrap();
    timer::startup(&mut connection, restarted_at).unwrap();
    let entries = timer_test_entries(&connection);
    assert_eq!(entries, vec![(original_id, STARTED_AT, STARTED_AT + 60, "undefined".into())]);
}

/// TM-08 首启等待用户选择，稍后开始时以用户点击时刻作为首段起点。
#[test]
fn timer_first_use_requires_an_explicit_start_choice() {
    use timer::TimerStatus;

    let mut connection = timer_test_open();
    let fresh = timer::startup(&mut connection, STARTED_AT).expect("启动新库");
    assert_eq!(fresh.status, TimerStatus::Idle);
    assert!(fresh.active_segment_id.is_none());

    let chose_later = timer::complete_onboarding(&mut connection, STARTED_AT + 1, 7, false)
        .expect("保存设置，选择暂不开始");
    assert_eq!(chose_later.status, TimerStatus::Idle);
    assert_eq!(db::settings_get(&connection).unwrap().reminder_interval_minutes, 7);
    let reopened = timer::startup(&mut connection, STARTED_AT + 600).expect("普通重启");
    assert_eq!(reopened.status, TimerStatus::Idle);

    let started_at = STARTED_AT + 610;
    let started = timer::resume(&mut connection, started_at).expect("用户明确开始计时");
    assert_eq!(started.status, TimerStatus::Running);
    assert_eq!(started.started_at, Some(started_at));
    assert_eq!(started.reminder_at, Some(started_at + 420));
    assert!(timer_test_entries(&connection).is_empty());

    let repeated = timer::complete_onboarding(&mut connection, started_at + 12, 30, true)
        .expect("重复提交首次设置不推进活动段");
    assert_eq!(repeated.active_segment_id, started.active_segment_id);
    assert_eq!(repeated.started_at, Some(started_at));
    assert_eq!(db::settings_get(&connection).unwrap().reminder_interval_minutes, 7);
}

/// TM-09 确认草稿保存已有任务标签，提交失败时标签保留原值。
#[test]
fn timer_retags_existing_task_only_after_confirmation_commits() {
    let mut connection = timer_test_open();
    timer::complete_onboarding(&mut connection, STARTED_AT, 30, true).unwrap();
    let segment_id = timer_test_active_id(&connection).unwrap();
    let input = serde_json::from_value(json!({"name":"已有任务","tagId":"development"})).unwrap();
    let task = db::task_create_in(&connection, &input, STARTED_AT).unwrap();
    let edits = serde_json::from_value(json!({
        "segments":[{"kind":"task","task":{"kind":"existing","taskId":task.id}}],
        "taskTags":[{"taskId":task.id,"tagId":"meeting"}]
    })).unwrap();
    let submitted_at = STARTED_AT + 120;
    timer::save_draft(&mut connection, submitted_at - 1, &segment_id, &edits).unwrap();
    let current = timer::current(&connection, submitted_at, Some(&segment_id), None).unwrap();
    assert_eq!(serde_json::to_value(current.draft).unwrap()["taskTags"][0]["tagId"], "meeting");
    assert_eq!(db::task_list(&connection).unwrap()[0].tag_id, "development");
    connection.execute_batch("CREATE TEMP TRIGGER fail_retag BEFORE UPDATE OF active_interval_id ON timer_state BEGIN SELECT RAISE(ABORT, '故障注入'); END;").unwrap();
    assert!(timer::submit(&mut connection, submitted_at, &segment_id, &edits).is_err());
    let task = &db::task_list(&connection).unwrap()[0];
    assert_eq!(task.tag_id, "development");
    assert_eq!(task.status, db::TaskStatus::NotStarted);
    connection.execute_batch("DROP TRIGGER fail_retag;").unwrap();

    timer::submit(&mut connection, submitted_at, &segment_id, &edits).unwrap();
    let task = &db::task_list(&connection).unwrap()[0];
    assert_eq!(task.tag_id, "meeting");
    assert_eq!(task.status, db::TaskStatus::InProgress);
    assert_eq!(db::entry_get(&connection, &segment_id).unwrap().allocations[0].duration_seconds, 120);
}

/// 确认带时长的待开始任务后自动开始，完成动作与已完成状态仍优先。
#[test]
fn timer_confirm_starts_allocated_tasks_and_keeps_completion() {
    let mut connection = timer_test_open();
    let started = timer::complete_onboarding(&mut connection, STARTED_AT, 30, true).unwrap();
    let segment_id = started.active_segment_id.unwrap();
    let new_task = |name| db::TaskInput {
        name: String::from(name),
        tag_id: None,
        note: None,
    };
    let allocated = db::task_create_in(&connection, &new_task("已有任务"), STARTED_AT).unwrap();
    let done = db::task_create_in(&connection, &new_task("已完成任务"), STARTED_AT).unwrap();
    db::task_status_set_in(
        &connection,
        &done.id,
        db::TaskStatus::Completed,
        STARTED_AT + 1,
    )
    .unwrap();
    let edits = serde_json::from_value(json!({
        "newTasks":[{"clientKey":"started", "name":"新增任务"}, {"clientKey":"done", "name":"随确认完成"}],
        "segments":[
            {"kind":"task", "task":{"kind":"existing", "taskId":allocated.id}},
            {"kind":"task", "task":{"kind":"existing", "taskId":done.id}},
            {"kind":"task", "task":{"kind":"draft", "clientKey":"started"}},
            {"kind":"task", "task":{"kind":"draft", "clientKey":"done"}}
        ],
        "boundariesSeconds":[60, 120, 180],
        "completeTasks":[{"kind":"draft", "clientKey":"done"}]
    })).unwrap();

    let submitted_at = STARTED_AT + 181;
    timer::submit(&mut connection, submitted_at, &segment_id, &edits).unwrap();
    let tasks = db::task_list(&connection).unwrap();
    let task = |name| tasks.iter().find(|task| task.name == name).unwrap();
    assert_eq!(task("已有任务").status, db::TaskStatus::InProgress);
    assert_eq!(task("新增任务").status, db::TaskStatus::InProgress);
    assert_eq!(task("已完成任务").status, db::TaskStatus::Completed);
    assert_eq!(task("已完成任务").completed_at, Some(STARTED_AT + 1));
    assert_eq!(task("随确认完成").status, db::TaskStatus::Completed);
    assert_eq!(task("随确认完成").completed_at, Some(submitted_at));
    assert_eq!(task("随确认完成").total_seconds, 1);
}

/// 不足两分钟向上取整，休息也占一个名额，过时布局能保存但不能提交。
#[test]
fn timer_confirm_limits_segments_to_rounded_minutes() {
    let mut connection = timer_test_open();
    let started = timer::complete_onboarding(&mut connection, STARTED_AT, 30, true).unwrap();
    let segment_id = started.active_segment_id.unwrap();
    let mut edits: timer::ConfirmationEdits = serde_json::from_value(json!({
        "newTasks":[{"clientKey":"work", "name":"短时任务"}],
        "segments":[
            {"kind":"task", "task":{"kind":"draft", "clientKey":"work"}}, {"kind":"rest"}
        ],
        "boundariesSeconds":[25]
    })).unwrap();

    timer::dismiss(&mut connection, STARTED_AT + 45, &segment_id, Some(&edits)).unwrap();
    let over_capacity =
        timer::submit(&mut connection, STARTED_AT + 60, &segment_id, &edits).unwrap_err();
    assert_eq!(over_capacity.code, "ALLOCATION_EXCEEDS_ENTRY");
    edits.boundaries_seconds[0] = 61;
    let zero_tail = timer::submit(&mut connection, STARTED_AT + 61, &segment_id, &edits).unwrap_err();
    assert_eq!(zero_tail.code, "ALLOCATION_EXCEEDS_ENTRY");
    assert!(db::task_list(&connection).unwrap().is_empty());
    assert!(timer_test_entries(&connection).is_empty());
    let context = timer::current(&connection, STARTED_AT + 61, Some(&segment_id), None).unwrap();
    assert_eq!(context.draft.unwrap().boundaries_seconds, vec![25]);

    edits.boundaries_seconds[0] = 60;
    timer::submit(&mut connection, STARTED_AT + 61, &segment_id, &edits).unwrap();
    let entry = db::entry_get(&connection, &segment_id).unwrap();
    assert_eq!(entry.allocations[0].duration_seconds, 60);
    assert_eq!(entry.rest_seconds, 1);
}
