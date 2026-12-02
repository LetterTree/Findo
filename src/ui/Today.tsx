// 今日总览。宿主负责计时和流水投影，本页负责展示分段分布、每日合计和待办任务。
import { CheckCircle2, Clock3, Pause, Play } from 'lucide-react';
import { call } from '../application/client';
import { roundedMinutes } from '../domain/allocation';
import { PeriodChart } from './PeriodChart';
import { dateKey, digital, duration, Empty, InlineError, reportInput, SectionTitle, taskStatusLabels, useAction, useHostNow, useResource } from './shared';
import type { Statistics, Tag, Task, Timer, TodayActivity } from './types';

interface TodayProps {
  timer?: Timer;
  sampledAt?: number;
  reminderIntervalMinutes?: number;
  timerError: string;
  onTimerChanged: () => void;
  onTasks: () => void;
  onReports: () => void;
}

// 两张图共享色序，首个任务用品牌紫，休息和未分配保留独立色。
const taskColors = ['#6748c9', '#d49743', '#507cb8', '#b7669d', '#8172aa', '#a65470', '#867b38', '#547d94'];
const restColor = '#4d9e89';
const unallocatedColor = '#a39bb0';
const openStatuses = ['in_progress', 'not_started'] as const;
type ActivityPeriod = TodayActivity['periods'][number];
type ActivityPart = ActivityPeriod['parts'][number];

/** 统一两张图中任务、休息和未分配的配色。 */
function activityPartDisplay(part: ActivityPart, colors: ReadonlyMap<string, string>) {
  if (part.kind === 'rest') return { label: '休息', color: restColor };
  if (part.kind === 'unallocated') return { label: '未分配', color: unallocatedColor };
  return { label: part.taskName ?? '历史任务', color: colors.get(part.taskId ?? '') ?? taskColors[0] };
}

/** 将当前计时与已结算的当日数据呈现在同一工作台。 */
export function Today({ timer, sampledAt, reminderIntervalMinutes, timerError, onTimerChanged, onTasks, onReports }: TodayProps) {
  const now = useHostNow(timer, sampledAt);
  const day = dateKey(new Date(now * 1000));
  const overview = useResource(() => {
    const input = reportInput('day', day);
    return Promise.all([
      call<TodayActivity>('today_activity_query', { input }),
      call<Statistics>('statistics_query', { input }),
    ]);
  }, day);
  const taskData = useResource(() => Promise.all([call<Task[]>('task_list'), call<Tag[]>('tag_list')]), 'today-tasks');
  const [activity, stats] = overview.value ?? [];
  const colors = new Map(stats?.byTask.map(({ taskId }, index) => [taskId, taskColors[index % taskColors.length]] as const));
  return <div className="today-dashboard">
    <TimerPanel timer={timer} now={now} reminderIntervalMinutes={reminderIntervalMinutes} error={timerError} onChanged={onTimerChanged} />
    <ActivityChart periods={activity?.periods} colors={colors} error={overview.error} />
    <TimeBreakdown stats={stats} colors={colors} onReports={onReports} />
    <OpenTasks tasks={taskData.value?.[0]} tags={taskData.value?.[1]} error={taskData.error} onTasks={onTasks} />
  </div>;
}

/** 将今日独有的休息、未分配和任务颜色交给共用柱图。 */
function ActivityChart({ periods, colors, error }: { periods?: ActivityPeriod[]; colors: ReadonlyMap<string, string>; error: string }) {
  const chartPeriods = periods?.map((period) => ({
    ...period,
    parts: period.parts.map((part) => ({
      id: part.taskId ?? part.kind, kind: part.kind, seconds: part.seconds, ...activityPartDisplay(part, colors),
    })),
  }));
  return <section className="surface today-activity" aria-labelledby="today-activity-title">
    <header className="section-title"><h2 id="today-activity-title">任务用时</h2><span className="muted today-chart-caption">每柱一段已确认记录</span></header>
    <PeriodChart periods={chartPeriods} error={error} emptyText="今天暂无已确认的记录" />
  </section>;
}

/** 展示宿主已扣除凌晨休息后的汇总。 */
function TimeBreakdown({ stats, colors, onReports }: {
  stats?: Statistics; colors: ReadonlyMap<string, string>; onReports: () => void;
}) {
  const totalSeconds = stats?.totals.totalSeconds ?? 0;
  const slices = [
    ...(stats?.byTask ?? []).map(({ taskId, taskName, seconds }) => ({ id: taskId, taskId, taskName, seconds, kind: 'task' } as const)),
    { id: 'rest', taskId: null, taskName: null, seconds: stats?.totals.restSeconds ?? 0, kind: 'rest' } as const,
    { id: 'unallocated', taskId: null, taskName: null, seconds: stats?.totals.unallocatedSeconds ?? 0, kind: 'unallocated' } as const,
  ].filter(({ seconds }) => seconds > 0);
  const details = slices.map((slice) => ({ ...slice, ...activityPartDisplay(slice, colors) }));
  return <section className="surface today-distribution" aria-label="时间去向"><SectionTitle title="时间去向" action="统计" onAction={onReports} />
    <div className="today-breakdown"><strong>{duration(totalSeconds)}</strong><small>合计 · 覆盖凌晨 04:00 的记录只扣除休息</small></div>
    {slices.length ? <>
      <div className="distribution" aria-hidden="true">{details.map(({ id, label, seconds, color }) => <span key={id} title={`${label} ${duration(seconds)}`} style={{ flex: seconds, background: color }} />)}</div>
      <dl className="distribution-details">{details.map(({ id, label, seconds, color }) => <div key={id}>
        <dt><i className="color-dot" style={{ background: color }} aria-hidden="true" />{label}</dt><dd>{duration(seconds)}</dd>
      </div>)}</dl>
    </> : <Empty>{stats ? '今日暂无计入汇总的时间' : '正在读取今日汇总…'}</Empty>}
  </section>;
}

/** 按看板状态紧凑列出所有尚未完成的任务。 */
function OpenTasks({ tasks, tags, error, onTasks }: { tasks?: Task[]; tags?: Tag[]; error: string; onTasks: () => void }) {
  const tagsById = new Map(tags?.map((tag) => [tag.id, tag]));
  return <section className="surface today-todo" aria-label="待办任务"><SectionTitle title="待办任务" action="任务看板" onAction={onTasks} />
    <InlineError text={error} />
    {tasks ? <div className="today-open-tasks">
      {openStatuses.map((status) => {
        const group = tasks.filter((task) => task.status === status);
        const label = taskStatusLabels[status];
        return <div className={`today-task-column ${status}`} key={status}>
          <h3><i className={`status-dot ${status}`} aria-hidden="true" />{label}<small>{group.length}</small></h3>
          {group.length > 0
            ? <ul aria-label={label}>{group.map((task) => <OpenTaskCard key={task.id} task={task} tag={tagsById.get(task.tagId)} />)}</ul>
            : <p className="today-task-empty">暂无任务</p>}
        </div>;
      })}
    </div> : !error && <Empty>正在读取任务…</Empty>}
  </section>;
}

/** 在只读待办小卡上保留任务名称、标签和累计用时。 */
function OpenTaskCard({ task, tag }: { task: Task; tag?: Tag }) {
  return <li className="today-task-card" style={{ '--task-color': tag?.color } as React.CSSProperties}>
    <strong>{task.name}</strong>
    <div className="today-task-meta">
      <span className="today-task-tag"><i className="color-dot" style={{ background: tag?.color }} aria-hidden="true" />{tag?.name ?? '未分类'}</span>
      {task.totalSeconds > 0 && <span className="today-task-time" title="累计用时"><Clock3 size={11} aria-hidden="true" />{duration(task.totalSeconds)}</span>}
    </div>
  </li>;
}

/** 显示按当前区间计算的提醒余量，以及暂停、继续、确认入口。 */
function TimerPanel({ timer, now, reminderIntervalMinutes, error, onChanged }: {
  timer?: Timer; now: number; reminderIntervalMinutes?: number; error: string; onChanged: () => void;
}) {
  const action = useAction();
  const running = timer?.status === 'running' || timer?.status === 'waiting_confirmation';
  const waiting = timer?.status === 'waiting_confirmation' || Boolean(running && timer?.reminderAt != null && timer.reminderAt <= now);
  const elapsed = running ? now - (timer?.startedAt ?? now) : 0;
  const remaining = reminderIntervalMinutes == null ? null : Math.max(0, reminderIntervalMinutes - roundedMinutes(elapsed));
  /** 让宿主迁移状态后刷新主窗快照。 */
  function run(command: string) { void action.run(async () => { await call(command); onChanged(); }); }
  return <section className="timer-panel" aria-labelledby="today-timer-title" data-waiting={waiting || undefined}>
    <div className="timer-content">
      <span className="timer-mark" aria-hidden="true"><i /><i /><i /></span>
      <div className="timer-label"><h2 id="today-timer-title">当前区间</h2><span className="timer-pill">{running && <span className="live-dot" />}{waiting ? '待确认' : running ? '计时中' : timer?.status === 'paused' ? '已暂停' : '未开始'}</span></div>
      <strong className="timer-number">{digital(elapsed)}</strong>
    </div>
    <div className="timer-controls">
      {running && remaining != null && <span className="timer-reminder"><Clock3 size={14} />距下次提醒 {remaining} 分钟</span>}
      <div className="timer-actions">
        {running ? <><button type="button" className="button small timer-primary" data-testid="confirm-now" onClick={() => run('timer_confirm_now')} disabled={action.busy}><CheckCircle2 size={15} />立即确认</button><button type="button" className="button small timer-secondary" data-testid="pause-timer" onClick={() => run('timer_pause')} disabled={action.busy}><Pause size={15} />暂停</button></> : <button type="button" className="button small timer-primary" data-testid="resume-timer" onClick={() => run('timer_resume')} disabled={action.busy || !timer}><Play size={15} />{timer?.status === 'paused' ? '继续计时' : '开始计时'}</button>}
      </div>
    </div>
    <InlineError text={action.error || error} />
  </section>;
}
