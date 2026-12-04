/** Vite 开发预览的演示数据。正式桌面版只通过 Rust 宿主读写。 */
import { allocationIssue, allocationIssueText } from '../domain/allocation';
import type { Edits, Entry, Period, Statistics, Tag, Task, Timer, TodayActivity, Totals } from '../ui/types';

type Handler = (payload: never) => void;
const listeners = new Map<string, Set<Handler>>();
const currentTime = () => Math.floor(Date.now() / 1000);
const sessionStart = currentTime();
const settings = { reminderIntervalMinutes: 30, alwaysOnTop: true, autostart: true, trayResident: true, onboardingRequired: false };
const tags: Tag[] = [
  { id: 'focus', name: '产品设计', color: '#23a48b', archivedAt: null },
  { id: 'build', name: '开发', color: '#6b74ed', archivedAt: null },
  { id: 'sync', name: '沟通', color: '#e7a23b', archivedAt: null },
];
const tasks: Task[] = [
  { id: 'a', name: '梳理确认窗口交互', tagId: 'focus', status: 'in_progress', totalSeconds: 3600, note: '确认时间分配和补标入口。', completedAt: null, latestEntryAt: sessionStart - 4200 },
  { id: 'b', name: '完善本地时间流水', tagId: 'build', status: 'in_progress', totalSeconds: 1800, note: '补充任务与休息的统计。', completedAt: null, latestEntryAt: sessionStart - 4300 },
  { id: 'c', name: '对齐本周任务安排', tagId: 'sync', status: 'completed', totalSeconds: 900, note: null, completedAt: sessionStart - 5200, latestEntryAt: sessionStart - 5200 },
  { id: 'd', name: '检查更新包', tagId: 'build', status: 'not_started', totalSeconds: 0, note: null, completedAt: null, latestEntryAt: null },
];
const entries: Entry[] = [
  { id: 'gap', source: 'dynamic_confirmation', markStatus: 'undefined', startedAt: sessionStart - 4200, endedAt: sessionStart - 3000, allocations: [], restSeconds: 0, restNote: null, unallocatedSeconds: null, note: null },
  { id: 'past', source: 'dynamic_confirmation', markStatus: 'confirmed', startedAt: sessionStart - 9900, endedAt: sessionStart - 4200, allocations: [{ taskId: 'a', durationSeconds: 3600, note: '调整分隔条和历史补标入口。' }, { taskId: 'b', durationSeconds: 1800, note: null }], restSeconds: 300, restNote: null, unallocatedSeconds: 0, note: '完成交互梳理和数据结构讨论。' },
];
const drafts = new Map<string, Edits>();
let activeSegmentId: string | null = 'active';
let startedAt: number | null = sessionStart - 2800;
let reminderAt: number | null = sessionStart - 1000;
let entryId = new URLSearchParams(location.search).get('entryId');

/** 发布单窗口演示事件。 */
function emit(event: string, value?: unknown) {
  listeners.get(event)?.forEach((handler) => handler(value as never));
}

/** 返回与桌面端相同的计时快照。 */
function timer(): Timer {
  const now = currentTime();
  return { activeSegmentId, startedAt, reminderAt, now, status: reminderAt == null ? 'paused' : reminderAt <= now ? 'waiting_confirmation' : 'running' };
}

/** 保存预览的录入结果，使用当前时刻计算末段长度。 */
function saveEntry(record: Entry, edits: Edits) {
  const duration = record.endedAt - record.startedAt;
  const issue = allocationIssue(duration, edits.segments.length, edits.boundariesSeconds);
  if (issue) throw new Error(allocationIssueText(issue, duration));
  const added = new Map(edits.newTasks.map((entry) => {
    const id = crypto.randomUUID();
    tasks.unshift({ id, name: entry.name, tagId: entry.tagId || tags[0].id, status: 'not_started', totalSeconds: 0, note: null, completedAt: null, latestEntryAt: null });
    return [entry.clientKey, id];
  }));
  const taskId = (task: Edits['completeTasks'][number]) => task.kind === 'existing' ? task.taskId : added.get(task.clientKey)!;
  const bounds = [0, ...edits.boundariesSeconds, duration];
  record.markStatus = 'confirmed';
  record.note = edits.note ?? null;
  record.allocations = [];
  record.restSeconds = 0;
  record.restNote = null;
  edits.segments.forEach((segment, index) => {
    const seconds = Math.max(0, bounds[index + 1] - bounds[index]);
    if (segment.kind === 'rest') {
      record.restSeconds = seconds;
      record.restNote = segment.note ?? null;
    } else if (segment.kind === 'task' && seconds) {
      record.allocations.push({ taskId: taskId(segment.task), durationSeconds: seconds, note: segment.note ?? null });
    }
  });
  record.unallocatedSeconds = duration - record.restSeconds - record.allocations.reduce((sum, item) => sum + item.durationSeconds, 0);
  edits.completeTasks.forEach((reference) => {
    const task = tasks.find((item) => item.id === taskId(reference));
    if (task) Object.assign(task, { status: 'completed', completedAt: currentTime() });
  });
  for (const allocation of record.allocations) {
    const task = tasks.find((item) => item.id === allocation.taskId);
    // 演示确认后也将最近使用时刻更新到本次流水的结束时间。
    if (task) task.latestEntryAt = Math.max(task.latestEntryAt ?? record.endedAt, record.endedAt);
    if (task?.status === 'not_started') task.status = 'in_progress';
  }
  for (const change of edits.taskTags ?? []) {
    const task = tasks.find((item) => item.id === change.taskId);
    if (task) task.tagId = change.tagId;
  }
  drafts.delete(record.id);
  return record;
}

/** 读取演示记录的分配与合计，按指定区间截取。 */
function previewParts(entry: Entry, start: number, end: number): TodayActivity['periods'][number]['parts'] {
  const duration = entry.endedAt - entry.startedAt;
  if (duration <= 0 || start >= end) return [];
  const from = Math.max(0, start - entry.startedAt);
  const until = Math.min(duration, end - entry.startedAt);
  if (from >= until) return [];
  const parts: TodayActivity['periods'][number]['parts'] = entry.allocations.map((allocation) => ({
    taskId: allocation.taskId, taskName: tasks.find((task) => task.id === allocation.taskId)?.name ?? null,
    kind: 'task', seconds: allocation.durationSeconds,
  }));
  parts.push({ taskId: null, taskName: null, kind: 'rest', seconds: entry.restSeconds });
  parts.push({ taskId: null, taskName: null, kind: 'unallocated', seconds: entry.markStatus === 'undefined' ? duration : entry.unallocatedSeconds ?? 0 });
  // 与宿主使用同一顺序对区间前缀取整，再做差得到裁剪后的各项时长。
  const prefixParts = (offset: number) => {
    let remainingDuration = duration;
    let remainingPrefix = offset;
    return parts.map(({ seconds }) => {
      if (!seconds) return 0;
      const prefix = Math.floor(remainingPrefix * seconds / remainingDuration);
      remainingDuration -= seconds;
      remainingPrefix -= prefix;
      return prefix;
    });
  };
  const before = prefixParts(from);
  const after = prefixParts(until);
  return parts.map((part, index) => ({ ...part, seconds: after[index] - before[index] })).filter((part) => part.seconds > 0);
}

/** 取得演示当天的本地午夜与次日午夜。 */
function previewDay(date: string) {
  const day = new Date(`${date}T00:00`);
  const start = day.getTime() / 1000;
  const end = day.setHours(24) / 1000;
  return { start, end };
}

/** 判断演示原流水是否覆盖本地凌晨四点。 */
function previewCoversFour(entry: Entry): boolean {
  const boundary = new Date(entry.startedAt * 1000);
  boundary.setHours(4, 0, 0, 0);
  if (boundary.getTime() / 1000 < entry.startedAt) {
    boundary.setDate(boundary.getDate() + 1);
    boundary.setHours(4, 0, 0, 0);
  }
  return boundary.getTime() / 1000 < entry.endedAt;
}

/** 只有原流水覆盖四点的休息部分会从汇总和柱图中扣除。 */
function previewIsExcludedRest(entry: Entry, part: TodayActivity['periods'][number]['parts'][number]): boolean {
  return part.kind === 'rest' && previewCoversFour(entry);
}

/** 用演示流水生成今日柱图和休息扣除量。 */
function previewActivity(date: string): TodayActivity {
  const { start, end } = previewDay(date);
  let excludedRestSeconds = 0;
  const periods: TodayActivity['periods'] = [];
  for (const entry of entries) {
    if (entry.markStatus !== 'confirmed' || entry.startedAt >= end || entry.endedAt <= start) continue;
    const parts = previewParts(entry, start, end).filter((part) => {
      if (!previewIsExcludedRest(entry, part)) return true;
      excludedRestSeconds += part.seconds;
      return false;
    });
    if (parts.length) periods.push({ id: entry.id, startedAt: Math.max(entry.startedAt, start), endedAt: Math.min(entry.endedAt, end), parts });
  }
  return { periods: periods.sort((left, right) => left.startedAt - right.startedAt), excludedRestSeconds };
}

/** 格式化预览统计的本地日期键。 */
function previewDateKey(date: Date): string {
  const month = String(date.getMonth() + 1).padStart(2, '0');
  const day = String(date.getDate()).padStart(2, '0');
  return `${date.getFullYear()}-${month}-${day}`;
}

/** 周从周一开始，月从当月一日开始。日历步进不使用固定秒数。 */
function previewReportRange(date: string, period: Period) {
  const start = new Date(`${date}T12:00`);
  if (period === 'week') start.setDate(start.getDate() - (start.getDay() + 6) % 7);
  if (period === 'month') start.setDate(1);
  const end = new Date(start);
  if (period === 'month') end.setMonth(end.getMonth() + 1);
  else end.setDate(end.getDate() + (period === 'week' ? 7 : 1));
  return { start, end };
}

/** 将选定区间内的流水按日分摊、过滤，再汇总预览统计。 */
function previewReport(date: string, period: Period = 'day'): Statistics {
  const { start, end } = previewReportRange(date, period);
  const range = { startDate: previewDateKey(start), endDateExclusive: previewDateKey(end), timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone };
  const totals: Totals = { totalSeconds: 0, workSeconds: 0, restSeconds: 0, unallocatedSeconds: 0 };
  const secondsByTask = new Map<string, number>();
  const trend: Statistics['trend'] = [];
  for (const cursor = new Date(start); cursor < end; cursor.setDate(cursor.getDate() + 1)) {
    const bucket = previewReportDay(previewDateKey(cursor));
    totals.totalSeconds += bucket.totalSeconds;
    totals.workSeconds += bucket.workSeconds;
    totals.restSeconds += bucket.restSeconds;
    totals.unallocatedSeconds += bucket.unallocatedSeconds;
    for (const { taskId, seconds } of bucket.byTask) {
      secondsByTask.set(taskId, (secondsByTask.get(taskId) ?? 0) + seconds);
    }
    trend.push(bucket);
  }
  const byTask = tasks.map((task) => ({ taskId: task.id, taskName: task.name, tagId: task.tagId, seconds: secondsByTask.get(task.id) ?? 0 })).filter((item) => item.seconds > 0);
  const byTag = tags.map((tag) => ({ tagId: tag.id, tagName: tag.name, seconds: byTask.filter((task) => task.tagId === tag.id).reduce((sum, task) => sum + task.seconds, 0) })).filter((tag) => tag.seconds > 0);
  const startAt = previewDay(range.startDate).start;
  const endAt = previewDay(range.endDateExclusive).start;
  const completedTaskCount = tasks.filter((task) => task.completedAt != null && task.completedAt >= startAt && task.completedAt < endAt).length;
  return { range, totals, trend, byTask, byTag, completedTaskCount };
}

/** 累加当日范围内的可见分配，将同一天同一任务的用时合并。 */
function previewReportDay(date: string) {
  const { start, end } = previewDay(date);
  const day = { date, totalSeconds: 0, workSeconds: 0, restSeconds: 0, unallocatedSeconds: 0 };
  const secondsByTask = new Map<string, number>();
  for (const entry of entries) {
    for (const part of previewParts(entry, start, end)) {
      if (previewIsExcludedRest(entry, part)) continue;
      day.totalSeconds += part.seconds;
      if (part.kind === 'rest') day.restSeconds += part.seconds;
      if (part.kind === 'unallocated') day.unallocatedSeconds += part.seconds;
      if (!part.taskId) continue;
      day.workSeconds += part.seconds;
      secondsByTask.set(part.taskId, (secondsByTask.get(part.taskId) ?? 0) + part.seconds);
    }
  }
  const byTask = Array.from(secondsByTask, ([taskId, seconds]) => ({ taskId, seconds }));
  return { ...day, byTask };
}

/** 注册预览事件。 */
export function previewListen(event: string, listener: Handler): () => void {
  const group = listeners.get(event) ?? new Set();
  listeners.set(event, group);
  group.add(listener);
  return () => { group.delete(listener); };
}

/** 处理浏览器预览可用的宿主操作。 */
export async function previewCall<T>(command: string, parameters: Record<string, unknown> = {}): Promise<T> {
  const id = parameters.id as string;
  const segmentId = parameters.activeSegmentId as string;
  const edits = parameters.edits as Edits | undefined;
  const input = parameters.input as Edits & { startedAt?: number; endedAt?: number; taskId?: string; markStatus?: string; tagId?: string; name?: string; color?: string; range?: { anchorDate: string; period?: Period } };
  const now = currentTime();
  let result: unknown;
  switch (command) {
    case 'timer_get_state': return timer() as T;
    case 'task_list': case 'task_list_selectable': return structuredClone(tasks) as T;
    case 'tag_list': return structuredClone(tags) as T;
    case 'settings_get': return { ...settings } as T;
    case 'settings_update': result = Object.assign(settings, input); break;
    case 'complete_onboarding': result = Object.assign(settings, input, { onboardingRequired: false }); break;
    case 'backup_findo': case 'import_data': return { status: 'cancelled' } as T;
    case 'statistics_query': return previewReport(input?.range?.anchorDate ?? previewDateKey(new Date()), input?.range?.period) as T;
    case 'today_activity_query': return previewActivity(input.range!.anchorDate) as T;
    case 'export_time_entries': return { status: 'cancelled' } as T;
    case 'time_entry_list': return structuredClone(entries.filter((item) => (!input?.markStatus || item.markStatus === input.markStatus) && (!input?.taskId || item.allocations.some((item) => item.taskId === input.taskId)))) as T;
    case 'time_entry_get': return structuredClone({ entry: entries.find((item) => item.id === id), draft: drafts.get(id) ?? null }) as T;
    case 'platform_get_confirmation_mode': return entryId as T;
    case 'platform_show_confirmation':
      entryId = (parameters.entryId as string | null) ?? null;
      emit('finedo:confirmation-mode', entryId);
      return undefined as T;
    case 'platform_hide_confirmation': return undefined as T;
    case 'confirmation_get_current': {
      const lowerBoundAt = parameters.lowerBoundAt as number | undefined ?? entries.find((item) => item.markStatus === 'confirmed' && item.endedAt <= (startedAt ?? 0))?.endedAt ?? null;
      const pendingGap = lowerBoundAt == null ? null : entries.find((item) => item.markStatus === 'undefined' && item.startedAt >= lowerBoundAt && item.endedAt <= (startedAt ?? 0)) ?? null;
      return structuredClone({ timer: timer(), draft: activeSegmentId ? drafts.get(activeSegmentId) ?? null : null, pendingGap, lowerBoundAt }) as T;
    }
    case 'timer_confirm_now':
      reminderAt = now;
      if (new URLSearchParams(location.search).get('window') !== 'confirmation') window.open('/?window=confirmation', 'finedo-confirmation', 'popup,width=780,height=730');
      result = timer(); break;
    case 'timer_resume':
      startedAt = now; activeSegmentId = crypto.randomUUID(); reminderAt = now + settings.reminderIntervalMinutes * 60;
      result = timer(); break;
    case 'confirmation_save_draft':
      if (edits) drafts.set(segmentId, structuredClone(edits));
      return timer() as T;
    case 'confirmation_dismiss':
      if (edits) drafts.set(segmentId, structuredClone(edits));
      reminderAt = now + settings.reminderIntervalMinutes * 60;
      result = timer(); break;
    case 'timer_pause': case 'confirmation_submit': {
      const record: Entry | null = startedAt != null && activeSegmentId && now > startedAt ? { id: activeSegmentId, source: 'dynamic_confirmation', markStatus: 'undefined', startedAt, endedAt: now, note: null, restSeconds: 0, restNote: null, unallocatedSeconds: null, allocations: [] } : null;
      if (record) entries.unshift(edits && command === 'confirmation_submit' ? saveEntry(record, edits) : record);
      if (command === 'timer_pause') { activeSegmentId = null; startedAt = null; reminderAt = null; }
      else { activeSegmentId = crypto.randomUUID(); startedAt = now; reminderAt = now + settings.reminderIntervalMinutes * 60; }
      result = { entryId: record?.id ?? null, timer: timer() }; break;
    }
    case 'time_entry_update': {
      const index = entries.findIndex((item) => item.id === id);
      if (index < 0) throw new Error('未找到流水');
      const record = { ...entries[index] };
      if (record.markStatus === 'confirmed') {
        record.startedAt = input.startedAt ?? record.startedAt;
        record.endedAt = input.endedAt ?? record.endedAt;
      }
      entries[index] = saveEntry(record, input);
      result = record; break;
    }
    case 'time_entry_create_manual': {
      const record: Entry = { id: crypto.randomUUID(), source: 'manual_backfill', markStatus: 'confirmed', startedAt: input.startedAt ?? now, endedAt: input.endedAt ?? now, note: null, allocations: [], restSeconds: 0, restNote: null, unallocatedSeconds: 0 };
      entries.unshift(saveEntry(record, input)); result = record; break;
    }
    case 'task_create': {
      const task: Task = { id: crypto.randomUUID(), name: input.name ?? '', tagId: input.tagId || tags[0].id, status: 'not_started', totalSeconds: 0, note: input.note ?? null, completedAt: null, latestEntryAt: null };
      tasks.unshift(task); result = task; break;
    }
    case 'task_set_status': case 'task_update':
      result = Object.assign(tasks.find((task) => task.id === id) ?? {}, command === 'task_update' ? input : { status: parameters.status }); break;
    case 'tag_create':
      result = { ...input, id: crypto.randomUUID(), archivedAt: null }; tags.push(result as Tag); break;
    case 'tag_archive': case 'tag_update':
      result = Object.assign(tags.find((tag) => tag.id === id) ?? {}, command === 'tag_update' ? input : { archivedAt: now }); break;
    case 'time_entry_delete': {
      const index = entries.findIndex((item) => item.id === id);
      if (index >= 0) entries.splice(index, 1);
      break;
    }
    default: throw new Error(`浏览器预览暂不支持 ${command}`);
  }
  emit('finedo:changed');
  return structuredClone(result) as T;
}
