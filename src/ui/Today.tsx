// 今日总览。宿主负责计时和流水投影，本页负责展示分段分布、每日合计和待办任务。
import { useState } from 'react';
import { CheckCircle2, Clock3, Pause, Play } from 'lucide-react';
import { call } from '../application/client';
import { roundedMinutes, secondsPerMinute } from '../domain/allocation';
import { clockAt, dateKey, digital, duration, Empty, InlineError, reportInput, SectionTitle, taskStatusLabels, useAction, useHostNow, useResource } from './shared';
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

/** 柱高和明细合计使用实际计入今日的分配时长。 */
function activitySeconds(period: ActivityPeriod) {
  return period.parts.reduce((sum, part) => sum + part.seconds, 0);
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
    <TimeBreakdown stats={stats} excludedRestSeconds={activity?.excludedRestSeconds ?? 0} colors={colors} onReports={onReports} />
    <OpenTasks tasks={taskData.value?.[0]} tags={taskData.value?.[1]} error={taskData.error} onTasks={onTasks} />
  </div>;
}

/** 按确认区间顺序画等宽堆叠柱，柱高和内部比例使用真实时长。 */
function ActivityChart({ periods, colors, error }: { periods?: ActivityPeriod[]; colors: ReadonlyMap<string, string>; error: string }) {
  const [selectedId, setSelectedId] = useState<string>();
  const selected = periods?.find((period) => period.id === selectedId) ?? periods?.[0];
  const longest = periods?.reduce((highest, period) => Math.max(highest, activitySeconds(period)), 0) ?? 0;
  const step = Math.ceil(roundedMinutes(longest) / 3) * secondsPerMinute || secondsPerMinute;
  const maximum = step * 3;
  return <section className="surface today-activity" aria-labelledby="today-activity-title">
    <header className="section-title"><h2 id="today-activity-title">任务用时</h2><span className="muted today-chart-caption">每柱一段已确认记录</span></header>
    <InlineError text={error} />
    {selected ? <>
      <div className="today-chart">
        <div className="today-chart-scale" aria-hidden="true">
          {[maximum, step * 2, step, 0].map((seconds) => <span key={seconds}>{duration(seconds)}</span>)}
        </div>
        <div className="today-chart-scroll">
          <ol className="today-chart-columns" aria-label="已确认区间，按时间顺序排列">
            {periods?.map((period, index) => <ActivityColumn key={period.id} period={period} position={index + 1}
              maximum={maximum} colors={colors} isSelected={period.id === selected.id} onSelect={() => setSelectedId(period.id)} />)}
          </ol>
        </div>
      </div>
      <div className="today-period-detail">
        <p><strong>{clockAt(selected.startedAt)}–{clockAt(selected.endedAt)}</strong><span>{duration(activitySeconds(selected))}</span></p>
        <ul className="legend" aria-label="所选区间的分配">
          {selected.parts.map((part) => {
            const { color, label } = activityPartDisplay(part, colors);
            return <li key={part.taskId ?? part.kind}><i style={{ background: color }} aria-hidden="true" />{label}<b>{duration(part.seconds)}</b></li>;
          })}
        </ul>
      </div>
    </> : !error && <Empty>{periods ? '今天暂无已确认的记录' : '正在读取今天的记录…'}</Empty>}
  </section>;
}

/** 一根柱子包含实时时长与可通过键盘查看的分配明细。 */
function ActivityColumn({ period, position, maximum, colors, isSelected, onSelect }: {
  period: ActivityPeriod; position: number; maximum: number; colors: ReadonlyMap<string, string>; isSelected: boolean; onSelect: () => void;
}) {
  const span = activitySeconds(period);
  const parts = period.parts.map((part) => ({ ...part, ...activityPartDisplay(part, colors) }));
  const descriptionId = `today-period-${position}-detail`;
  return <li>
    <button type="button" className="today-period-stack" data-selected={isSelected || undefined} style={{ height: `${span / maximum * 100}%` }}
      aria-label={`区间 ${position}，${clockAt(period.startedAt)} 至 ${clockAt(period.endedAt)}，${duration(span)}`}
      aria-describedby={descriptionId} onFocus={onSelect} onPointerEnter={onSelect} onClick={onSelect}>
      {parts.map(({ taskId, kind, seconds, label, color }) => <span key={taskId ?? kind} className="today-period-part"
        data-kind={kind} style={{ background: color, flex: seconds }} aria-hidden="true" title={`${label} · ${duration(seconds)}`} />)}
    </button>
    <span id={descriptionId} hidden>{parts.map(({ label, seconds }) => `${label} ${duration(seconds)}`).join('，')}</span>
  </li>;
}

/** 汇总各项时长，扣除跨过凌晨 04:00 的记录中的休息。 */
function TimeBreakdown({ stats, excludedRestSeconds, colors, onReports }: {
  stats?: Statistics; excludedRestSeconds: number; colors: ReadonlyMap<string, string>; onReports: () => void;
}) {
  const totalSeconds = Math.max(0, (stats?.totals.totalSeconds ?? 0) - excludedRestSeconds);
  const slices = [
    ...(stats?.byTask ?? []).map(({ taskId, taskName, seconds }) => ({ id: taskId, taskId, taskName, seconds, kind: 'task' } as const)),
    { id: 'rest', taskId: null, taskName: null, seconds: (stats?.totals.restSeconds ?? 0) - excludedRestSeconds, kind: 'rest' } as const,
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
