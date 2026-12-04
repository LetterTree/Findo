// 今日待办卡与悬停预览。沿用看板状态与现有任务数据，只负责展示。
import { useEffect, useId, useRef, type CSSProperties } from 'react';
import { ArrowUpRight, Clock3, PanelsTopLeft, X } from 'lucide-react';
import { duration, Empty, InlineError, taskStatusLabels } from './shared';
import type { Tag, Task } from './types';

const openTaskStatuses = ['in_progress', 'not_started'] as const;
const summaryTaskLimit = 4;
type TaskGroup = { status: typeof openTaskStatuses[number]; tasks: Task[] };
type TaskGroupsProps = { groups: TaskGroup[]; tags: ReadonlyMap<string, Tag> };

/** 今日每组只显示四条，同时保留任务总数和完整预览入口。 */
export function TodayTasks({ tasks, tags, error, onTasks }: { tasks?: Task[]; tags?: Tag[]; error: string; onTasks: () => void }) {
  const tagsById = new Map(tags?.map((tag) => [tag.id, tag]));
  const groups = openTaskStatuses.map((status) => ({ status, tasks: tasks?.filter((task) => task.status === status) ?? [] }));
  const hasMoreTasks = groups.some((group) => group.tasks.length > summaryTaskLimit);
  return <section className="surface today-todo" aria-label="待办任务">
    <header className="section-title">
      <h2>待办任务</h2>
      <div className="today-task-actions">
        {hasMoreTasks && <TodayTaskPreview groups={groups} tags={tagsById} />}
        <button type="button" className="text-button" onClick={onTasks}>任务看板<ArrowUpRight size={14} aria-hidden="true" /></button>
      </div>
    </header>
    <InlineError text={error} />
    {tasks ? <div className="today-open-tasks"><TodayTaskGroups groups={groups} tags={tagsById} summary /></div> : !error && <Empty>正在读取任务…</Empty>}
  </section>;
}

/** 让摘要和浮窗共享任务分组、标签和累计用时。 */
function TodayTaskGroups({ groups, tags, summary }: TaskGroupsProps & { summary?: boolean }) {
  return groups.map(({ status, tasks }) => {
    const label = taskStatusLabels[status];
    const shown = summary ? tasks.slice(0, summaryTaskLimit) : tasks;
    const remaining = tasks.length - shown.length;
    return <div className={`today-task-column ${status}`} key={status}>
      <h3><i className={`status-dot ${status}`} aria-hidden="true" />{label}<small>{tasks.length}</small></h3>
      {shown.length > 0
        ? <ul aria-label={label}>{shown.map((task) => <OpenTaskCard key={task.id} task={task} tag={tags.get(task.tagId)} />)}</ul>
        : <p className="today-task-empty">暂无任务</p>}
      {remaining > 0 && <p className="today-task-extra">另有 {remaining} 项</p>}
    </div>;
  });
}

/** 在只读待办小卡上保留任务名称、标签和累计用时。 */
function OpenTaskCard({ task, tag }: { task: Task; tag?: Tag }) {
  return <li className="today-task-card" style={{ '--task-color': tag?.color } as CSSProperties}>
    <strong>{task.name}</strong>
    <div className="today-task-meta">
      <span className="today-task-tag"><i className="color-dot" style={{ background: tag?.color }} aria-hidden="true" />{tag?.name ?? '未分类'}</span>
      {task.totalSeconds > 0 && <span className="today-task-time" title="累计用时"><Clock3 size={11} aria-hidden="true" />{duration(task.totalSeconds)}</span>}
    </div>
  </li>;
}

/** 浮窗进入顶层，脱离卡片布局和页面滚动容器。 */
function TodayTaskPreview({ groups, tags }: TaskGroupsProps) {
  const previewId = useId();
  const triggerRef = useRef<HTMLButtonElement>(null);
  const panelRef = useRef<HTMLElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const total = groups.reduce((count, group) => count + group.tasks.length, 0);

  useEffect(() => {
    const trigger = triggerRef.current;
    const panel = panelRef.current;
    const close = closeRef.current;
    if (!trigger || !panel || !close) return;
    return connectTaskPreview(trigger, panel, close);
  }, []);

  return <>
    <button type="button" className="text-button today-task-preview-trigger" aria-label="预览全部待办" aria-controls={previewId} aria-expanded="false" ref={triggerRef}>
      <PanelsTopLeft size={15} aria-hidden="true" />预览
    </button>
    <section id={previewId} className="today-task-preview" popover="manual" aria-label="全部待办" ref={panelRef}>
      <header><h2>全部待办 <small>共 {total} 项</small></h2>
        <button type="button" className="icon-button" aria-label="关闭待办预览" ref={closeRef}><X size={16} aria-hidden="true" /></button>
      </header>
      <div className="today-task-preview-body" role="region" aria-label="待办列表" tabIndex={0}><TodayTaskGroups groups={groups} tags={tags} /></div>
    </section>
  </>;
}

/** 优先把浮窗放在图标左侧，空间不足时选图标上方或下方。 */
function placeTaskPreview(trigger: HTMLElement, panel: HTMLElement) {
  const edge = 12;
  const gap = 6;
  const width = document.documentElement.clientWidth;
  const height = document.documentElement.clientHeight;
  const anchor = trigger.getBoundingClientRect();
  panel.style.maxHeight = `${height - 2 * edge}px`;
  const panelWidth = panel.offsetWidth;
  if (anchor.left >= panelWidth + edge + gap) {
    panel.style.left = `${anchor.left - panelWidth - gap}px`;
    panel.style.top = `${Math.max(edge, Math.min(anchor.top, height - panel.offsetHeight - edge))}px`;
    return;
  }
  const above = anchor.top - gap - edge;
  const below = height - anchor.bottom - gap - edge;
  const openBelow = below >= panel.offsetHeight || below >= above;
  panel.style.maxHeight = `${openBelow ? below : above}px`;
  panel.style.left = `${Math.max(edge, Math.min(anchor.right - panelWidth, width - panelWidth - edge))}px`;
  panel.style.top = `${openBelow ? anchor.bottom + gap : anchor.top - panel.offsetHeight - gap}px`;
}

/** 管理悬停、点击固定和关闭，计时与监听随入口卸载。 */
function connectTaskPreview(trigger: HTMLButtonElement, panel: HTMLElement, close: HTMLButtonElement) {
  const events = new AbortController();
  const options = { signal: events.signal };
  let hoverTimer: number | undefined;
  let pinned = false;

  /** 使用浮窗自身的可见状态，关闭前按需送回键盘焦点。 */
  function setPreviewOpen(open: boolean, restoreFocus = false) {
    window.clearTimeout(hoverTimer);
    if (open === panel.matches(':popover-open')) return;
    if (open) {
      panel.showPopover();
      placeTaskPreview(trigger, panel);
    } else {
      pinned = false;
      panel.hidePopover();
      if (restoreFocus) trigger.focus({ preventScroll: true });
    }
    trigger.setAttribute('aria-expanded', String(open));
  }

  /** 允许指针短暂越过图标与浮窗间隙。 */
  function schedulePreviewClose() {
    window.clearTimeout(hoverTimer);
    if (pinned) return;
    hoverTimer = window.setTimeout(() => {
      if (!trigger.matches(':hover') && !panel.matches(':hover') && !panel.contains(document.activeElement)) setPreviewOpen(false);
    }, 190);
  }

  trigger.addEventListener('pointerenter', (event) => {
    if (event.pointerType === 'touch') return;
    window.clearTimeout(hoverTimer);
    if (!panel.matches(':popover-open')) hoverTimer = window.setTimeout(() => setPreviewOpen(true), 140);
  }, options);
  trigger.addEventListener('pointerleave', schedulePreviewClose, options);
  trigger.addEventListener('click', () => {
    if (pinned) setPreviewOpen(false);
    else { pinned = true; setPreviewOpen(true); }
  }, options);
  panel.addEventListener('pointerenter', () => window.clearTimeout(hoverTimer), options);
  panel.addEventListener('pointerleave', schedulePreviewClose, options);
  panel.addEventListener('focusout', schedulePreviewClose, options);
  close.addEventListener('click', () => setPreviewOpen(false, true), options);
  document.addEventListener('pointerdown', (event) => {
    if (event.target instanceof Node && !trigger.contains(event.target) && !panel.contains(event.target)) setPreviewOpen(false);
  }, options);
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape' && panel.matches(':popover-open')) setPreviewOpen(false, panel.contains(document.activeElement));
  }, options);
  document.addEventListener('scroll', (event) => {
    if (panel.matches(':popover-open') && event.target instanceof Node && !panel.contains(event.target)) setPreviewOpen(false);
  }, { ...options, capture: true, passive: true });
  window.addEventListener('resize', () => setPreviewOpen(false), options);

  return () => { events.abort(); window.clearTimeout(hoverTimer); };
}
