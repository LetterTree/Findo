//! 统计与导出的只读模块。负责日期范围、跨日分摊和文件生成，宿主管理保存对话框，业务模块管理写入。

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use chrono::{DateTime, Datelike, Days, LocalResult, NaiveDate, SecondsFormat, TimeZone, Utc};
use chrono_tz::{GapInfo, Tz};
use rusqlite::{params, Connection, Row};
use rust_xlsxwriter::{Format, Workbook, Worksheet};
use serde::{Deserialize, Serialize};

use crate::{AppError, AppResult};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum EntrySource {
    // 动态确认产生的记录，包括退出或暂停时固化的未定义段。
    DynamicConfirmation,
    // 在历史流水中手动新增的记录。
    ManualBackfill,
}

impl EntrySource {
    /// 取得数据库中的记录来源值。
    fn reports_source_value(&self) -> &'static str {
        match self {
            Self::DynamicConfirmation => "dynamic_confirmation",
            Self::ManualBackfill => "manual_backfill",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "period",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
enum ReportRange {
    // 自然日。
    Day {
        anchor_date: NaiveDate,
    },
    // 周一到下个周一。
    Week {
        anchor_date: NaiveDate,
    },
    // 当月第一天到下个月第一天。
    Month {
        anchor_date: NaiveDate,
    },
    // 明确指定半开范围。
    Custom {
        start_date: NaiveDate,
        end_date_exclusive: NaiveDate,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatisticsInput {
    range: ReportRange,
    time_zone: String,
    source: Option<EntrySource>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    // 供 Excel 和文本工具读取的 UTF-8 CSV。
    Csv,
    // 带明细和摘要工作表的 Excel 文件。
    Xlsx,
}

impl ExportFormat {
    /// 提供给宿主保存对话框的文件扩展名。
    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Xlsx => "xlsx",
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportInput {
    #[serde(flatten)]
    report: StatisticsInput,
    pub format: ExportFormat,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReportRangeDto {
    start_date: NaiveDate,
    end_date_exclusive: NaiveDate,
    time_zone: String,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct DurationTotals {
    total_seconds: i64,
    work_seconds: i64,
    rest_seconds: i64,
    unallocated_seconds: i64,
}

impl DurationTotals {
    /// 按导出行类型累计时长，确保总量和各分类一同更新。
    fn reports_duration_add(&mut self, category: &Category, seconds: i64) {
        self.total_seconds += seconds;
        match category {
            Category::Task(_) => self.work_seconds += seconds,
            Category::Rest => self.rest_seconds += seconds,
            Category::Unallocated => self.unallocated_seconds += seconds,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TrendDay {
    date: NaiveDate,
    #[serde(flatten)]
    totals: DurationTotals,
    by_task: Vec<TrendTaskDuration>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TrendTaskDuration {
    task_id: String,
    seconds: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskDuration {
    task_id: String,
    task_name: String,
    tag_id: Option<String>,
    seconds: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TagDuration {
    tag_id: Option<String>,
    tag_name: String,
    seconds: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatisticsResult {
    range: ReportRangeDto,
    totals: DurationTotals,
    trend: Vec<TrendDay>,
    by_task: Vec<TaskDuration>,
    by_tag: Vec<TagDuration>,
    completed_task_count: i64,
    task_status_counts: BTreeMap<String, usize>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodayActivityResult {
    periods: Vec<TodayPeriod>,
    excluded_rest_seconds: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TodayPeriod {
    id: String,
    started_at: i64,
    ended_at: i64,
    parts: Vec<TodayPart>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TodayPart {
    task_id: Option<String>,
    task_name: Option<String>,
    kind: &'static str,
    seconds: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    status: &'static str,
    file_name: String,
    row_count: usize,
    exported_seconds: i64,
}

struct DayRange {
    date: NaiveDate,
    start: i64,
    end: i64,
}

struct Calendar {
    range: ReportRangeDto,
    zone: Tz,
    days: Vec<DayRange>,
}

struct TimeEntry {
    id: String,
    source: String,
    mark_status: String,
    start: i64,
    end: i64,
    rest_seconds: i64,
    rest_note: Option<String>,
    note: Option<String>,
    tasks: Vec<TaskAllocation>,
}

struct TaskAllocation {
    id: String,
    name: String,
    tag_id: Option<String>,
    tag_name: Option<String>,
    status: String,
    seconds: i64,
    note: Option<String>,
}

#[derive(Clone, Copy)]
enum Category<'entry> {
    // 任务分配进入工作时长和任务、标签统计。
    Task(&'entry TaskAllocation),
    // 休息独立计数。
    Rest,
    // 已确认时留空或尚待补标的时间，原始标记状态仍随明细导出。
    Unallocated,
}

impl Category<'_> {
    /// 取得统计分类对应的稳定导出类型。
    fn reports_row_type(&self) -> &'static str {
        match self {
            Self::Task(_) => "task",
            Self::Rest => "rest",
            Self::Unallocated => "unallocated",
        }
    }
}

struct Snapshot {
    entries: Vec<TimeEntry>,
    completed_task_count: i64,
}

struct ProjectedRow<'entry> {
    entry: &'entry TimeEntry,
    category: Category<'entry>,
    seconds: i64,
    day_index: usize,
    date: NaiveDate,
    slice_start: i64,
    slice_end: i64,
}

enum RestPolicy {
    // 统计工作台扣除覆盖凌晨四点的休息。
    ExcludeOvernight,
    // 导出摘要对应完整明细。
    IncludeAll,
}

/// 读取同一快照并计算总览、自然日趋势、任务和标签。
pub fn statistics_query(conn: &Connection, input: StatisticsInput) -> AppResult<StatisticsResult> {
    let calendar = reports_calendar_build(&input)?;
    let snapshot = reports_snapshot_read(conn, &input, &calendar)?;
    reports_statistics_build(&snapshot, calendar, RestPolicy::ExcludeOvernight)
}

/// 返回今日图的已确认区间和从今日汇总扣除的休息时长。
pub fn today_activity_query(
    conn: &Connection,
    input: StatisticsInput,
) -> AppResult<TodayActivityResult> {
    if !matches!(input.range, ReportRange::Day { .. }) {
        return Err(AppError::new("validation", "请选择一天查看时间分配。"));
    }
    let calendar = reports_calendar_build(&input)?;
    let day = &calendar.days[0];
    let source = input.source.as_ref().map(EntrySource::reports_source_value);
    let entries = reports_entries_read(conn, day.start, day.end, source)
        .map_err(reports_database_error)?;
    reports_today_periods(&entries, day, calendar.zone)
}

/// 将同一条确认流水的可见分类行归并成一根柱。
fn reports_today_periods(
    entries: &[TimeEntry],
    day: &DayRange,
    zone: Tz,
) -> AppResult<TodayActivityResult> {
    let mut result = TodayActivityResult::default();
    reports_rows_visit(entries, std::slice::from_ref(day), |row| {
        if row.entry.mark_status != "confirmed" {
            return Ok(());
        }
        if reports_row_is_excluded_rest(&row, zone)? {
            result.excluded_rest_seconds += row.seconds;
            return Ok(());
        }
        if result.periods.last().is_none_or(|period| period.id != row.entry.id) {
            result.periods.push(TodayPeriod {
                id: row.entry.id.clone(),
                started_at: row.slice_start,
                ended_at: row.slice_end,
                parts: Vec::new(),
            });
        }
        let (task_id, task_name) = match row.category {
            Category::Task(task) => (Some(task.id.clone()), Some(task.name.clone())),
            Category::Rest | Category::Unallocated => (None, None),
        };
        result.periods.last_mut().expect("已组装当前柱").parts.push(TodayPart {
            task_id,
            task_name,
            kind: row.category.reports_row_type(),
            seconds: row.seconds,
        });
        Ok(())
    })?;
    Ok(result)
}

/// 休息排除以原始半开区间为准，逐日统计只扣除分摊到该日的休息秒数。
fn reports_row_is_excluded_rest(row: &ProjectedRow<'_>, zone: Tz) -> AppResult<bool> {
    if !matches!(row.category, Category::Rest) {
        return Ok(false);
    }
    let entry = row.entry;
    let start = DateTime::from_timestamp(entry.start, 0)
        .ok_or_else(|| reports_integrity_error("记录起点超出支持范围"))?;
    let last = DateTime::from_timestamp(entry.end - 1, 0)
        .ok_or_else(|| reports_integrity_error("记录终点超出支持范围"))?;
    let last_date = last.with_timezone(&zone).date_naive();
    let covers = |moment: DateTime<Tz>| (entry.start..entry.end).contains(&moment.timestamp());

    for date in start.with_timezone(&zone).date_naive().iter_days().take_while(|date| *date <= last_date) {
        let four = date.and_hms_opt(4, 0, 0).expect("凌晨四点有效");
        // 本地时钟回拨时可能出现两次 04:00，跳过的时刻没有命中点。
        let covered = match zone.from_local_datetime(&four) {
            LocalResult::Single(moment) => covers(moment),
            LocalResult::Ambiguous(first, second) => covers(first) || covers(second),
            LocalResult::None => false,
        };
        if covered {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 导出用户选定范围，写完临时文件后再替换目标。
pub fn export_time_entries(
    conn: &Connection,
    input: ExportInput,
    path: &Path,
) -> AppResult<ExportResult> {
    let calendar = reports_calendar_build(&input.report)?;
    let snapshot = reports_snapshot_read(conn, &input.report, &calendar)?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let file_name = path
        .file_name()
        .ok_or_else(|| AppError::new("export_io", "请选择有效的文件名。"))?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(reports_export_error)?;
    let timestamp = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);

    // 同一目录写入并关闭完整内容后才替换目标，失败时由临时文件自动清理。
    let (row_count, exported_seconds) = match input.format {
        ExportFormat::Csv => {
            reports_csv_write(temporary.as_file_mut(), &snapshot, &calendar, &timestamp)?
        }
        ExportFormat::Xlsx => reports_xlsx_write(
            temporary.as_file_mut(),
            &snapshot,
            calendar,
            &input.report,
            &timestamp,
        )?,
    };
    temporary
        .as_file()
        .sync_all()
        .map_err(reports_export_error)?;
    temporary
        .into_temp_path()
        .persist(path)
        .map_err(reports_export_error)?;
    Ok(ExportResult {
        status: "saved",
        file_name: file_name.to_string_lossy().into_owned(),
        row_count,
        exported_seconds,
    })
}

/// 把日、周、月或自定义请求转成各自然日的 UTC 边界。
fn reports_calendar_build(input: &StatisticsInput) -> AppResult<Calendar> {
    let zone = input
        .time_zone
        .parse::<Tz>()
        .map_err(|_| AppError::new("validation", "无法识别报告时区。"))?;
    let (start_date, end_date_exclusive) = reports_range_dates(&input.range)
        .filter(|(start, end)| start < end)
        .ok_or_else(|| AppError::new("validation", "请选择有效的日期范围。"))?;
    let mut days = Vec::new();
    let mut date = start_date;
    let mut start = reports_local_hour_utc(zone, date, 0)?;
    // 日历加一天得到下一个日期，在夏令时切换日不使用固定秒数。
    while date < end_date_exclusive {
        let next_date = date
            .succ_opt()
            .ok_or_else(|| AppError::new("validation", "日期超出支持范围。"))?;
        let end = reports_local_hour_utc(zone, next_date, 0)?;
        days.push(DayRange { date, start, end });
        date = next_date;
        start = end;
    }
    Ok(Calendar {
        range: ReportRangeDto {
            start_date,
            end_date_exclusive,
            time_zone: zone.name().to_owned(),
        },
        zone,
        days,
    })
}

/// 展开用户选择的日、周、月和自定义半开范围。
fn reports_range_dates(range: &ReportRange) -> Option<(NaiveDate, NaiveDate)> {
    match *range {
        ReportRange::Day { anchor_date } => Some((anchor_date, anchor_date.succ_opt()?)),
        ReportRange::Week { anchor_date } => {
            let weekday = u64::from(anchor_date.weekday().num_days_from_monday());
            let start = anchor_date.checked_sub_days(Days::new(weekday))?;
            Some((start, start.checked_add_days(Days::new(7))?))
        }
        ReportRange::Month { anchor_date } => {
            let start = anchor_date.with_day(1)?;
            Some((start, start.checked_add_months(chrono::Months::new(1))?))
        }
        ReportRange::Custom {
            start_date,
            end_date_exclusive,
        } => Some((start_date, end_date_exclusive)),
    }
}

/// 解析本地时刻边界。重复时刻取较早的一次，跳过的时刻取间隙结束点。
fn reports_local_hour_utc(zone: Tz, date: NaiveDate, hour: u32) -> AppResult<i64> {
    let local_time = date.and_hms_opt(hour, 0, 0).expect("时段边界小时有效");
    let timestamp = match zone.from_local_datetime(&local_time) {
        LocalResult::Single(moment) => Some(moment.timestamp()),
        LocalResult::Ambiguous(first, second) => Some(first.timestamp().min(second.timestamp())),
        LocalResult::None => GapInfo::new(&local_time, &zone)
            .and_then(|gap| gap.end)
            .map(|end| end.timestamp()),
    };
    timestamp.ok_or_else(|| AppError::new("validation", "日期无法换算成本地日界线。"))
}

/// 同一 SQLite 读事务内取得区间、任务信息及完成数。
fn reports_snapshot_read(
    conn: &Connection,
    input: &StatisticsInput,
    calendar: &Calendar,
) -> AppResult<Snapshot> {
    let start = calendar.days[0].start;
    let end = calendar.days.last().expect("报告区间至少有一天").end;
    let source = input.source.as_ref().map(EntrySource::reports_source_value);
    let result = (|| -> rusqlite::Result<Snapshot> {
        let transaction = conn.unchecked_transaction()?;
        let entries = reports_entries_read(&transaction, start, end, source)?;
        let completed_task_count = transaction.query_row(
            "SELECT COUNT(*) FROM tasks WHERE completed_at >= ?1 AND completed_at < ?2",
            params![start, end],
            |row| row.get(0),
        )?;
        transaction.commit()?;
        Ok(Snapshot {
            entries,
            completed_task_count,
        })
    })();
    result.map_err(reports_database_error)
}

/// 使用有序连接结果组装区间，保留没有任务分配的记录。
fn reports_entries_read(
    conn: &Connection,
    start: i64,
    end: i64,
    source: Option<&str>,
) -> rusqlite::Result<Vec<TimeEntry>> {
    let mut statement = conn.prepare(
        "SELECT e.id, e.source, e.mark_status, e.started_at, e.ended_at, e.rest_seconds, e.rest_note, e.note,
                a.task_id, t.name, t.tag_id, g.name, t.status, a.duration_seconds, a.note
           FROM time_entries e
           LEFT JOIN time_allocations a ON a.time_entry_id = e.id
           LEFT JOIN tasks t ON t.id = a.task_id
           LEFT JOIN tags g ON g.id = t.tag_id
          WHERE e.started_at < ?2 AND e.ended_at > ?1 AND (?3 IS NULL OR e.source = ?3)
          ORDER BY e.started_at, e.id, a.task_id COLLATE BINARY",
    )?;
    let mut rows = statement.query(params![start, end, source])?;
    let mut entries: Vec<TimeEntry> = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        if entries.last().is_none_or(|entry| entry.id != id) {
            entries.push(TimeEntry {
                id,
                source: row.get(1)?,
                mark_status: row.get(2)?,
                start: row.get(3)?,
                end: row.get(4)?,
                rest_seconds: row.get(5)?,
                rest_note: row.get(6)?,
                note: row.get(7)?,
                tasks: Vec::new(),
            });
        }
        if let Some(task) = reports_task_read(row)? {
            entries.last_mut().expect("已组装当前记录").tasks.push(task);
        }
    }
    Ok(entries)
}

/// 解码一项任务分配，空连接行表示记录完全没有任务。
fn reports_task_read(row: &Row<'_>) -> rusqlite::Result<Option<TaskAllocation>> {
    let Some(id) = row.get::<_, Option<String>>(8)? else {
        return Ok(None);
    };
    Ok(Some(TaskAllocation {
        id,
        name: row.get(9)?,
        tag_id: row.get(10)?,
        tag_name: row.get(11)?,
        status: row.get(12)?,
        seconds: row.get(13)?,
        note: row.get(14)?,
    }))
}

/// 计算从记录起点到分割点的分类秒数，历史拆分与报告共用此规则。
pub(crate) fn split_seconds(
    total_seconds: i64,
    split_after_seconds: i64,
    category_seconds: &[i64],
) -> AppResult<Vec<i64>> {
    let parts_sum = category_seconds
        .iter()
        .try_fold(0_i64, |sum, seconds| sum.checked_add(*seconds));
    if total_seconds <= 0
        || !(0..=total_seconds).contains(&split_after_seconds)
        || parts_sum != Some(total_seconds)
        || category_seconds.iter().any(|&seconds| seconds < 0)
    {
        return Err(reports_integrity_error("记录时长与分类时长不一致"));
    }

    // 逐类分配剩余前缀。前缀做差可消除相邻切片边界的取整差异。
    let mut remaining_total = total_seconds;
    let mut remaining_prefix = split_after_seconds;
    Ok(category_seconds
        .iter()
        .map(|&seconds| {
            if seconds == 0 {
                return 0;
            }
            let numerator = i128::from(remaining_prefix) * i128::from(seconds);
            let prefix = (numerator / i128::from(remaining_total)) as i64;
            remaining_prefix -= prefix;
            remaining_total -= seconds;
            prefix
        })
        .collect())
}

/// 生成参与分摊的分类，校验并把待补标区间归为未分配。
fn reports_categories_build(
    entry: &TimeEntry,
    duration: i64,
) -> AppResult<(Vec<Category<'_>>, Vec<i64>)> {
    if entry.mark_status == "undefined"
        && entry.tasks.is_empty()
        && entry.rest_seconds == 0
        && entry.rest_note.is_none()
    {
        return Ok((vec![Category::Unallocated], vec![duration]));
    }
    if entry.mark_status != "confirmed"
        || entry.rest_seconds < 0
        || entry.tasks.iter().any(|task| task.seconds <= 0)
    {
        return Err(reports_integrity_error("标记状态与分类内容不一致"));
    }

    let mut categories = Vec::with_capacity(entry.tasks.len() + 2);
    let mut seconds = Vec::with_capacity(entry.tasks.len() + 2);
    let mut remaining = duration;
    for task in &entry.tasks {
        categories.push(Category::Task(task));
        seconds.push(task.seconds);
        remaining = remaining
            .checked_sub(task.seconds)
            .filter(|&value| value >= 0)
            .ok_or_else(|| reports_integrity_error("任务时长超出记录区间"))?;
    }
    remaining = remaining
        .checked_sub(entry.rest_seconds)
        .filter(|&value| value >= 0)
        .ok_or_else(|| reports_integrity_error("任务和休息时长超出记录区间"))?;
    categories.extend([Category::Rest, Category::Unallocated]);
    seconds.extend([entry.rest_seconds, remaining]);
    Ok((categories, seconds))
}

/// 把已保存记录逐日分配，逐条向统计或文件写入器提供相同的行。
fn reports_rows_visit<'entry>(
    entries: &'entry [TimeEntry],
    days: &[DayRange],
    mut visit: impl FnMut(ProjectedRow<'entry>) -> AppResult<()>,
) -> AppResult<()> {
    let mut previous_end = None;
    for entry in entries {
        let duration = entry
            .end
            .checked_sub(entry.start)
            .filter(|&seconds| seconds > 0)
            .ok_or_else(|| reports_integrity_error("记录起止日期无效"))?;
        if previous_end.is_some_and(|end| entry.start < end) {
            return Err(reports_integrity_error("正式时间记录出现重叠"));
        }
        previous_end = Some(entry.end);
        reports_entry_rows_visit(entry, duration, days, &mut visit)?;
    }
    Ok(())
}

/// 只遍历与当前记录相交的日期并跳过零秒类别。
fn reports_entry_rows_visit<'entry>(
    entry: &'entry TimeEntry,
    duration: i64,
    days: &[DayRange],
    visit: &mut impl FnMut(ProjectedRow<'entry>) -> AppResult<()>,
) -> AppResult<()> {
    let (categories, seconds) = reports_categories_build(entry, duration)?;
    let first_day = days.partition_point(|day| day.end <= entry.start);
    for (day_index, day) in days
        .iter()
        .enumerate()
        .skip(first_day)
        .take_while(|(_, day)| day.start < entry.end)
    {
        let slice_start = entry.start.max(day.start);
        let slice_end = entry.end.min(day.end);
        if slice_start >= slice_end {
            continue;
        }
        let start = split_seconds(duration, slice_start - entry.start, &seconds)?;
        let end = split_seconds(duration, slice_end - entry.start, &seconds)?;
        for ((&category, start_prefix), end_prefix) in categories.iter().zip(start).zip(end) {
            let seconds = end_prefix - start_prefix;
            if seconds > 0 {
                visit(ProjectedRow {
                    entry,
                    category,
                    seconds,
                    day_index,
                    date: day.date,
                    slice_start,
                    slice_end,
                })?;
            }
        }
    }
    Ok(())
}

/// 装配统计 DTO，工作与标签统计只消费任务分配行。
fn reports_statistics_build(
    snapshot: &Snapshot,
    calendar: Calendar,
    rest_policy: RestPolicy,
) -> AppResult<StatisticsResult> {
    let mut totals = DurationTotals::default();
    let mut trend: Vec<_> = calendar
        .days
        .iter()
        .map(|day| TrendDay {
            date: day.date,
            totals: DurationTotals::default(),
            by_task: Vec::new(),
        })
        .collect();
    let mut trend_tasks: BTreeMap<(usize, &str), i64> = BTreeMap::new();
    let mut tasks: BTreeMap<String, TaskDuration> = BTreeMap::new();
    let mut tags: BTreeMap<Option<String>, TagDuration> = BTreeMap::new();
    let mut task_status_counts = BTreeMap::new();
    let mut counted_tasks = BTreeSet::new();

    reports_rows_visit(&snapshot.entries, &calendar.days, |row| {
        // 合计、分类和趋势都消费同一批数据，任务占比使用扣除后的合计。
        if matches!(rest_policy, RestPolicy::ExcludeOvernight)
            && reports_row_is_excluded_rest(&row, calendar.zone)?
        {
            return Ok(());
        }
        totals.reports_duration_add(&row.category, row.seconds);
        trend[row.day_index]
            .totals
            .reports_duration_add(&row.category, row.seconds);
        if let Category::Task(task) = row.category {
            // 与任务排行使用相同的跨日分摊，同一天的多段用时合并。
            *trend_tasks.entry((row.day_index, task.id.as_str())).or_default() += row.seconds;
            tasks
                .entry(task.id.clone())
                .or_insert_with(|| TaskDuration {
                    task_id: task.id.clone(),
                    task_name: task.name.clone(),
                    tag_id: task.tag_id.clone(),
                    seconds: 0,
                })
                .seconds += row.seconds;
            tags.entry(task.tag_id.clone())
                .or_insert_with(|| TagDuration {
                    tag_id: task.tag_id.clone(),
                    tag_name: task
                        .tag_name
                        .clone()
                        .unwrap_or_else(|| "未设置标签".to_owned()),
                    seconds: 0,
                })
                .seconds += row.seconds;
            if counted_tasks.insert(task.id.as_str()) {
                *task_status_counts.entry(task.status.clone()).or_insert(0) += 1;
            }
        }
        Ok(())
    })?;

    for ((day_index, task_id), seconds) in trend_tasks {
        trend[day_index].by_task.push(TrendTaskDuration {
            task_id: task_id.to_owned(),
            seconds,
        });
    }
    let mut by_task: Vec<_> = tasks.into_values().collect();
    let mut by_tag: Vec<_> = tags.into_values().collect();
    by_task.sort_by(|left, right| {
        right
            .seconds
            .cmp(&left.seconds)
            .then_with(|| left.task_id.cmp(&right.task_id))
    });
    by_tag.sort_by(|left, right| {
        right
            .seconds
            .cmp(&left.seconds)
            .then_with(|| left.tag_id.cmp(&right.tag_id))
    });
    Ok(StatisticsResult {
        range: calendar.range,
        totals,
        trend,
        by_task,
        by_tag,
        completed_task_count: snapshot.completed_task_count,
        task_status_counts,
    })
}

const DETAIL_HEADERS: [&str; 21] = [
    "entry_id",
    "source",
    "mark_status",
    "row_type",
    "bucket_date",
    "time_zone",
    "generated_at_utc",
    "entry_start",
    "entry_end",
    "entry_seconds",
    "slice_start",
    "slice_end",
    "slice_seconds",
    "task_id",
    "task_name",
    "tag_id",
    "tag_name",
    "task_status",
    "exported_seconds",
    "allocation_ratio",
    "entry_note",
];

/// 生成两种格式共用的表头，分配备注留在最后一列。
fn reports_detail_headers() -> impl Iterator<Item = &'static str> {
    DETAIL_HEADERS.into_iter().chain(["allocation_note"])
}

/// 填充一条文件明细。时长和占比留作数值，让 XLSX 可直接汇总。
fn reports_detail_cells(
    row: ProjectedRow<'_>,
    zone: Tz,
    generated_at: &str,
) -> AppResult<[String; 22]> {
    let entry = row.entry;
    let (task_id, task_name, tag_id, tag_name, task_status, allocation_note) = match row.category {
        Category::Task(task) => (
            task.id.as_str(),
            task.name.as_str(),
            task.tag_id.as_deref().unwrap_or_default(),
            task.tag_name.as_deref().unwrap_or_default(),
            task.status.as_str(),
            task.note.as_deref().unwrap_or_default(),
        ),
        Category::Rest => (
            "",
            "",
            "",
            "",
            "",
            entry.rest_note.as_deref().unwrap_or_default(),
        ),
        Category::Unallocated => ("", "", "", "", "", ""),
    };
    let slice_seconds = row.slice_end - row.slice_start;
    Ok([
        entry.id.clone(),
        entry.source.clone(),
        entry.mark_status.clone(),
        row.category.reports_row_type().to_owned(),
        row.date.to_string(),
        zone.name().to_owned(),
        generated_at.to_owned(),
        reports_local_timestamp(zone, entry.start)?,
        reports_local_timestamp(zone, entry.end)?,
        (entry.end - entry.start).to_string(),
        reports_local_timestamp(zone, row.slice_start)?,
        reports_local_timestamp(zone, row.slice_end)?,
        slice_seconds.to_string(),
        task_id.to_owned(),
        task_name.to_owned(),
        tag_id.to_owned(),
        tag_name.to_owned(),
        task_status.to_owned(),
        row.seconds.to_string(),
        (row.seconds as f64 / slice_seconds as f64).to_string(),
        entry.note.clone().unwrap_or_default(),
        allocation_note.to_owned(),
    ])
}

/// 带 UTC 偏移序列化本地时间，保留夏令时重复时刻的区别。
fn reports_local_timestamp(zone: Tz, timestamp: i64) -> AppResult<String> {
    DateTime::<Utc>::from_timestamp(timestamp, 0)
        .map(|time| {
            time.with_timezone(&zone)
                .to_rfc3339_opts(SecondsFormat::Secs, false)
        })
        .ok_or_else(|| reports_integrity_error("记录时间戳超出支持范围"))
}

/// 流式写入 CSV，包含 BOM 及便于 Windows Excel 读取的换行格式。
fn reports_csv_write(
    file: &mut std::fs::File,
    snapshot: &Snapshot,
    calendar: &Calendar,
    generated_at: &str,
) -> AppResult<(usize, i64)> {
    file.write_all(&[0xEF, 0xBB, 0xBF])
        .map_err(reports_export_error)?;
    let mut writer = csv::WriterBuilder::new()
        .terminator(csv::Terminator::CRLF)
        .from_writer(file);
    writer
        .write_record(reports_detail_headers())
        .map_err(reports_export_error)?;
    let (mut row_count, mut seconds) = (0, 0);
    reports_rows_visit(&snapshot.entries, &calendar.days, |row| {
        seconds += row.seconds;
        let mut cells = reports_detail_cells(row, calendar.zone, generated_at)?;
        // CSV 会被表格软件推断类型，转义所有可能作为公式解析的文本字段。
        for column in [0, 13, 14, 15, 16, 20, 21] {
            reports_csv_text_escape(&mut cells[column]);
        }
        writer.write_record(cells).map_err(reports_export_error)?;
        row_count += 1;
        Ok(())
    })?;
    writer.flush().map_err(reports_export_error)?;
    Ok((row_count, seconds))
}

/// 为可能被识别为公式的文本加单引号，保留其原始字符。
fn reports_csv_text_escape(text: &mut String) {
    let trimmed = text
        .trim_start_matches(|ch: char| ch.is_whitespace() || ch.is_control() || ch == '\u{feff}');
    if trimmed.starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠']) {
        text.insert(0, '\'');
    }
}

/// 写入 XLSX 明细与摘要，同一快照内再次聚合用于摘要。
fn reports_xlsx_write(
    file: &mut std::fs::File,
    snapshot: &Snapshot,
    calendar: Calendar,
    input: &StatisticsInput,
    generated_at: &str,
) -> AppResult<(usize, i64)> {
    let mut workbook = Workbook::new();
    let percentage = Format::new().set_num_format("0.00%");
    let sheet = workbook
        .add_worksheet()
        .set_name("明细")
        .map_err(reports_export_error)?;
    sheet.set_freeze_panes(1, 0).map_err(reports_export_error)?;
    for (column, title) in reports_detail_headers().enumerate() {
        sheet
            .write_string(0, column as u16, title)
            .map_err(reports_export_error)?;
    }
    let mut row_count = 0_u32;
    reports_rows_visit(&snapshot.entries, &calendar.days, |row| {
        row_count += 1;
        let cells = reports_detail_cells(row, calendar.zone, generated_at)?;
        reports_xlsx_detail_write(sheet, row_count, cells, &percentage)
    })?;
    sheet
        .autofilter(0, 0, row_count, 21)
        .map_err(reports_export_error)?;
    let summary = reports_statistics_build(snapshot, calendar, RestPolicy::IncludeAll)?;
    let sheet = workbook
        .add_worksheet()
        .set_name("摘要")
        .map_err(reports_export_error)?;
    reports_xlsx_summary_write(sheet, &summary, input, generated_at)?;
    workbook
        .save_to_writer(file)
        .map_err(reports_export_error)?;
    Ok((row_count as usize, summary.totals.total_seconds))
}

/// 写入明细行，始终明确设置文本和数值单元格类型。
fn reports_xlsx_detail_write(
    sheet: &mut Worksheet,
    row: u32,
    cells: [String; 22],
    percentage: &Format,
) -> AppResult<()> {
    for (column, value) in cells.iter().enumerate() {
        let column = column as u16;
        let result = match column {
            9 | 12 | 18 => sheet.write_number(row, column, reports_xlsx_number(value)?),
            19 => {
                sheet.write_number_with_format(row, column, reports_xlsx_number(value)?, percentage)
            }
            _ => sheet.write_string(row, column, value.as_str()),
        };
        result.map_err(reports_export_error)?;
    }
    Ok(())
}

/// 解析共用明细中的数字，保持 XLSX 列的数值类型。
fn reports_xlsx_number(value: &str) -> AppResult<f64> {
    value
        .parse()
        .map_err(|_| reports_integrity_error("导出秒数或比例无效"))
}

/// 写入报表条件、各类时长与任务、标签汇总。
fn reports_xlsx_summary_write(
    sheet: &mut Worksheet,
    summary: &StatisticsResult,
    input: &StatisticsInput,
    generated_at: &str,
) -> AppResult<()> {
    let source = input
        .source
        .as_ref()
        .map(EntrySource::reports_source_value)
        .unwrap_or("全部");
    let metadata = [
        ("起始日期", summary.range.start_date.to_string()),
        (
            "结束日期（不含）",
            summary.range.end_date_exclusive.to_string(),
        ),
        ("时区", summary.range.time_zone.clone()),
        ("来源", source.to_owned()),
        ("生成时间", generated_at.to_owned()),
    ];
    let totals = [
        ("总记录时长（秒）", summary.totals.total_seconds),
        ("工作时长（秒）", summary.totals.work_seconds),
        ("休息时长（秒）", summary.totals.rest_seconds),
        ("未分配（秒）", summary.totals.unallocated_seconds),
    ];
    for (index, (name, value)) in metadata.into_iter().enumerate() {
        sheet
            .write_string(index as u32, 0, name)
            .map_err(reports_export_error)?;
        sheet
            .write_string(index as u32, 1, value)
            .map_err(reports_export_error)?;
    }
    let mut row = 5;
    for (name, seconds) in totals {
        reports_xlsx_summary_number_write(sheet, row, name, seconds)?;
        row += 1;
    }
    for (title, items) in [
        (
            "任务",
            summary
                .by_task
                .iter()
                .map(|task| (task.task_name.as_str(), task.seconds))
                .collect::<Vec<_>>(),
        ),
        (
            "标签",
            summary
                .by_tag
                .iter()
                .map(|tag| (tag.tag_name.as_str(), tag.seconds))
                .collect(),
        ),
    ] {
        row += 1;
        sheet
            .write_string(row, 0, title)
            .map_err(reports_export_error)?;
        sheet
            .write_string(row, 1, "时长（秒）")
            .map_err(reports_export_error)?;
        row += 1;
        for (name, seconds) in items {
            reports_xlsx_summary_number_write(sheet, row, name, seconds)?;
            row += 1;
        }
    }
    sheet
        .set_column_width(0, 23)
        .map_err(reports_export_error)?;
    sheet
        .set_column_width(1, 29)
        .map_err(reports_export_error)?;
    Ok(())
}

/// 写入一条带秒数的摘要数据。
fn reports_xlsx_summary_number_write(
    sheet: &mut Worksheet,
    row: u32,
    name: &str,
    seconds: i64,
) -> AppResult<()> {
    sheet
        .write_string(row, 0, name)
        .map_err(reports_export_error)?;
    sheet
        .write_number(row, 1, seconds as f64)
        .map_err(reports_export_error)?;
    Ok(())
}

/// 记录 SQLite 错误，并为界面返回可理解的提示。
fn reports_database_error(error: rusqlite::Error) -> AppError {
    eprintln!("[报表] 数据库查询失败：{error}");
    AppError::new("db_error", "读取统计数据失败，请重试。")
}

/// 记录时长或数据引用异常，拒绝生成部分结果。
fn reports_integrity_error(reason: &str) -> AppError {
    eprintln!("[报表] 数据完整性检查失败：{reason}");
    AppError::new("data_integrity", "时间记录数据异常，无法生成完整报表。")
}

/// 返回保存失败，日志只保留错误类型以防泄露用户路径或内容。
fn reports_export_error<Error: std::error::Error>(_error: Error) -> AppError {
    eprintln!("[报表] 文件导出失败：{}", std::any::type_name::<Error>());
    AppError::new(
        "export_io",
        "无法生成导出文件，请检查目标位置及文件是否被占用后重试。",
    )
}
