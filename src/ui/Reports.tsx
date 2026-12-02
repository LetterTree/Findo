// 统计范围、趋势图与任务及标签排行。所有汇总值均由宿主计算。
import { useState } from 'react';
import { ArrowUpRight, ChevronLeft, ChevronRight, Clock3, Coffee, Download, Layers3, TimerReset } from 'lucide-react';
import { call } from '../application/client';
import { PeriodChart } from './PeriodChart';
import { dateKey, duration, Empty, InlineError, PageHeading, reportInput, SectionTitle, taskStatusLabels, useAction, useResource } from './shared';
import type { Period, Statistics, TaskStatus, TodayActivity } from './types';

const periods: { id: Period; name: string }[] = [{ id: 'day', name: '日' }, { id: 'week', name: '周' }, { id: 'month', name: '月' }];
const statusKeys: TaskStatus[] = ['not_started', 'in_progress', 'completed', 'archived'];
const chartViews = [{ id: 'category', label: '按类别' }, { id: 'tasks', label: '按任务' }] as const;
type ChartView = typeof chartViews[number]['id'];
const trendColors = ['#6748c9', '#287f78', '#ba7540', '#4c79b4', '#a85287', '#827334', '#77599c', '#b05566', '#547d94', '#5e803e'];

/** 用扣除凌晨休息后的统计总时长计算任务占比，总时长为零时留空。 */
function taskShare(seconds: number, totalSeconds: number): string | null {
  return totalSeconds > 0
    ? new Intl.NumberFormat('zh-CN', { style: 'percent', maximumFractionDigits: 1 }).format(seconds / totalSeconds)
    : null;
}

/** 查询本地自然日范围并呈现对应统计。 */
export function Reports({ onTimeline }: { onTimeline: (id: string) => void }) {
  const [period, setPeriod] = useState<Period>('week');
  const [anchor, setAnchor] = useState(dateKey());
  const [chart, setChart] = useState<ChartView>('category');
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
    <PageHeading title="时间统计" description="按日、周或月查看用时。覆盖凌晨 04:00 的记录只扣除休息。" action={<div className="button-group"><select aria-label="导出格式" value={format} onChange={(event) => setFormat(event.target.value as 'csv' | 'xlsx')}><option value="csv">CSV</option><option value="xlsx">Excel</option></select><button className="button" onClick={() => void action.run(exportReport)} disabled={action.busy}><Download size={16} />导出</button></div>} />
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
      {period === 'day'
        ? <ReportDayChart key={anchor} input={input} report={report.value?.range.startDate === anchor && report.value.trend.length === 1 ? report.value : undefined} view={chart} />
        : report.value && <Trend report={report.value} view={chart} />}
    </section>
    <div className="today-columns report-columns"><section className="surface">
      <SectionTitle title="任务耗时" />
      <p className="report-share-note">占比按上方的全部时长计算，含计入统计的休息和未分配时间。</p>
      {report.value?.byTask.length ? report.value.byTask.map((row) => <button className="rank-row" key={row.taskId} onClick={() => onTimeline(row.taskId)}>
        <span>{row.taskName}</span><strong>{duration(row.seconds)}</strong><small title="占统计总时长">{taskShare(row.seconds, totals?.totalSeconds ?? 0)}</small><ArrowUpRight size={14} />
      </button>) : <Empty>当前范围内没有任务耗时</Empty>}
    </section>
      <section className="surface"><SectionTitle title="标签分布" />{report.value?.byTag.length ? report.value.byTag.map((row) => <div className="rank-row" key={row.tagId ?? ''}><span>{row.tagName}</span><strong>{duration(row.seconds)}</strong></div>) : <Empty>当前范围内没有标签数据</Empty>}</section></div>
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

/** 统一统计图的类别、任务名称和颜色顺序。 */
function reportChartGroups(report: Statistics, view: ChartView) {
  const byTask = view === 'tasks';
  const series = (byTask
    ? report.byTask.map(({ taskId, taskName }) => ({ id: taskId, name: taskName }))
    : report.byTag.map(({ tagId, tagName }) => ({ id: tagId ?? '', name: tagName }))
  ).map((group, index) => ({ ...group, color: trendColors[index % trendColors.length] }));
  const groupForTask = new Map(report.byTask.map(({ taskId, tagId }) => [taskId, byTask ? taskId : tagId ?? '']));

  /** 统计图只计任务，同一柱中的同类别分配归到一段。 */
  function groupAllocations(allocations: { taskId: string | null; seconds: number }[]) {
    const totals = new Map<string, number>();
    for (const { taskId, seconds } of allocations) {
      const group = taskId === null ? undefined : groupForTask.get(taskId);
      if (group !== undefined) totals.set(group, (totals.get(group) ?? 0) + seconds);
    }
    return series.flatMap(({ id, name, color }) => {
      const seconds = totals.get(id) ?? 0;
      return seconds > 0 ? [{ id, label: name, color, seconds }] : [];
    });
  }

  return { series, groupAllocations };
}

/** 取所选日期的确认时段，沿用今日柱图并应用统计页的分组。 */
function ReportDayChart({ input, report, view }: { input: ReturnType<typeof reportInput>; report?: Statistics; view: ChartView }) {
  const activity = useResource(() => call<TodayActivity>('today_activity_query', { input }), input.range.anchorDate);
  const grouping = report && reportChartGroups(report, view);
  const periods = grouping && activity.value?.periods.map((period) => ({
    ...period, parts: grouping.groupAllocations(period.parts),
  })).filter((period) => period.parts.length > 0);
  return <PeriodChart periods={periods} error={activity.error} emptyText="当前范围内没有任务耗时" />;
}

/** 展示逐日堆叠和当前日期的分配明细，鼠标与键盘使用同一入口。 */
function Trend({ report, view }: { report: Statistics; view: ChartView }) {
  const [selectedDate, setSelectedDate] = useState<string>();
  const { series, groupAllocations } = reportChartGroups(report, view);
  const days = report.trend.map(({ date, byTask }) => {
    const parts = groupAllocations(byTask);
    return { date, parts, seconds: parts.reduce((sum, part) => sum + part.seconds, 0) };
  });
  const activeDays = days.filter((day) => day.seconds > 0);
  const selected = activeDays.find((day) => day.date === selectedDate) ?? activeDays.at(-1);
  if (!selected) return <Empty>当前范围内没有任务耗时</Empty>;
  const maximum = Math.max(...activeDays.map((day) => day.seconds));

  return <div className="trend">
    <div className="trend-chart" role="group" aria-label={view === 'category' ? '每日类别用时' : '每日任务用时'}>
      {days.map(({ date, parts, seconds }, index) => {
        const summary = `${date} · ${duration(seconds)}`;
        const title = [summary, ...parts.map((part) => `${part.label} · ${duration(part.seconds)}`)].join('\n');
        return <div className="trend-item" key={date}>
          {seconds > 0 && <button type="button" className="trend-stack" data-date={date} data-selected={date === selected.date || undefined}
            aria-label={summary} aria-describedby={date === selected.date ? 'report-trend-detail' : undefined} title={title}
            style={{ height: `${seconds / maximum * 100}%` }} onPointerEnter={() => setSelectedDate(date)} onFocus={() => setSelectedDate(date)} onClick={() => setSelectedDate(date)}>
            {parts.map((part) => <i key={part.id} data-series={part.id} aria-hidden="true" title={`${part.label} · ${duration(part.seconds)}`} style={{ background: part.color, flex: part.seconds }} />)}
          </button>}
          {(days.length < 12 || index % 5 === 0) && <small>{date.slice(5)}</small>}
        </div>;
      })}
    </div>
    <div className="trend-detail" id="report-trend-detail">
      <p><strong>{selected.date}</strong><span>{duration(selected.seconds)}</span></p>
      <ul className="legend" aria-label="所选日期的分配">
        {selected.parts.map((part) => <li key={part.id}><i style={{ background: part.color }} aria-hidden="true" />{part.label}<strong>{duration(part.seconds)}</strong></li>)}
      </ul>
    </div>
    <ul className="legend trend-key" aria-label="图例">
      {series.map((group) => <li key={group.id}><i style={{ background: group.color }} aria-hidden="true" />{group.name}</li>)}
    </ul>
  </div>;
}
