/** 验证生产迁移在真实 SQLite 上创建的表与行级约束。 */
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmdirSync, unlinkSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import test from 'node:test';

const migration = readFileSync(new URL('../src-tauri/migrations/001_init.sql', import.meta.url), 'utf8');

/** 给每个约束测试提供独立的空数据库。 */
function openMemoryDatabase(context) {
  const database = new DatabaseSync(':memory:');
  context.after(() => database.close());
  database.exec(migration);
  return database;
}

test('DB-01 生产建表脚本初始化设置与计时行，文件可以重开', () => {
  const directory = mkdtempSync(join(tmpdir(), 'finedo-db-test-'));
  const filename = join(directory, 'test.sqlite3');
  try {
    const initial = new DatabaseSync(filename);
    try {
      initial.exec(migration);
    } finally {
      initial.close();
    }

    const reopened = new DatabaseSync(filename);
    try {
      const settings = reopened.prepare('SELECT * FROM settings').get();
      assert.equal(settings.reminder_interval_minutes, 30);
      assert.equal(settings.always_on_top, 1);
      const timer = reopened.prepare('SELECT * FROM timer_state').get();
      assert.equal(timer.active_interval_id, null);
      assert.equal(timer.active_checkpoint_at, null);
      assert.equal(timer.paused_at, null);
      assert.equal(reopened.prepare('PRAGMA integrity_check').get().integrity_check, 'ok');
    } finally {
      reopened.close();
    }
  } finally {
    unlinkSync(filename);
    rmdirSync(directory);
  }
});

test('DB-04 活动段没有检查点、检查点早于起点或同时标记暂停时写入失败', (context) => {
  const database = openMemoryDatabase(context);
  const update = database.prepare(`
    UPDATE timer_state SET active_interval_id = 'seg-1', active_started_at = 100,
      active_checkpoint_at = ?, paused_at = ? WHERE singleton_id = 1
  `);
  assert.throws(() => update.run(null, null), /CHECK constraint failed/);
  assert.throws(() => update.run(99, null), /CHECK constraint failed/);
  assert.throws(() => update.run(150, 150), /CHECK constraint failed/);
  assert.equal(update.run(100, null).changes, 1);
});

test('DB-05 不落盘零时长流水或带正式休息的未定义流水', (context) => {
  const database = openMemoryDatabase(context);
  const insert = database.prepare(`
    INSERT INTO time_entries (id, source, mark_status, started_at, ended_at, rest_seconds, created_at, updated_at)
    VALUES ('entry-1', 'dynamic_confirmation', ?, 100, ?, ?, 100, 100)
  `);
  assert.throws(() => insert.run('undefined', 100, 0), /CHECK constraint failed/);
  assert.throws(() => insert.run('undefined', 120, 5), /CHECK constraint failed/);
  assert.throws(() => insert.run('confirmed', 120, 21), /CHECK constraint failed/);
  assert.equal(insert.run('undefined', 120, 0).changes, 1);
});
