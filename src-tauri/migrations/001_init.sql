-- 本地业务数据初始结构。Rust 在一个事务内执行迁移和版本更新。

CREATE TABLE tags (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    color TEXT NOT NULL,
    archived_at INTEGER
) STRICT;

CREATE TABLE tasks (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL CHECK (length(trim(name)) > 0),
    tag_id TEXT NOT NULL REFERENCES tags(id) ON DELETE RESTRICT,
    status TEXT NOT NULL CHECK (status IN ('not_started', 'in_progress', 'completed', 'archived')),
    note TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    completed_at INTEGER,
    archived_at INTEGER
) STRICT;

CREATE TABLE time_entries (
    id TEXT PRIMARY KEY,
    source TEXT NOT NULL CHECK (source IN ('dynamic_confirmation', 'manual_backfill')),
    mark_status TEXT NOT NULL CHECK (mark_status IN ('undefined', 'confirmed')),
    started_at INTEGER NOT NULL,
    ended_at INTEGER NOT NULL CHECK (ended_at > started_at),
    rest_seconds INTEGER NOT NULL DEFAULT 0 CHECK (rest_seconds BETWEEN 0 AND ended_at - started_at),
    rest_note TEXT,
    note TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CHECK (rest_seconds > 0 OR rest_note IS NULL),
    CHECK (mark_status = 'confirmed' OR rest_seconds = 0)
) STRICT;

CREATE TABLE time_allocations (
    time_entry_id TEXT NOT NULL REFERENCES time_entries(id) ON DELETE CASCADE,
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE RESTRICT,
    position INTEGER NOT NULL CHECK (position >= 0),
    duration_seconds INTEGER NOT NULL CHECK (duration_seconds > 0),
    note TEXT,
    PRIMARY KEY (time_entry_id, task_id),
    UNIQUE (time_entry_id, position)
) STRICT;

CREATE TABLE settings (
    singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
    reminder_interval_minutes INTEGER NOT NULL CHECK (reminder_interval_minutes BETWEEN 1 AND 240),
    always_on_top INTEGER NOT NULL CHECK (always_on_top IN (0, 1)),
    autostart_initialized_at INTEGER
) STRICT;

CREATE TABLE timer_state (
    singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1),
    active_interval_id TEXT UNIQUE,
    active_started_at INTEGER,
    active_checkpoint_at INTEGER,
    paused_at INTEGER,
    reminder_override_at INTEGER,
    resume_on_startup INTEGER NOT NULL DEFAULT 0 CHECK (resume_on_startup IN (0, 1)),
    CHECK ((active_interval_id IS NULL) = (active_started_at IS NULL)),
    CHECK ((active_interval_id IS NULL) = (active_checkpoint_at IS NULL)),
    CHECK (active_checkpoint_at >= active_started_at),
    CHECK (active_interval_id IS NOT NULL OR reminder_override_at IS NULL),
    CHECK (active_interval_id IS NULL OR (paused_at IS NULL AND resume_on_startup = 0)),
    CHECK (paused_at IS NULL OR resume_on_startup = 0)
) STRICT;

CREATE TABLE confirmation_drafts (
    interval_id TEXT PRIMARY KEY,
    payload_json TEXT NOT NULL CHECK (json_valid(payload_json)),
    updated_at INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_entries_started_id ON time_entries(started_at DESC, id DESC);
CREATE INDEX idx_allocations_task_entry ON time_allocations(task_id, time_entry_id);
CREATE INDEX idx_tasks_status_updated ON tasks(status, updated_at DESC);
CREATE INDEX idx_tasks_tag ON tasks(tag_id);

INSERT INTO tags (id, name, color) VALUES
    ('uncategorized', '未设置标签', '#64748b'),
    ('development', '开发', '#2563eb'),
    ('meeting', '会议', '#7c3aed'),
    ('communication', '沟通', '#0f766e'),
    ('learning', '学习', '#b45309'),
    ('admin', '行政', '#be185d');

INSERT INTO settings (singleton_id, reminder_interval_minutes, always_on_top) VALUES (1, 30, 1);
INSERT INTO timer_state (singleton_id) VALUES (1);
