-- 修复旧版本中已有耗时却仍待开始的任务。任务晚于原流水创建的修改保留。
UPDATE tasks
SET status = 'in_progress'
WHERE status = 'not_started'
  AND EXISTS (
    SELECT 1
    FROM time_allocations AS allocation
    JOIN time_entries AS entry ON entry.id = allocation.time_entry_id
    WHERE allocation.task_id = tasks.id
      AND allocation.duration_seconds > 0
      AND entry.mark_status = 'confirmed'
      AND entry.created_at >= tasks.updated_at
  );
