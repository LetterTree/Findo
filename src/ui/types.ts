// UI 所需的宿主 DTO。持久化字段及约束由 Rust 定义，界面仅消费业务视图。
export type TaskStatus = 'not_started' | 'in_progress' | 'completed' | 'archived';
export type TimerStatus = 'running' | 'waiting_confirmation' | 'paused' | 'idle';
export type EntrySource = 'dynamic_confirmation' | 'manual_backfill';
export type MarkStatus = 'undefined' | 'confirmed';
export type Period = 'day' | 'week' | 'month';

export interface Task {
  id: string;
  name: string;
  tagId: string;
  status: TaskStatus;
  note: string | null;
  completedAt: number | null;
  totalSeconds: number;
  latestEntryAt: number | null;
}

export interface Tag { id: string; name: string; color: string; archivedAt: number | null }

export interface Timer {
  status: TimerStatus;
  activeSegmentId: string | null;
  startedAt: number | null;
  reminderAt: number | null;
  now: number;
}

export interface Preferences {
  reminderIntervalMinutes: number;
  alwaysOnTop: boolean;
  autostart: boolean;
  trayResident: boolean;
  onboardingRequired: boolean;
}

export type TaskRef = { kind: 'existing'; taskId: string } | { kind: 'draft'; clientKey: string };
export type Segment =
  | { kind: 'task'; task: TaskRef; note?: string }
  | { kind: 'rest'; note?: string }
  | { kind: 'unallocated' };

export interface Edits {
  newTasks: { clientKey: string; name: string; tagId: string }[];
  segments: Segment[];
  boundariesSeconds: number[];
  completeTasks: TaskRef[];
  taskTags?: { taskId: string; tagId: string }[];
  note?: string;
}

export interface Entry {
  id: string;
  source: EntrySource;
  markStatus: MarkStatus;
  startedAt: number;
  endedAt: number;
  note: string | null;
  restSeconds: number;
  restNote: string | null;
  unallocatedSeconds: number | null;
  allocations: { taskId: string; durationSeconds: number; note: string | null }[];
}

export interface EntryDetail { entry: Entry; draft: Edits | null }
export interface Gap { id: string; startedAt: number; endedAt: number }
export interface ConfirmationContext {
  timer: Timer;
  draft: Edits | null;
  pendingGap: Gap | null;
  lowerBoundAt: number | null;
}

export interface Totals {
  totalSeconds: number;
  workSeconds: number;
  restSeconds: number;
  unallocatedSeconds: number;
}

export interface Statistics {
  range: { startDate: string; endDateExclusive: string; timeZone: string };
  totals: Totals;
  trend: ({ date: string; byTask: { taskId: string; seconds: number }[] } & Totals)[];
  byTask: { taskId: string; taskName: string; tagId: string | null; seconds: number }[];
  byTag: { tagId: string | null; tagName: string; seconds: number }[];
  completedTaskCount: number;
  taskStatusCounts?: Partial<Record<TaskStatus, number>>;
}

/** 今日图表中的流水区间及对应的休息扣除量。 */
export interface TodayActivity {
  periods: {
    id: string;
    startedAt: number;
    endedAt: number;
    parts: { taskId: string | null; taskName: string | null; kind: 'task' | 'rest' | 'unallocated'; seconds: number }[];
  }[];
  excludedRestSeconds: number;
}
