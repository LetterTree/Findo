//! 使用生产统计与导出入口核对跨日数据及三类耗时。

use finedo::{db, reports};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

/// 初始化两条连续的跨日报表流水，第二条保留未定义状态。
fn report_test_open_sample() -> Connection {
    let connection = db::open(Path::new(":memory:")).expect("初始化测试库");
    connection.execute_batch(r#"
        INSERT INTO tasks (id, name, tag_id, status, created_at, updated_at) VALUES
            ('a', '任务甲', 'development', 'in_progress', 1795879200, 1795879200),
            ('b', '任务乙', 'meeting', 'in_progress', 1795879200, 1795879200);
        INSERT INTO time_entries (id, source, mark_status, started_at, ended_at, rest_seconds, rest_note, created_at, updated_at) VALUES
            ('confirmed', 'dynamic_confirmation', 'confirmed', 1795879200, 1795884000, 720, '散步，放松', 1795884000, 1795884000),
            ('undefined', 'dynamic_confirmation', 'undefined', 1795884000, 1795884600, 0, NULL, 1795884600, 1795884600);
        INSERT INTO time_allocations (time_entry_id, task_id, position, duration_seconds) VALUES
            ('confirmed', 'a', 0, 2400), ('confirmed', 'b', 1, 1200);
    "#).expect("放入跨日样本");
    connection
}

/// 构造覆盖香港时区两个自然日的报告条件。
fn report_test_range() -> Value {
    json!({
        "range": {"period":"custom", "startDate":"2026-11-28", "endDateExclusive":"2026-11-30"},
        "timeZone":"Asia/Hong_Kong"
    })
}

/// RP-01 跨午夜分摊已确认类别，待补标区间一并计入未分配。
#[test]
fn reports_merge_all_unallocated_time_across_days() {
    let connection = report_test_open_sample();
    let input = serde_json::from_value(report_test_range()).expect("解析报表条件");
    let result = reports::statistics_query(&connection, input).expect("计算统计");
    let report = serde_json::to_value(result).expect("检查统计 DTO");

    assert_eq!(report["totals"], json!({
        "totalSeconds":5400, "workSeconds":3600, "restSeconds":720,
        "unallocatedSeconds":1080
    }));
    let daily_tasks = json!([{"taskId":"a", "seconds":1200}, {"taskId":"b", "seconds":600}]);
    assert_eq!(report["trend"], json!([
        {"date":"2026-11-28", "totalSeconds":2400, "workSeconds":1800, "restSeconds":360, "unallocatedSeconds":240, "byTask":daily_tasks},
        {"date":"2026-11-29", "totalSeconds":3000, "workSeconds":1800, "restSeconds":360, "unallocatedSeconds":840, "byTask":daily_tasks}
    ]));
    assert_eq!(report["byTask"][0]["taskId"], "a");
    assert_eq!(report["byTask"][0]["seconds"], 2_400);
    assert_eq!(report["byTag"].as_array().unwrap().len(), 2);
}

/// 将测试用 RFC 3339 时刻转换为储存使用的 UTC 秒数。
fn report_test_timestamp(value: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(value)
        .expect("测试时刻有效")
        .timestamp()
}

/// 写入一条带休息的确认流水，供今日图和统计共用。
fn report_test_add_rest(
    connection: &Connection,
    id: &str,
    start: &str,
    end: &str,
    rest_seconds: i64,
) {
    connection.execute(
        "INSERT INTO time_entries (id, source, mark_status, started_at, ended_at, rest_seconds, created_at, updated_at)
         VALUES (?1, 'manual_backfill', 'confirmed', ?2, ?3, ?4, ?3, ?3)",
        rusqlite::params![id, report_test_timestamp(start), report_test_timestamp(end), rest_seconds],
    ).expect("写入休息样本");
}

/// 任务日柱只聚合同一天的任务用时，有休息或无记录时任务切片为空。
#[test]
fn reports_trend_merges_task_allocations_per_day() {
    let connection = report_test_open_sample();
    for (id, start, end, rest) in [
        ("task-again", "2026-11-29T09:00:00+08:00", "2026-11-29T10:00:00+08:00", 900),
        ("only-rest", "2026-11-30T10:00:00+08:00", "2026-11-30T10:30:00+08:00", 1800),
    ] {
        report_test_add_rest(&connection, id, start, end, rest);
    }
    connection.execute(
        "INSERT INTO time_allocations (time_entry_id, task_id, position, duration_seconds)
         VALUES ('task-again', 'a', 0, 1800)",
        [],
    ).expect("添加同一天的第二笔任务用时");
    let input = serde_json::from_value(json!({
        "range":{"period":"custom","startDate":"2026-11-28","endDateExclusive":"2026-12-02"},
        "timeZone":"Asia/Hong_Kong"
    })).expect("解析跨日统计条件");
    let report = serde_json::to_value(reports::statistics_query(&connection, input).unwrap()).unwrap();
    let days = report["trend"].as_array().unwrap();
    assert_eq!(days[0]["byTask"], json!([{"taskId":"a", "seconds":1200}, {"taskId":"b", "seconds":600}]));
    assert_eq!(days[1]["byTask"], json!([{"taskId":"a", "seconds":3000}, {"taskId":"b", "seconds":600}]));
    assert_eq!(days[2]["restSeconds"], 1800);
    assert_eq!(days[2]["byTask"], json!([]));
    assert_eq!(days[3]["byTask"], json!([]));
}

/// 同一天只移除覆盖 04:00 的纯休息，核对边界和整体统计。
#[test]
fn reports_today_activity_excludes_rest_only_when_it_covers_four() {
    let connection = report_test_open_sample();
    let midnight = report_test_timestamp("2026-11-29T00:00:00+08:00");
    for (id, start, end, rest) in [
        ("morning-rest", "2026-11-29T04:00:00+08:00", "2026-11-29T06:00:00+08:00", 7200),
        ("ends-at-four", "2026-11-29T03:30:00+08:00", "2026-11-29T04:00:00+08:00", 1800),
        ("evening-mix", "2026-11-29T21:30:00+08:00", "2026-11-29T22:30:00+08:00", 1800),
    ] {
        report_test_add_rest(&connection, id, start, end, rest);
    }
    connection.execute(
        "INSERT INTO time_allocations (time_entry_id, task_id, position, duration_seconds)
         VALUES ('evening-mix', 'a', 0, 1800)",
        [],
    ).expect("写入晚间混合分配");

    let request = json!({"range":{"period":"day","anchorDate":"2026-11-29"}, "timeZone":"Asia/Hong_Kong"});
    let input = serde_json::from_value(request.clone()).expect("解析今日条件");
    let result = reports::today_activity_query(&connection, input).expect("计算今日分配");
    let activity = serde_json::to_value(result).expect("检查今日 DTO");
    let periods = activity["periods"].as_array().unwrap();
    assert_eq!(periods.len(), 3);
    assert_eq!(periods[0], json!({
        "id":"confirmed", "startedAt":midnight, "endedAt":midnight + 2400,
        "parts":[
            {"kind":"task","taskId":"a","taskName":"任务甲","seconds":1200},
            {"kind":"task","taskId":"b","taskName":"任务乙","seconds":600},
            {"kind":"rest","taskId":null,"taskName":null,"seconds":360},
            {"kind":"unallocated","taskId":null,"taskName":null,"seconds":240}
        ]
    }));
    assert_eq!(periods[1]["id"], "ends-at-four");
    assert_eq!(periods[1]["parts"][0]["seconds"], 1800);
    assert_eq!(periods[2]["id"], "evening-mix");
    assert_eq!(periods[2]["parts"][1]["seconds"], 1800);
    assert_eq!(activity["excludedRestSeconds"], 7200);

    let input = serde_json::from_value(request).expect("解析统计条件");
    let totals = serde_json::to_value(reports::statistics_query(&connection, input).unwrap()).unwrap();
    // 今日和统计都扣除命中的休息，统计额外包含待补标时间。
    assert_eq!(totals["totals"], json!({
        "totalSeconds":8400,"workSeconds":3600,"restSeconds":3960,"unallocatedSeconds":840
    }));
    let period_seconds: i64 = periods.iter().map(|period| {
        let seconds: i64 = period["parts"].as_array().unwrap().iter()
            .map(|part| part["seconds"].as_i64().unwrap()).sum();
        assert_eq!(seconds, period["endedAt"].as_i64().unwrap() - period["startedAt"].as_i64().unwrap());
        seconds
    }).sum();
    assert_eq!(period_seconds + 600, totals["totals"]["totalSeconds"].as_i64().unwrap());
}

/// 跨日记录各切片遵循原始区间判定，扣完休息仍保留任务和未分配。
#[test]
fn reports_today_activity_excludes_matching_rest_from_both_days() {
    let connection = db::open(Path::new(":memory:")).expect("初始化测试库");
    let start = "2026-11-29T23:00:00+08:00";
    let end = "2026-11-30T05:00:00+08:00";
    let midnight = report_test_timestamp("2026-11-30T00:00:00+08:00");
    report_test_add_rest(&connection, "mixed", start, end, 14_400);
    connection.execute_batch(
        "INSERT INTO tasks (id, name, tag_id, status, created_at, updated_at)
         VALUES ('focus', '今日工作', 'development', 'in_progress', 0, 0);
         INSERT INTO time_allocations (time_entry_id, task_id, position, duration_seconds)
         VALUES ('mixed', 'focus', 0, 3600);",
    ).expect("写入跨日任务分配");

    for (date, started_at, ended_at, part_seconds, excluded) in [
        ("2026-11-29", report_test_timestamp(start), midnight, 600, 2400),
        ("2026-11-30", midnight, report_test_timestamp(end), 3000, 12_000),
    ] {
        let input = serde_json::from_value(json!({
            "range":{"period":"day","anchorDate":date}, "timeZone":"Asia/Hong_Kong"
        })).expect("解析今日条件");
        let result = reports::today_activity_query(&connection, input).expect("计算当天分配");
        assert_eq!(serde_json::to_value(result).unwrap(), json!({
            "periods": [{"id":"mixed", "startedAt":started_at, "endedAt":ended_at, "parts":[
                {"kind":"task","taskId":"focus","taskName":"今日工作","seconds":part_seconds},
                {"kind":"unallocated","taskId":null,"taskName":null,"seconds":part_seconds}
            ]}],
            "excludedRestSeconds": excluded
        }));

        // 统计当天和所在周各自只有这段记录的当天切片。
        for period in ["day", "week"] {
            let input = serde_json::from_value(json!({
                "range":{"period":period,"anchorDate":date}, "timeZone":"Asia/Hong_Kong"
            })).expect("解析当天或当周统计条件");
            let report = serde_json::to_value(reports::statistics_query(&connection, input).unwrap()).unwrap();
            let expected = json!({
                "totalSeconds":part_seconds * 2, "workSeconds":part_seconds,
                "restSeconds":0, "unallocatedSeconds":part_seconds
            });
            assert_eq!(report["totals"], expected);
            let trend = report["trend"].as_array().unwrap();
            let day = trend.iter().find(|item| item["date"] == date).expect("趋势包含查询当天");
            assert_eq!(day["totalSeconds"], expected["totalSeconds"]);
            assert_eq!(day["restSeconds"], 0);
        }
    }

    let mut request = json!({"range":{"period":"month","anchorDate":"2026-11-30"}, "timeZone":"Asia/Hong_Kong"});
    let input = serde_json::from_value(request.clone()).expect("解析月统计条件");
    let report = serde_json::to_value(reports::statistics_query(&connection, input).unwrap()).unwrap();
    assert_eq!(report["totals"], json!({"totalSeconds":7200, "workSeconds":3600, "restSeconds":0, "unallocatedSeconds":3600}));
    assert_eq!(report["byTask"][0]["seconds"], 3600);
    assert_eq!(report["byTag"][0]["seconds"], 3600);

    // 两种导出均包含同一笔跨日记录的全部分类时长。
    let directory = tempfile::tempdir().expect("创建隔离导出目录");
    for format in ["csv", "xlsx"] {
        request["format"] = json!(format);
        let input = serde_json::from_value(request.clone()).expect("解析导出条件");
        let path = directory.path().join(format!("finedo.{format}"));
        let export = reports::export_time_entries(&connection, input, &path).expect("完成导出");
        let metadata = serde_json::to_value(export).unwrap();
        assert_eq!(metadata["exportedSeconds"], 21600);
        assert_eq!(metadata["rowCount"], 6);
    }
}

/// 夏令时开始日使用本地 04:00，边界两侧的短休息各自判定。
#[test]
fn reports_today_activity_uses_local_four_on_dst_date() {
    let connection = db::open(Path::new(":memory:")).expect("初始化测试库");
    report_test_add_rest(&connection, "dst-before-four", "2026-03-08T03:30:00-04:00", "2026-03-08T04:00:00-04:00", 1800);
    report_test_add_rest(&connection, "dst-covers-four", "2026-03-08T04:00:00-04:00", "2026-03-08T04:30:00-04:00", 1800);
    let input = serde_json::from_value(json!({
        "range":{"period":"day","anchorDate":"2026-03-08"}, "timeZone":"America/New_York"
    })).expect("解析今日条件");
    let result = reports::today_activity_query(&connection, input).expect("计算今日分配");
    let activity = serde_json::to_value(result).expect("检查今日 DTO");
    assert_eq!(activity["periods"].as_array().unwrap().len(), 1);
    assert_eq!(activity["periods"][0]["id"], "dst-before-four");
    assert_eq!(activity["periods"][0]["parts"][0]["seconds"], 1800);
    assert_eq!(activity["excludedRestSeconds"], 1800);

    let input = serde_json::from_value(json!({
        "range":{"period":"day","anchorDate":"2026-03-08"}, "timeZone":"America/New_York"
    })).expect("解析统计条件");
    let result = reports::statistics_query(&connection, input).expect("计算当地统计");
    let report = serde_json::to_value(result).expect("读取统计结果");
    assert_eq!(report["totals"]["restSeconds"], 1800);
    assert_eq!(report["trend"][0]["totalSeconds"], 1800);
}

/// RP-02 导出 CSV 对账统一分类及原始标记状态，并验证 XLSX 容器生成。
#[test]
fn reports_export_preserves_category_totals_and_rest_note() {
    let connection = report_test_open_sample();
    let directory = tempfile::tempdir().expect("创建隔离导出目录");
    let csv_path = directory.path().join("finedo.csv");
    let xlsx_path = directory.path().join("finedo.xlsx");
    for (format, path) in [("csv", &csv_path), ("xlsx", &xlsx_path)] {
        let mut request = report_test_range();
        request["format"] = json!(format);
        let input = serde_json::from_value(request).expect("解析导出条件");
        let result = reports::export_time_entries(&connection, input, path).expect("导出指定格式");
        let metadata = serde_json::to_value(result).expect("读取导出结果");
        assert_eq!(metadata["exportedSeconds"], 5_400);
        assert_eq!(metadata["rowCount"], 9);
    }

    let csv_bytes = fs::read(&csv_path).expect("读取导出的 CSV");
    let data = csv_bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).expect("CSV 含 UTF-8 BOM");
    let mut reader = csv::Reader::from_reader(data);
    let headers = reader.headers().unwrap().clone();
    let category_index = headers.iter().position(|column| column == "row_type").unwrap();
    let status_index = headers.iter().position(|column| column == "mark_status").unwrap();
    let seconds_index = headers.iter().position(|column| column == "exported_seconds").unwrap();
    let mut seconds_by_category = std::collections::BTreeMap::new();
    let mut unallocated_by_status = std::collections::BTreeMap::new();
    let mut found_rest_note = false;
    for row in reader.records() {
        let row = row.expect("读取导出行");
        let category = row.get(category_index).unwrap();
        let seconds = row.get(seconds_index).unwrap().parse::<i64>().unwrap();
        *seconds_by_category.entry(category.to_owned()).or_insert(0) += seconds;
        if category == "unallocated" {
            let status = row.get(status_index).unwrap();
            *unallocated_by_status.entry(status.to_owned()).or_insert(0) += seconds;
        }
        found_rest_note |= category == "rest" && row.iter().any(|field| field == "散步，放松");
    }
    assert_eq!(seconds_by_category.len(), 3);
    assert_eq!(seconds_by_category.get("task"), Some(&3_600));
    assert_eq!(seconds_by_category.get("rest"), Some(&720));
    assert_eq!(seconds_by_category.get("unallocated"), Some(&1_080));
    assert_eq!(unallocated_by_status.get("confirmed"), Some(&480));
    assert_eq!(unallocated_by_status.get("undefined"), Some(&600));
    assert!(found_rest_note);
    let xlsx_bytes = fs::read(xlsx_path).expect("读取导出的 XLSX");
    assert!(xlsx_bytes.starts_with(b"PK\x03\x04"));
    if let Some(evidence_directory) = std::env::var_os("FINEDO_EXPORT_TEST_EVIDENCE") {
        let evidence_directory = Path::new(&evidence_directory);
        fs::write(evidence_directory.join("finedo.csv"), csv_bytes).expect("保存 CSV 测试证据");
        fs::write(evidence_directory.join("finedo.xlsx"), xlsx_bytes).expect("保存 XLSX 测试证据");
    }
}
