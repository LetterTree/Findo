// 统计范围、趋势图与任务及标签排行。所有汇总值均由宿主计算。
import { useState } from 'react';
import { ArrowUpRight, ChevronLeft, ChevronRight, Clock3, Coffee, Download, Layers3, TimerReset } from 'lucide-react';
import { call } from '../application/client';
import { dateKey, duration, Empty, InlineError, PageHeading, reportInput, SectionTitle, taskStatusLabels, useAction, useResource } from './shared';
import type { Period, Statistics, TaskStatus, Totals } from './types';

const periods: { id: Period; name: string }[] = [{ id: 'day', name: '日' }, { id: 'week', name: '周' }, { id: 'month', name: '月' }];
const statusKeys: TaskStatus[] = ['not_started', 'in_progress', 'completed', 'archived'];
const chartViews = [{ id: 'trend', label: '时间趋势' }, { id: 'tasks', label: '按任务耗时' }] as const;
type ChartView = typeof chartViews[number]['id'];

/** 用报告的总记录时长计算任务占比，总时长为零时留空。 */
function taskShare(seconds: number, totalSeconds: number): string | null {
  return totalSeconds > 0
    ? new Intl.NumberFormat('zh-CN', { style: 'percent', maximumFractionDigits: 1 }).format(seconds / totalSeconds)
    : null;
}

/** 查询本地自然日范围并呈现对应统计。 */
export function Reports({ onTimeline }: { onTimeline: (id: string) => void }) {
  const [period, setPeriod] = useState<Period>('week');
  const [anchor, setAnchor] = useState(dateKey());
  const [chart, setChart] = useState<ChartView>('trend');
  const [format, setFormat] = useState<'csv' | 'xlsx'>('csv');
  const [message, setMessage] = useState('');
  const input = reportInput(period, anchor);
  const report = useResource(() => call<Statistics>('statistics_query', { input }), `${period}:${anchor}`);
  const action = useAction();
  const totals = report.value?.totals;
  /** 根据报告粒度移动日期锚点。 */
  function shift(direction: number) {
    const current = new Date(`${anchor}T12:00:00`);
    if (period === 'month') current.setMonth(current.getMonth() + direction, 1);
    else current.setDate(current.getDate() + direction * (period === 'week' ? 7 : 1));
    setAnchor(dateKey(current));
  }
  /** 通过宿主保存报表文件。 */
  async function exportReport() {
    setMessage('');
    const result = await call<{ status: 'saved' | 'cancelled'; fileName?: string }>('export_time_entries', { input: { ...input, format } });
    if (result.status === 'saved') setMessage(`已导出 ${result.fileName ?? (format === 'csv' ? 'CSV' : 'Excel')}`);
  }
  return <>
    <PageHeading title="时间统计" description="按日、周或月查看任务和时间分布。" action={<div className="button-group"><select aria-label="导出格式" value={format} onChange={(event) => setFormat(event.target.value as 'csv' | 'xlsx')}><option value="csv">CSV</option><option value="xlsx">Excel</option></select><button className="button" onClick={() => void action.run(exportReport)} disabled={action.busy}><Download size={16} />导出</button></div>} />
    <div className="filter-bar report-filter"><div className="segmented">{periods.map(({ id, name }) => <button key={id} className={period === id ? 'active' : ''} aria-pressed={period === id} onClick={() => setPeriod(id)}>{name}</button>)}</div><div className="date-control"><button className="icon-button" aria-label="上一个周期" onClick={() => shift(-1)}><ChevronLeft size={18} /></button><input type="date" aria-label="选择统计日期" value={anchor} onChange={(event) => { if (event.target.value) setAnchor(event.target.value); }} /><button className="icon-button" aria-label="下一个周期" onClick={() => shift(1)}><ChevronRight size={18} /></button></div><button className="button small" onClick={() => setAnchor(dateKey())}>今天</button></div>
    <InlineError text={report.error || action.error} />{message && <p className="success-note" role="status">{message}</p>}
    <div className="metric-grid report-metrics">{[
      { label: '全部时长', value: totals?.totalSeconds, icon: Layers3, color: 'violet' },
      { label: '任务时长', value: totals?.workSeconds, icon: Clock3, color: 'violet' },
      { label: '休息时长', value: totals?.restSeconds, icon: Coffee, color: 'mint' },
      { label: '未分配', value: totals?.unallocatedSeconds, icon: TimerReset, color: 'blue' },
    ].map(({ label, value, icon: Icon, color }) => <article key={label} className="metric-card"><span className={`metric-icon ${color}`}><Icon size={19} /></span><div><h2>{label}</h2><strong>{duration(value ?? 0)}</strong></div></article>)}</div>
    <section className="surface">
      <header className="section-title chart-heading"><h2>时长图表</h2><div className="segmented" role="group" aria-label="图表显示方式">
        {chartViews.map(({ id, label }) => <button key={id} className={chart === id ? 'active' : ''} aria-pressed={chart === id} onClick={() => setChart(id)}>{label}</button>)}
      </div></header>
      {chart === 'trend' ? <Trend days={report.value?.trend ?? []} /> : <TaskChart tasks={report.value?.byTask ?? []} />}
    </section>
    <div className="today-columns report-columns"><section className="surface">
      <SectionTitle title="任务耗时" />
      <p className="report-share-note">占比按总记录时长计算，含休息和未分配时间。</p>
      {report.value?.byTask.length ? report.value.byTask.map((row) => <button className="rank-row" key={row.taskId} onClick={() => onTimeline(row.taskId)}>
        <span>{row.taskName}</span><strong>{duration(row.seconds)}</strong><small title="占总记录时长">{taskShare(row.seconds, totals?.totalSeconds ?? 0)}</small><ArrowUpRight size={14} />
      </button>) : <Empty>当前范围内没有任务耗时</Empty>}
    </section>
      <section className="surface"><SectionTitle title="标签分布" />{report.value?.byTag.length ? report.value.byTag.map((row) => <div className="rank-row" key={row.tagId}><span>{row.tagName}</span><strong>{duration(row.seconds)}</strong></div>) : <Empty>当前范围内没有标签数据</Empty>}</section></div>
    {report.value && <TaskActivity report={report.value} />}
  </>;
}

/** 展示统计期内完成量，以及有时长记录的任务状态。 */
function TaskActivity({ report }: { report: Statistics }) {
  return <section className="surface task-activity"><SectionTitle title="任务完成情况" />
    <div className="task-activity-content"><div className="activity-completed"><strong>{report.completedTaskCount}</strong><small>本期完成任务</small></div>
      <dl className="activity-statuses" aria-label="本期有记录任务的状态分布">{statusKeys.map((status) => <div key={status}><dt>{taskStatusLabels[status]}</dt><dd>{report.taskStatusCounts?.[status] ?? 0}</dd></div>)}</dl>
    </div>
  </section>;
}

/** 用相同尺度比较当前统计范围内各个任务的时长。 */
function TaskChart({ tasks }: { tasks: Statistics['byTask'] }) {
  if (!tasks.length) return <Empty>当前范围内没有任务耗时</Empty>;
  const max = tasks.reduce((highest, { seconds }) => Math.max(highest, seconds), 1);
  return <ul className="report-task-chart" aria-label="各任务耗时对比">
    {tasks.map(({ taskId, taskName, seconds }) => <li className="report-task-bar" key={taskId}>
      <span>{taskName}</span><strong>{duration(seconds)}</strong>
      <span aria-hidden="true"><i style={{ width: `${seconds / max * 100}%` }} /></span>
    </li>)}
  </ul>;
}

/** 用 CSS 柱图展示宿主按日聚合的原始分类。 */
function Trend({ days }: { days: ({ date: string } & Totals)[] }) {
  const max = Math.max(1, ...days.map((day) => day.totalSeconds));
  if (!days.length) return <Empty>当前范围内没有趋势数据</Empty>;
  return <div className="trend"><div className="trend-chart" aria-label="每日时长分布">
    {days.map((day, index) => <div className="trend-item" key={day.date}><div title={`${day.date} · ${duration(day.totalSeconds)}`} className="trend-stack" style={{ height: `${day.totalSeconds / max * 100}%` }}><i className="violet" style={{ flex: day.workSeconds }} /><i className="mint" style={{ flex: day.restSeconds }} /><i className="blue" style={{ flex: day.unallocatedSeconds }} /></div><small>{days.length < 12 || index % 5 === 0 ? day.date.slice(5) : '\u00a0'}</small></div>)}
  </div><div className="legend"><span><i className="violet" />任务</span><span><i className="mint" />休息</span><span><i className="blue" />未分配</span></div></div>;
}
