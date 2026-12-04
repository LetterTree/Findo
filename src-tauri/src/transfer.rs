//! Findo 业务数据备份与恢复。以 Protobuf 记录流交换，暂存校验后使用事务替换。

use crate::{db, timer, AppError, AppResult};
use prost::Message;
use rusqlite::{params, Connection, Row, Transaction, TransactionBehavior};
use std::{
    fs::File,
    io::{BufRead, BufReader, BufWriter, Read, Write},
    path::Path,
};

const MAGIC: &[u8; 8] = b"FINDO\0\0\x01";
const STAGING_NAME: &str = "staging.sqlite3";
const MAX_RECORD_BYTES: usize = 16 * 1024 * 1024;
const COMPRESSION_LEVEL: i32 = 1;

// 手写 Prost 定义，字段与 proto/findo.proto 保持一致，避免引入 protoc 构建工具。
#[derive(Clone, PartialEq, Message)]
struct Record {
    #[prost(oneof = "record::Item", tags = "1, 2, 3, 4, 5, 6")]
    item: Option<record::Item>,
}

mod record {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Item {
        /// 任务标签。
        #[prost(message, tag = "1")]
        Tag(super::Tag),
        /// 任务属性。
        #[prost(message, tag = "2")]
        Task(super::Task),
        /// 正式流水或未确认固定时段。
        #[prost(message, tag = "3")]
        Entry(super::Entry),
        /// 任务分配及顺序。
        #[prost(message, tag = "4")]
        Allocation(super::Allocation),
        /// 固定时段草稿。
        #[prost(message, tag = "5")]
        Draft(super::Draft),
        /// 记录数校验与文件结束。
        #[prost(message, tag = "6")]
        End(super::Counts),
    }
}

#[derive(Clone, PartialEq, Message)]
struct Tag {
    #[prost(string, required, tag = "1")]
    id: String,
    #[prost(string, required, tag = "2")]
    name: String,
    #[prost(string, required, tag = "3")]
    color: String,
    #[prost(int64, optional, tag = "4")]
    archived_at: Option<i64>,
}

#[derive(Clone, PartialEq, Message)]
struct Task {
    #[prost(string, required, tag = "1")]
    id: String,
    #[prost(string, required, tag = "2")]
    name: String,
    #[prost(string, required, tag = "3")]
    tag_id: String,
    #[prost(string, required, tag = "4")]
    status: String,
    #[prost(string, optional, tag = "5")]
    note: Option<String>,
    #[prost(int64, required, tag = "6")]
    created_at: i64,
    #[prost(int64, required, tag = "7")]
    updated_at: i64,
    #[prost(int64, optional, tag = "8")]
    completed_at: Option<i64>,
    #[prost(int64, optional, tag = "9")]
    archived_at: Option<i64>,
}

#[derive(Clone, PartialEq, Message)]
struct Entry {
    #[prost(string, required, tag = "1")]
    id: String,
    #[prost(string, required, tag = "2")]
    source: String,
    #[prost(string, required, tag = "3")]
    mark_status: String,
    #[prost(int64, required, tag = "4")]
    started_at: i64,
    #[prost(int64, required, tag = "5")]
    ended_at: i64,
    #[prost(int64, required, tag = "6")]
    rest_seconds: i64,
    #[prost(string, optional, tag = "7")]
    rest_note: Option<String>,
    #[prost(string, optional, tag = "8")]
    note: Option<String>,
    #[prost(int64, required, tag = "9")]
    created_at: i64,
    #[prost(int64, required, tag = "10")]
    updated_at: i64,
}

#[derive(Clone, PartialEq, Message)]
struct Allocation {
    #[prost(string, required, tag = "1")]
    time_entry_id: String,
    #[prost(string, required, tag = "2")]
    task_id: String,
    #[prost(int64, required, tag = "3")]
    position: i64,
    #[prost(int64, required, tag = "4")]
    duration_seconds: i64,
    #[prost(string, optional, tag = "5")]
    note: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct Draft {
    #[prost(string, required, tag = "1")]
    interval_id: String,
    #[prost(string, required, tag = "2")]
    payload_json: String,
    #[prost(int64, required, tag = "3")]
    updated_at: i64,
}

#[derive(Clone, PartialEq, Message)]
struct Counts {
    #[prost(uint64, required, tag = "1")]
    tags: u64,
    #[prost(uint64, required, tag = "2")]
    tasks: u64,
    #[prost(uint64, required, tag = "3")]
    entries: u64,
    #[prost(uint64, required, tag = "4")]
    allocations: u64,
    #[prost(uint64, required, tag = "5")]
    drafts: u64,
}

/// 导入对象负责暂存库的生命周期，仅暴露已经通过校验的业务数据。
pub struct ImportData {
    staging: tempfile::TempDir,
}

/// 检查路径扩展名，确保文件可以通过恢复入口识别。
fn transfer_check_extension(path: &Path) -> AppResult<()> {
    if path
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("findo"))
    {
        return Ok(());
    }
    Err(transfer_invalid("请选择 .findo 备份文件"))
}

/// 将单条记录写入长度分隔的 Protobuf 流。
fn transfer_write_record(writer: &mut impl Write, item: record::Item) -> AppResult<()> {
    let record = Record { item: Some(item) };
    if record.encoded_len() > MAX_RECORD_BYTES {
        return Err(transfer_invalid("备份中单条记录超过支持大小"));
    }
    let mut bytes = Vec::with_capacity(record.encoded_len() + 5);
    record
        .encode_length_delimited(&mut bytes)
        .map_err(transfer_io_error)?;
    writer.write_all(&bytes).map_err(transfer_io_error)
}

/// 逐行读取 SQLite 并输出单条业务实体。
fn transfer_write_rows(
    conn: &Connection,
    writer: &mut impl Write,
    query: &str,
    map: impl Fn(&Row<'_>) -> rusqlite::Result<record::Item>,
) -> AppResult<u64> {
    let mut statement = conn.prepare(query)?;
    let mut rows = statement.query([])?;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        transfer_write_record(writer, map(row)?)?;
        count += 1;
    }
    Ok(count)
}

/// 在同一个数据库快照内读出业务实体，保留历史草稿与所有原始字段。
fn transfer_write_backup(conn: &Connection, writer: &mut impl Write) -> AppResult<()> {
    let transaction = conn.unchecked_transaction()?;
    let counts = Counts {
        tags: transfer_write_rows(&transaction, writer, "SELECT id,name,color,archived_at FROM tags ORDER BY id", |row| Ok(record::Item::Tag(Tag { id: row.get(0)?, name: row.get(1)?, color: row.get(2)?, archived_at: row.get(3)? })))?,
        tasks: transfer_write_rows(&transaction, writer, "SELECT id,name,tag_id,status,note,created_at,updated_at,completed_at,archived_at FROM tasks ORDER BY id", |row| Ok(record::Item::Task(Task { id: row.get(0)?, name: row.get(1)?, tag_id: row.get(2)?, status: row.get(3)?, note: row.get(4)?, created_at: row.get(5)?, updated_at: row.get(6)?, completed_at: row.get(7)?, archived_at: row.get(8)? })))?,
        entries: transfer_write_rows(&transaction, writer, "SELECT id,source,mark_status,started_at,ended_at,rest_seconds,rest_note,note,created_at,updated_at FROM time_entries ORDER BY started_at,id", |row| Ok(record::Item::Entry(Entry { id: row.get(0)?, source: row.get(1)?, mark_status: row.get(2)?, started_at: row.get(3)?, ended_at: row.get(4)?, rest_seconds: row.get(5)?, rest_note: row.get(6)?, note: row.get(7)?, created_at: row.get(8)?, updated_at: row.get(9)? })))?,
        allocations: transfer_write_rows(&transaction, writer, "SELECT time_entry_id,task_id,position,duration_seconds,note FROM time_allocations ORDER BY time_entry_id,position", |row| Ok(record::Item::Allocation(Allocation { time_entry_id: row.get(0)?, task_id: row.get(1)?, position: row.get(2)?, duration_seconds: row.get(3)?, note: row.get(4)? })))?,
        drafts: transfer_write_rows(&transaction, writer, "SELECT d.interval_id,d.payload_json,d.updated_at FROM confirmation_drafts d JOIN time_entries e ON e.id=d.interval_id WHERE e.mark_status='undefined' ORDER BY d.interval_id", |row| Ok(record::Item::Draft(Draft { interval_id: row.get(0)?, payload_json: row.get(1)?, updated_at: row.get(2)? })))?,
    };
    transfer_write_record(writer, record::Item::End(counts))?;
    transaction.commit()?;
    Ok(())
}

/// 写入一份可恢复备份，压缩完成并同步成功后才公布新文件。
pub fn export_backup(conn: &Connection, path: &Path) -> AppResult<()> {
    transfer_check_extension(path)?;
    let parent = path
        .parent()
        .filter(|value| !value.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(transfer_io_error)?;
    {
        let mut writer = BufWriter::new(temporary.as_file_mut());
        writer.write_all(MAGIC).map_err(transfer_io_error)?;
        let mut encoder = zstd::stream::write::Encoder::new(writer, COMPRESSION_LEVEL)
            .map_err(transfer_io_error)?;
        encoder.include_checksum(true).map_err(transfer_io_error)?;
        transfer_write_backup(conn, &mut encoder)?;
        encoder
            .finish()
            .map_err(transfer_io_error)?
            .flush()
            .map_err(transfer_io_error)?;
    }
    temporary.as_file().sync_all().map_err(transfer_io_error)?;
    temporary
        .into_temp_path()
        .persist_noclobber(path)
        .map_err(transfer_io_error)?;
    Ok(())
}

/// 逐条读取长度前缀，限制单条尺寸且区分正常结尾和截断。
fn transfer_read_record(reader: &mut impl Read, bytes: &mut Vec<u8>) -> AppResult<Option<Record>> {
    let mut byte = [0_u8];
    if reader.read(&mut byte).map_err(transfer_input_error)? == 0 {
        return Ok(None);
    }
    let mut length = 0usize;
    for shift in (0..35).step_by(7) {
        if shift >= usize::BITS as usize {
            return Err(transfer_invalid("备份记录长度无效"));
        }
        length |= usize::from(byte[0] & 0x7f) << shift;
        if length > MAX_RECORD_BYTES {
            return Err(transfer_invalid("备份中单条记录超过支持大小"));
        }
        if byte[0] & 0x80 == 0 {
            bytes.resize(length, 0);
            reader.read_exact(bytes).map_err(transfer_input_error)?;
            return Record::decode(bytes.as_slice())
                .map(Some)
                .map_err(transfer_input_error);
        }
        reader.read_exact(&mut byte).map_err(transfer_input_error)?;
    }
    Err(transfer_invalid("备份记录长度无效"))
}

/// 写入暂存库并检查尾记录，读完解压流以校验最后的压缩帧。
fn transfer_read_records(conn: &Connection, reader: &mut impl Read) -> AppResult<()> {
    let mut bytes = Vec::new();
    let mut counts = Counts::default();
    while let Some(record) = transfer_read_record(reader, &mut bytes)? {
        match record
            .item
            .ok_or_else(|| transfer_invalid("备份包含不支持的记录类型"))?
        {
            record::Item::End(expected) => {
                if expected != counts || transfer_read_record(reader, &mut bytes)?.is_some() {
                    return Err(transfer_invalid("备份尾记录或记录数量无效"));
                }
                return Ok(());
            }
            item => transfer_insert_record(conn, item, &mut counts)?,
        }
    }
    Err(transfer_invalid("备份文件不完整"))
}

/// 只接受受支持版本的 .findo，从压缩流逐条写入独立暂存库。
pub fn read_import(path: &Path) -> AppResult<ImportData> {
    transfer_check_extension(path)?;
    let mut input = BufReader::new(File::open(path).map_err(transfer_input_error)?);
    let mut magic = [0; MAGIC.len()];
    input.read_exact(&mut magic).map_err(transfer_input_error)?;
    if &magic != MAGIC {
        return Err(transfer_invalid("备份格式或版本不受支持"));
    }
    // v1 只使用标准 Zstd 帧，并要求帧描述符启用内容校验和。
    let frame_header = input.fill_buf().map_err(transfer_input_error)?;
    if !frame_header.starts_with(&[0x28, 0xb5, 0x2f, 0xfd])
        || !frame_header.get(4).is_some_and(|flags| flags & 0x04 != 0)
    {
        return Err(transfer_invalid("备份缺少压缩帧或完整性校验信息"));
    }
    let staging = tempfile::tempdir().map_err(transfer_input_error)?;
    let mut conn = db::open(&staging.path().join(STAGING_NAME))?;
    conn.pragma_update(None, "temp_store", "FILE")?;
    let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // 初始化会创建系统标签，完整备份需要提供全套标签。
    transaction.execute("DELETE FROM tags", [])?;
    let mut decoder = zstd::stream::read::Decoder::with_buffer(input)
        .map_err(transfer_input_error)?
        .single_frame();
    decoder.window_log_max(27).map_err(transfer_input_error)?;
    transfer_read_records(&transaction, &mut decoder)?;
    if !decoder
        .finish()
        .fill_buf()
        .map_err(transfer_input_error)?
        .is_empty()
    {
        return Err(transfer_invalid("备份尾部存在多余数据"));
    }
    transfer_validate_staging(&transaction)?;
    transaction.commit()?;
    conn.close().map_err(|(_, error)| AppError::from(error))?;
    Ok(ImportData { staging })
}

/// 按固定字段写入暂存库，依靠 SQLite 约束校验引用、状态和重复标识。
fn transfer_insert_record(
    conn: &Connection,
    item: record::Item,
    counts: &mut Counts,
) -> AppResult<()> {
    match item {
        record::Item::Tag(tag) => {
            if tag.id.trim().is_empty()
                || tag.name.trim().is_empty()
                || !tag.color.strip_prefix('#').is_some_and(|hex| {
                    hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
            {
                return Err(transfer_invalid("备份中的标签无效"));
            }
            conn.execute(
                "INSERT INTO tags (id,name,color,archived_at) VALUES (?1,?2,?3,?4)",
                params![tag.id, tag.name, tag.color, tag.archived_at],
            )
            .map_err(transfer_input_error)?;
            counts.tags += 1;
        }
        record::Item::Task(task) => {
            if task.id.trim().is_empty() || task.name.trim().is_empty() {
                return Err(transfer_invalid("备份中的任务无效"));
            }
            conn.execute("INSERT INTO tasks (id,name,tag_id,status,note,created_at,updated_at,completed_at,archived_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)", params![task.id,task.name,task.tag_id,task.status,task.note,task.created_at,task.updated_at,task.completed_at,task.archived_at]).map_err(transfer_input_error)?;
            counts.tasks += 1;
        }
        record::Item::Entry(entry) => {
            if entry.id.trim().is_empty()
                || entry.ended_at.checked_sub(entry.started_at).is_none()
                || chrono::DateTime::from_timestamp(entry.started_at, 0).is_none()
                || chrono::DateTime::from_timestamp(entry.ended_at, 0).is_none()
            {
                return Err(transfer_invalid("备份中的流水区间无效"));
            }
            conn.execute("INSERT INTO time_entries (id,source,mark_status,started_at,ended_at,rest_seconds,rest_note,note,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)", params![entry.id,entry.source,entry.mark_status,entry.started_at,entry.ended_at,entry.rest_seconds,entry.rest_note,entry.note,entry.created_at,entry.updated_at]).map_err(transfer_input_error)?;
            counts.entries += 1;
        }
        record::Item::Allocation(allocation) => {
            conn.execute("INSERT INTO time_allocations (time_entry_id,task_id,position,duration_seconds,note) VALUES (?1,?2,?3,?4,?5)", params![allocation.time_entry_id,allocation.task_id,allocation.position,allocation.duration_seconds,allocation.note]).map_err(transfer_input_error)?;
            counts.allocations += 1;
        }
        record::Item::Draft(draft) => {
            let edits = serde_json::from_str(&draft.payload_json).map_err(transfer_input_error)?;
            transfer_validate_draft(conn, &edits)?;
            conn.execute("INSERT INTO confirmation_drafts (interval_id,payload_json,updated_at) VALUES (?1,?2,?3)", params![draft.interval_id,draft.payload_json,draft.updated_at]).map_err(transfer_input_error)?;
            counts.drafts += 1;
        }
        record::Item::End(_) => return Err(transfer_invalid("备份尾记录位置无效")),
    }
    Ok(())
}

/// 尚未提交的草稿允许布局未完成，验证任务和标签引用。
fn transfer_validate_draft(conn: &Connection, draft: &timer::ConfirmationEdits) -> AppResult<()> {
    let task_exists = |id: &str| {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM tasks WHERE id=?1)",
            [id],
            |row| row.get::<_, bool>(0),
        )
    };
    let tag_exists = |id: &str| {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM tags WHERE id=?1)",
            [id],
            |row| row.get::<_, bool>(0),
        )
    };
    let mut new_tasks = std::collections::HashSet::new();
    for task in &draft.new_tasks {
        if task.client_key.trim().is_empty()
            || task.name.trim().is_empty()
            || !new_tasks.insert(task.client_key.as_str())
        {
            return Err(transfer_invalid("备份草稿的新任务无效"));
        }
        if let Some(tag) = &task.tag_id {
            if !tag_exists(tag)? {
                return Err(transfer_invalid("备份草稿包含未知标签"));
            }
        }
    }
    for reference in draft
        .segments
        .iter()
        .filter_map(|segment| match segment {
            timer::AllocationSegment::Task { task, .. } => Some(task),
            _ => None,
        })
        .chain(&draft.complete_tasks)
    {
        let valid = match reference {
            timer::TaskRef::Existing { task_id } => task_exists(task_id)?,
            timer::TaskRef::Draft { client_key } => new_tasks.contains(client_key.as_str()),
        };
        if !valid {
            return Err(transfer_invalid("备份草稿包含未知任务"));
        }
    }
    for change in &draft.task_tags {
        if !task_exists(&change.task_id)? || !tag_exists(&change.tag_id)? {
            return Err(transfer_invalid("备份草稿包含未知任务或标签"));
        }
    }
    Ok(())
}

/// 用暂存库的索引检查跨记录业务约束。
fn transfer_validate_staging(conn: &Connection) -> AppResult<()> {
    let checks = [
        ("SELECT NOT EXISTS(SELECT 1 FROM tags WHERE id='uncategorized')", "备份缺少默认任务标签"),
        ("SELECT EXISTS(SELECT 1 FROM (SELECT started_at, lag(ended_at) OVER (ORDER BY started_at,id) AS previous_end FROM time_entries) WHERE started_at < previous_end)", "备份包含重叠时段"),
        ("SELECT EXISTS(SELECT 1 FROM time_entries e JOIN time_allocations a ON e.id=a.time_entry_id GROUP BY e.id HAVING e.mark_status='undefined' OR SUM(a.duration_seconds)>e.ended_at-e.started_at-e.rest_seconds OR MIN(a.position)<>0 OR MAX(a.position)<>COUNT(*)-1)", "备份中的时段分配无效"),
        ("SELECT EXISTS(SELECT 1 FROM confirmation_drafts d LEFT JOIN time_entries e ON e.id=d.interval_id WHERE e.id IS NULL OR e.mark_status<>'undefined')", "备份草稿没有对应的未确认时段"),
    ];
    for (query, message) in checks {
        if conn
            .query_row(query, [], |row| row.get::<_, bool>(0))
            .map_err(transfer_input_error)?
        {
            return Err(transfer_invalid(message));
        }
    }
    Ok(())
}

/// 只挂载内部暂存库以使用固定 SQL 复制，调用方持有宿主锁并完成强制备份。
pub fn replace_data(conn: &mut Connection, data: ImportData, now: i64) -> AppResult<()> {
    let path = data.staging.path().join(STAGING_NAME);
    let path = path
        .to_str()
        .ok_or_else(|| transfer_invalid("临时备份路径无效"))?;
    conn.execute("ATTACH DATABASE ?1 AS findo_import", [path])?;
    let result = transfer_replace_transaction(conn, now);
    let detach = conn.execute_batch("DETACH DATABASE findo_import");
    if let Err(error) = detach {
        eprintln!("Findo 无法释放临时导入库：{:?}", error.sqlite_error_code());
    }
    result
}

/// 在单个事务内替换业务表，保留本机设置与暂停状态。
fn transfer_replace_transaction(conn: &mut Connection, now: i64) -> AppResult<()> {
    let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let active: Option<String> = transaction.query_row(
        "SELECT active_interval_id FROM timer_state WHERE singleton_id=1",
        [],
        |row| row.get(0),
    )?;
    if active.is_some() {
        return Err(transfer_invalid("请先暂停计时，再恢复数据"));
    }
    let future: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM findo_import.time_entries WHERE ended_at>?1)",
        [now],
        |row| row.get(0),
    )?;
    if future {
        return Err(transfer_invalid("备份包含晚于当前时间的流水"));
    }
    transfer_copy_business_tables(&transaction)?;
    transaction.commit()?;
    Ok(())
}

/// 使用固定表和字段列表复制业务实体，暂存 SQL 从未取自文件。
fn transfer_copy_business_tables(transaction: &Transaction<'_>) -> AppResult<()> {
    transaction.execute_batch(
        "DELETE FROM confirmation_drafts; DELETE FROM time_allocations; DELETE FROM time_entries; DELETE FROM tasks; DELETE FROM tags;
         INSERT INTO tags (id,name,color,archived_at) SELECT id,name,color,archived_at FROM findo_import.tags;
         INSERT INTO tasks (id,name,tag_id,status,note,created_at,updated_at,completed_at,archived_at) SELECT id,name,tag_id,status,note,created_at,updated_at,completed_at,archived_at FROM findo_import.tasks;
         INSERT INTO time_entries (id,source,mark_status,started_at,ended_at,rest_seconds,rest_note,note,created_at,updated_at) SELECT id,source,mark_status,started_at,ended_at,rest_seconds,rest_note,note,created_at,updated_at FROM findo_import.time_entries;
         INSERT INTO time_allocations (time_entry_id,task_id,position,duration_seconds,note) SELECT time_entry_id,task_id,position,duration_seconds,note FROM findo_import.time_allocations;
         INSERT INTO confirmation_drafts (interval_id,payload_json,updated_at) SELECT interval_id,payload_json,updated_at FROM findo_import.confirmation_drafts;",
    )?;
    Ok(())
}

/// 返回可显示的格式错误，避免日志暴露文件中的私人资料。
fn transfer_invalid(message: &str) -> AppError {
    eprintln!("Findo 备份格式检查失败");
    AppError::new("IMPORT_INVALID", message)
}

/// 隐藏解析器可能包含的业务数据。
fn transfer_input_error(_error: impl std::fmt::Display) -> AppError {
    transfer_invalid("无法读取备份，请检查其完整性和格式")
}

/// 返回可操作的文件写入错误。
fn transfer_io_error(_error: impl std::fmt::Display) -> AppError {
    eprintln!("Findo 备份写入失败");
    AppError::new("BACKUP_FAILED", "无法保存备份，请选择新的文件名和可写位置")
}
