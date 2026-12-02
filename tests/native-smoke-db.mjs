/** 读取隔离原生烟测数据库的一致快照，并核验当前步骤。 */
import assert from 'node:assert/strict';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';

const [, , smokeDirectory, phase, originalId] = process.argv;
assert.ok(smokeDirectory, '请传入 FINEDO_TEST_DATA_DIR');
const database = new DatabaseSync(join(smokeDirectory, 'finedo.sqlite3'), { readOnly: true });
try {
  database.exec('BEGIN');
  const settings = database.prepare('SELECT * FROM settings WHERE singleton_id = 1').get();
  const timer = database.prepare('SELECT * FROM timer_state WHERE singleton_id = 1').get();
  const entries = database.prepare(`
    SELECT id, started_at, ended_at, mark_status, rest_seconds
    FROM time_entries ORDER BY started_at, id
  `).all();
  const draftIds = database.prepare('SELECT interval_id FROM confirmation_drafts ORDER BY interval_id').all();
  const original = entries.find((entry) => entry.id === originalId);

  switch (phase) {
    case 'fresh':
      assert.equal(settings.onboarding_completed_at, null);
      assert.equal(timer.active_interval_id, null);
      assert.equal(entries.length, 0);
      break;
    case 'idle':
      assert.ok(settings.onboarding_completed_at);
      assert.equal(timer.active_interval_id, null);
      assert.equal(timer.paused_at, null);
      assert.equal(entries.length, 0);
      break;
    case 'running':
      assert.ok(timer.active_interval_id);
      assert.ok(timer.active_checkpoint_at >= timer.active_started_at);
      assert.equal(timer.paused_at, null);
      if (originalId) {
        assert.notEqual(timer.active_interval_id, originalId);
        assert.equal(original?.mark_status, 'undefined');
        assert.ok(timer.active_started_at >= original.ended_at);
      }
      break;
    case 'paused':
      assert.equal(timer.active_interval_id, null);
      assert.ok(timer.paused_at);
      assert.equal(original?.mark_status, 'undefined');
      assert.equal(original.ended_at, timer.paused_at);
      break;
    case 'exited':
      assert.equal(timer.active_interval_id, null);
      assert.equal(timer.resume_on_startup, 1);
      assert.equal(original?.mark_status, 'undefined');
      assert.ok(original.ended_at > original.started_at);
      break;
    default:
      assert.fail('步骤须为 fresh、idle、running、paused 或 exited');
  }
  for (let index = 1; index < entries.length; index += 1) {
    assert.ok(entries[index - 1].ended_at <= entries[index].started_at, '正式流水不得重叠');
  }
  console.log(JSON.stringify({ phase, settings, timer, entries, draftIds }, null, 2));
} finally {
  database.close();
}
