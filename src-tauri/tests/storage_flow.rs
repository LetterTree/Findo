//! 验证生产迁移、托盘驻留偏好和仍含 WAL 提交的在线备份。

use finedo::{db, timer, transfer};
use rusqlite::Connection;
use serde_json::json;

const STARTED_AT: i64 = 1_795_879_200;

/// DB-06 从 v1 文件升级后保留已有设置和业务数据，旧用户跳过首次设置。
#[test]
fn storage_migrates_existing_v1_without_resetting_preferences() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("existing.sqlite3");
    let previous = Connection::open(&path).unwrap();
    previous
        .execute_batch(include_str!("../migrations/001_init.sql"))
        .unwrap();
    previous
        .execute_batch(
            "PRAGMA user_version = 1;
            UPDATE settings SET reminder_interval_minutes = 17, always_on_top = 0;
            INSERT INTO tasks (id, name, tag_id, status, created_at, updated_at)
            VALUES ('seed', '旧库任务', 'development', 'in_progress', 100, 100);",
        )
        .unwrap();
    drop(previous);

    let current = db::open(&path).expect("升级 v1 库");
    let version: i64 = current
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 3);
    let settings = db::settings_get(&current).unwrap();
    assert_eq!(settings.reminder_interval_minutes, 17);
    assert!(!settings.always_on_top);
    assert!(settings.tray_resident);
    assert!(settings.onboarding_completed_at.is_some());
    let tasks = db::task_list(&current).unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].name, "旧库任务");
}

/// 从 v2 修复确认后仍待开始的旧任务，保留确认后的手动变更。
#[test]
fn storage_migrates_allocated_tasks_without_overriding_later_updates() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("existing-v2.sqlite3");
    let previous = Connection::open(&path).unwrap();
    previous
        .execute_batch(include_str!("../migrations/001_init.sql"))
        .unwrap();
    previous
        .execute_batch(include_str!("../migrations/002_preferences.sql"))
        .unwrap();
    previous.execute_batch(
        "PRAGMA user_version = 2;
        INSERT INTO tasks (id, name, tag_id, status, created_at, updated_at, completed_at)
        VALUES ('old', '旧状态', 'development', 'not_started', 10, 10, NULL),
               ('inline', '确认中新增', 'development', 'not_started', 100, 100, NULL),
               ('manual', '稍后手动修改', 'development', 'not_started', 10, 110, NULL),
               ('unused', '无流水', 'development', 'not_started', 10, 10, NULL),
               ('done', '已有完成', 'development', 'completed', 10, 90, 90);
        INSERT INTO time_entries (id, source, mark_status, started_at, ended_at, created_at, updated_at)
        VALUES ('record', 'dynamic_confirmation', 'confirmed', 10, 100, 100, 115);
        INSERT INTO time_allocations (time_entry_id, task_id, position, duration_seconds)
        VALUES ('record', 'old', 0, 20), ('record', 'inline', 1, 25),
               ('record', 'manual', 2, 25), ('record', 'done', 3, 20);",
    ).unwrap();
    drop(previous);

    let current = db::open(&path).unwrap();
    let tasks = db::task_list(&current).unwrap();
    let task = |id| tasks.iter().find(|task| task.id == id).unwrap();
    assert_eq!(task("old").status, db::TaskStatus::InProgress);
    assert_eq!(task("old").updated_at, 10);
    assert_eq!(task("inline").status, db::TaskStatus::InProgress);
    assert_eq!(task("manual").status, db::TaskStatus::NotStarted);
    assert_eq!(task("unused").status, db::TaskStatus::NotStarted);
    assert_eq!(task("done").status, db::TaskStatus::Completed);
    assert_eq!(task("done").completed_at, Some(90));
    assert_eq!(db::entry_get(&current, "record").unwrap().allocations.len(), 4);
}

/// DB-07 托盘驻留默认开启，用户关闭后重新打开数据库仍然关闭。
#[test]
fn storage_keeps_tray_residency_choice_across_reopened_database() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.sqlite3");
    let database = db::open(&path).unwrap();
    let initial = db::settings_get(&database).unwrap();
    assert!(initial.tray_resident);
    assert!(initial.onboarding_completed_at.is_none());

    db::settings_update(&database, 15, false, false).expect("保存关闭托盘驻留");
    drop(database);
    let reopened = db::open(&path).unwrap();
    let settings = db::settings_get(&reopened).unwrap();
    assert!(!settings.tray_resident);
    assert!(!settings.always_on_top);
    assert_eq!(settings.reminder_interval_minutes, 15);
}

/// DB-08 Findo 备份包含仍在 WAL 的提交，并且可恢复到独立数据库。
#[test]
fn storage_backup_includes_committed_wal_and_restores_as_standalone_copy() {
    let directory = tempfile::tempdir().unwrap();
    let source_dir = directory.path().join("source");
    let backup_dir = directory.path().join("backup");
    std::fs::create_dir(&source_dir).unwrap();
    std::fs::create_dir(&backup_dir).unwrap();
    let source_path = source_dir.join("finedo.sqlite3");
    let backup_path = backup_dir.join("manual.findo");
    let mut database = db::open(&source_path).unwrap();
    database
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA wal_autocheckpoint = 0;")
        .unwrap();

    timer::complete_onboarding(&mut database, STARTED_AT, 15, true).unwrap();
    let segment_id = timer::snapshot(&database, STARTED_AT)
        .unwrap()
        .active_segment_id
        .unwrap();
    let edits = serde_json::from_value(json!({
        "newTasks": [{"clientKey":"backup-task", "name":"备份验证任务", "tagId":"development"}],
        "segments": [
            {"kind":"task", "task":{"kind":"draft", "clientKey":"backup-task"}},
            {"kind":"rest", "note":"休息备注"}
        ],
        "boundariesSeconds": [60]
    }))
    .unwrap();
    timer::submit(&mut database, STARTED_AT + 90, &segment_id, &edits).unwrap();
    let wal_size = std::fs::metadata(source_dir.join("finedo.sqlite3-wal"))
        .expect("已提交数据仍在 WAL")
        .len();
    assert!(wal_size > 32);

    transfer::export_backup(&database, &backup_path).expect("在线导出仍打开的数据库");
    let data = transfer::read_import(&backup_path).expect("读取 Findo 文件");
    let mut backup = db::open(&backup_dir.join("restored.sqlite3")).expect("创建独立恢复库");
    transfer::replace_data(&mut backup, data, STARTED_AT + 90).expect("恢复业务数据");
    let integrity: String = backup
        .pragma_query_value(None, "integrity_check", |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    let tasks = db::task_list(&backup).unwrap();
    assert_eq!(tasks[0].name, "备份验证任务");
    let entry = db::entry_get(&backup, &segment_id).unwrap();
    assert_eq!(entry.rest_seconds, 30);
    assert_eq!(entry.rest_note.as_deref(), Some("休息备注"));
    assert_eq!(entry.allocations[0].duration_seconds, 60);
    assert_eq!(entry.allocations[0].task_id, tasks[0].id);
}
