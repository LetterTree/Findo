//! 通过仓储和计时接口验证历史空档、重叠校验以及原记录补标。

use finedo::{db, timer};
use serde_json::json;
use std::path::Path;

const STARTED_AT: i64 = 1_795_879_200;

/// 构造没有任务分配的手动补录请求。
fn history_test_manual(started_at: i64, ended_at: i64) -> db::EntryChanges {
    serde_json::from_value(json!({"startedAt": started_at, "endedAt": ended_at})).unwrap()
}

/// DB-02 历史空档可以补录，半开区间相邻合法，覆盖已有或活动时间不合法。
#[test]
fn history_manual_entries_reject_overlap_and_allow_adjacent_ranges() {
    let mut connection = db::open(Path::new(":memory:")).unwrap();
    let now = STARTED_AT + 900;
    timer::complete_onboarding(&mut connection, STARTED_AT + 600, 30, true).unwrap();
    let first = db::entry_create_manual(
        &mut connection,
        history_test_manual(STARTED_AT, STARTED_AT + 120),
        now,
    )
    .expect("补录历史空档");
    assert_eq!(first.unallocated_seconds, Some(120));
    let second = db::entry_create_manual(
        &mut connection,
        history_test_manual(STARTED_AT + 120, STARTED_AT + 600),
        now,
    )
    .expect("允许相邻的半开区间");
    assert_eq!(second.unallocated_seconds, Some(480));
    for (started_at, ended_at) in [(STARTED_AT + 119, STARTED_AT + 121), (STARTED_AT + 600, STARTED_AT + 700)] {
        let result = db::entry_create_manual(
            &mut connection,
            history_test_manual(started_at, ended_at),
            now,
        );
        assert!(result.is_err(), "已有流水或活动时间与补录发生重叠");
    }
}

/// DB-03 多条候选依次提示，补标原流水保留当前草稿。
#[test]
fn history_relabels_pending_entries_without_touching_active_draft() {
    let mut connection = db::open(Path::new(":memory:")).unwrap();
    let now = STARTED_AT + 1_800;
    timer::complete_onboarding(&mut connection, STARTED_AT, 30, true).unwrap();
    let first_id = timer::snapshot(&connection, STARTED_AT).unwrap().active_segment_id.unwrap();
    timer::pause(&mut connection, STARTED_AT + 120).unwrap();
    timer::resume(&mut connection, STARTED_AT + 600).unwrap();
    let second_id = timer::snapshot(&connection, STARTED_AT + 600).unwrap().active_segment_id.unwrap();
    timer::pause(&mut connection, STARTED_AT + 720).unwrap();
    timer::resume(&mut connection, now).unwrap();
    let active_id = timer::snapshot(&connection, now).unwrap().active_segment_id.unwrap();
    let edits = serde_json::from_value(json!({"note":"保留活动草稿"})).unwrap();
    timer::dismiss(&mut connection, now, &active_id, Some(&edits)).unwrap();
    let original_snapshot = serde_json::to_value(timer::snapshot(&connection, now).unwrap()).unwrap();

    let no_anchor = timer::current(&connection, now, Some(&active_id), None).unwrap();
    assert!(no_anchor.pending_gap.is_none());
    db::entry_create_manual(
        &mut connection,
        history_test_manual(STARTED_AT - 120, STARTED_AT),
        now,
    )
    .unwrap();
    let latest = timer::current(&connection, now, Some(&active_id), None).unwrap();
    assert_eq!(latest.pending_gap.unwrap().id, second_id);
    let lower_bound_at = latest.lower_bound_at;

    for (entry_id, started_at) in [(&second_id, STARTED_AT + 600), (&first_id, STARTED_AT)] {
        let context = timer::current(&connection, now, Some(&active_id), lower_bound_at).unwrap();
        assert_eq!(&context.pending_gap.unwrap().id, entry_id);
        let changes = serde_json::from_value(json!({
            "expectedMarkStatus": "undefined", "segments": [{"kind":"rest", "note":"补标休息"}]
        }))
        .unwrap();
        let updated = db::entry_update(&mut connection, entry_id, changes, now).unwrap();
        assert_eq!(&updated.id, entry_id);
        assert_eq!(updated.started_at, started_at);
        assert_eq!(updated.ended_at, started_at + 120);
        assert_eq!(updated.rest_seconds, 120);
    }

    let current = timer::current(&connection, now, Some(&active_id), lower_bound_at).unwrap();
    assert!(current.pending_gap.is_none());
    assert_eq!(current.draft.unwrap().note.as_deref(), Some("保留活动草稿"));
    assert_eq!(serde_json::to_value(current.timer).unwrap(), original_snapshot);
}

/// 固定提交沿用自动开始与时长上限，包含已有流水补标和手工补录。
#[test]
fn history_confirm_starts_tasks_and_checks_fixed_capacity() {
    let mut connection = db::open(Path::new(":memory:")).unwrap();
    let now = STARTED_AT + 600;
    let started = timer::complete_onboarding(&mut connection, STARTED_AT, 30, true).unwrap();
    let entry_id = started.active_segment_id.unwrap();
    timer::pause(&mut connection, STARTED_AT + 60).unwrap();
    let input = serde_json::from_value(json!({"name":"补标任务"})).unwrap();
    let task = db::task_create_in(&connection, &input, STARTED_AT).unwrap();
    let too_many = serde_json::from_value(json!({
        "expectedMarkStatus":"undefined",
        "segments":[{"kind":"task", "task":{"kind":"existing", "taskId":task.id}}, {"kind":"rest"}],
        "boundariesSeconds":[30]
    })).unwrap();
    let error = db::entry_update(&mut connection, &entry_id, too_many, now).unwrap_err();
    assert_eq!(error.code, "ALLOCATION_EXCEEDS_ENTRY");
    assert_eq!(
        db::task_list(&connection).unwrap()[0].status,
        db::TaskStatus::NotStarted
    );

    let relabel = serde_json::from_value(json!({
        "expectedMarkStatus":"undefined",
        "segments":[{"kind":"task", "task":{"kind":"existing", "taskId":task.id}}]
    })).unwrap();
    db::entry_update(&mut connection, &entry_id, relabel, now).unwrap();
    let manual = serde_json::from_value(json!({
        "startedAt": STARTED_AT + 60, "endedAt": STARTED_AT + 100,
        "newTasks":[{"clientKey":"manual", "name":"手工补录任务"}],
        "segments":[{"kind":"task", "task":{"kind":"draft", "clientKey":"manual"}}]
    })).unwrap();
    db::entry_create_manual(&mut connection, manual, now).unwrap();
    let tasks = db::task_list(&connection).unwrap();
    assert_eq!(tasks.len(), 2);
    assert!(tasks
        .iter()
        .all(|task| task.status == db::TaskStatus::InProgress));
}
