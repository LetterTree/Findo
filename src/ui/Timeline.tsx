// 时间流水查询、手动补录与历史编辑，固定补标沿用原区间端点。
import { useEffect, useId, useState } from 'react';
import { ArrowRight, ChevronLeft, ChevronRight, Clock3, Plus, Scissors, Trash2 } from 'lucide-react';
import { call } from '../application/client';
import { allocationIssue } from '../domain/allocation';
import { AllocationEditor, editsFromEntry, emptyEdits } from './AllocationEditor';
import { clockAt, dateKey, duration, Empty, InlineError, Modal, PageHeading, useAction, useResource } from './shared';
import type { Edits, Entry, EntryDetail, EntrySource, MarkStatus, Tag, Task } from './types';

const pageSize = 50;
type Cursor = { beforeStartedAt: number; beforeId: string };

/** 分页呈现流水并提供单记录操作。 */
export function Timeline({ taskFilter, quickBackfill, onQuickBackfillOpened }: { taskFilter?: string; quickBackfill: boolean; onQuickBackfillOpened: () => void }) {
  const [taskId, setTaskId] = useState(taskFilter ?? '');
  const [tagId, setTagId] = useState('');
  const [source, setSource] = useState<EntrySource | ''>('');
  const [date, setDate] = useState('');
  const [markStatus, setMarkStatus] = useState<MarkStatus | ''>('');
  const [cursors, setCursors] = useState<Cursor[]>([]);
  const [editor, setEditor] = useState<string>();
  const options = useResource(() => Promise.all([call<Task[]>('task_list'), call<Tag[]>('tag_list')]), 'timeline-options');
  const cursor = cursors.at(-1);
  const start = date ? new Date(`${date}T00:00:00`) : undefined;
  const end = start && new Date(start.getFullYear(), start.getMonth(), start.getDate() + 1);
  const records = useResource(() => call<Entry[]>('time_entry_list', { input: {
    limit: pageSize + 1,
    ...cursor,
    taskId: taskId || undefined,
    tagId: tagId || undefined,
    markStatus: markStatus || undefined,
    source: source || undefined,
    startAt: start && start.getTime() / 1000,
    endAt: end && end.getTime() / 1000,
  } }), `${taskId}:${tagId}:${markStatus}:${source}:${date}:${cursor?.beforeId ?? ''}`);
  const tasks = options.value?.[0] ?? [];
  const tags = options.value?.[1] ?? [];
  const rows = records.value?.slice(0, pageSize) ?? [];
  const lastRow = rows.at(-1);
  const hasMore = (records.value?.length ?? 0) > pageSize;
  useEffect(() => {
    if (!quickBackfill) return;
    setEditor('new');
    onQuickBackfillOpened();
  }, [quickBackfill, onQuickBackfillOpened]);
  return <>
    <PageHeading title="时间流水" description="浏览、调整和补录已记录的时间区间。" action={<button className="button primary" onClick={() => setEditor('new')}><Plus size={17} />手动补录</button>} />
    <div className="filter-bar">
      <input type="date" aria-label="按日期筛选" value={date} onChange={(event) => { setDate(event.target.value); setCursors([]); }} />
      <select aria-label="按任务筛选" value={taskId} onChange={(event) => { setTaskId(event.target.value); setCursors([]); }}><option value="">全部任务</option>{tasks.map((task) => <option key={task.id} value={task.id}>{task.name}</option>)}</select>
      <select aria-label="按标签筛选" value={tagId} onChange={(event) => { setTagId(event.target.value); setCursors([]); }}><option value="">全部标签</option>{tags.map((tag) => <option key={tag.id} value={tag.id}>{tag.name}</option>)}</select>
      <select aria-label="按来源筛选" value={source} onChange={(event) => { setSource(event.target.value as EntrySource | ''); setCursors([]); }}><option value="">全部来源</option><option value="dynamic_confirmation">动态计时</option><option value="manual_backfill">手动补录</option></select>
      <select aria-label="按标记状态筛选" value={markStatus} onChange={(event) => { setMarkStatus(event.target.value as MarkStatus | ''); setCursors([]); }}><option value="">全部状态</option><option value="confirmed">已确认</option><option value="undefined">待补标</option></select>
    </div>
    <InlineError text={records.error || options.error} />
    <section className="surface timeline-list">
      <div className="timeline-header"><span>时间区间</span><span>时间归属</span><span>时长</span><span>操作</span></div>
      {records.value?.length === 0 && <Empty>当前筛选下暂无记录</Empty>}
      {!records.value && !records.error && <p className="loading-text">正在读取流水…</p>}
      {rows.map((entry) => <TimelineRow key={entry.id} entry={entry} tasks={tasks} onOpen={() => setEditor(entry.id)} />)}
      {(cursors.length > 0 || hasMore) && <div className="timeline-pagination">
        <button className="button small" disabled={cursors.length === 0} onClick={() => setCursors(cursors.slice(0, -1))}><ChevronLeft size={15} />上一页</button>
        <button className="button small" disabled={!hasMore || !lastRow} onClick={() => lastRow && setCursors([...cursors, { beforeStartedAt: lastRow.startedAt, beforeId: lastRow.id }])}>下一页<ChevronRight size={15} /></button>
      </div>}
    </section>
    {editor && <EntryModal key={editor} id={editor === 'new' ? undefined : editor} choices={options.value ?? [[], []]} onClose={() => setEditor(undefined)} onUpdated={() => { setEditor(undefined); records.refresh(); options.refresh(); }} />}
  </>;
}

/** 显示一条流水的来源、起止时刻和时间归属。 */
function TimelineRow({ entry, tasks, onOpen }: { entry: Entry; tasks: Task[]; onOpen: () => void }) {
  const needsBackfill = entry.markStatus === 'undefined';
  return <div className="timeline-row">
    <div><strong>{clockAt(entry.startedAt)} <ArrowRight size={13} /> {clockAt(entry.endedAt)}</strong><small>{dateKey(new Date(entry.startedAt * 1000))} · {entry.source === 'manual_backfill' ? '手动补录' : '动态计时'}</small></div>
    <div className="timeline-chips">
      {entry.allocations.map((row) => <TimelineChip key={row.taskId} name={tasks.find((task) => task.id === row.taskId)?.name ?? '历史任务'} note={row.note} />)}
      {entry.restSeconds > 0 && <TimelineChip name="休息" note={entry.restNote} variant="mint" />}
      {(needsBackfill || (entry.unallocatedSeconds ?? 0) > 0) && <span className="tag-chip neutral">未分配</span>}
    </div>
    <div className="timeline-duration"><Clock3 size={14} />{duration(entry.endedAt - entry.startedAt)}</div>
    <button className="text-button" onClick={onOpen}>{needsBackfill ? '补标' : '编辑'} <ArrowRight size={14} /></button>
  </div>;
}

/** 在有备注的标签上提供鼠标和键盘共用的备注提示。 */
function TimelineChip({ name, note, variant = '' }: { name: string; note: string | null; variant?: string }) {
  const noteId = useId();
  if (!note?.trim()) return <span className={`tag-chip ${variant}`}>{name}</span>;
  return <span className={`tag-chip timeline-note ${variant}`} tabIndex={0} title={note} aria-label={`${name}，备注：${note}`} aria-describedby={noteId}>
    {name}<span className="timeline-note-popover" id={noteId} role="tooltip">{note}</span>
  </span>;
}

/** 将本地日期时间投影到分钟输入，原始端点由提交逻辑保留。 */
function localInput(seconds: number): string {
  const time = new Date(seconds * 1000);
  return `${dateKey(time)}T${String(time.getHours()).padStart(2, '0')}:${String(time.getMinutes()).padStart(2, '0')}`;
}

/** 保留用户没有改动的已有端点。 */
function entryEndpoint(input: string, previous?: number): number {
  return previous != null && input === localInput(previous) ? previous : Math.floor(Date.parse(input) / 1000);
}

interface EntryModalProps { id?: string; choices: [Task[], Tag[]]; onClose: () => void; onUpdated: () => void }

/** 读取原记录并选择新增、编辑、补标表单。 */
function EntryModal(props: EntryModalProps) {
  const detail = useResource(() => props.id ? call<EntryDetail>('time_entry_get', { id: props.id }) : Promise.resolve(null), props.id ?? 'new');
  if (props.id && !detail.value) return <Modal title="读取流水" onClose={props.onClose}><div className="dialog-form"><InlineError text={detail.error} />{!detail.error && '正在读取…'}</div></Modal>;
  return <EntryForm {...props} detail={detail.value ?? undefined} />;
}

/** 构建流水编辑输入，破坏性操作需要明确确认。 */
function EntryForm({ id, choices, onClose, onUpdated, detail }: EntryModalProps & { detail?: EntryDetail }) {
  const now = Math.floor(Date.now() / 1000);
  const [edits, setEdits] = useState<Edits>(() => detail ? editsFromEntry(detail) : emptyEdits);
  const [start, setStart] = useState(() => localInput(detail?.entry.startedAt ?? now - 1800));
  const [end, setEnd] = useState(() => localInput(detail?.entry.endedAt ?? now));
  const [deleteConfirm, setDeleteConfirm] = useState(false);
  const [splitValue, setSplitValue] = useState<string>();
  const action = useAction();
  const fixed = detail?.entry.markStatus === 'undefined';
  const startedAt = entryEndpoint(start, detail?.entry.startedAt);
  const endedAt = entryEndpoint(end, detail?.entry.endedAt);
  const totalSeconds = endedAt > startedAt ? endedAt - startedAt : 0;
  const canSubmit = !allocationIssue(totalSeconds, edits.segments.length, edits.boundariesSeconds);
  const firstSplitAt = Math.floor(startedAt / 60) * 60 + 60;
  const title = !id ? '手动补录' : fixed ? '补标未分配时间' : '编辑时间记录';

  /** 保存分配，固定补标保留宿主原端点。 */
  async function save() {
    if (!canSubmit) return;
    const input = { ...edits, ...(fixed ? {} : { startedAt, endedAt }), expectedMarkStatus: detail?.entry.markStatus };
    await call(id ? 'time_entry_update' : 'time_entry_create_manual', id ? { id, input } : { input });
    onUpdated();
  }
  return <Modal title={title} onClose={onClose}><form className="dialog-form timeline-form" onSubmit={(event) => void action.run(save, event)}>
    <div className="form-grid"><label className="form-label">开始时间<input type="datetime-local" value={start} required readOnly={fixed} onChange={(event) => setStart(event.target.value)} /></label><label className="form-label">结束时间<input type="datetime-local" value={end} required readOnly={fixed} onChange={(event) => setEnd(event.target.value)} /></label></div>
    <AllocationEditor edits={edits} totalSeconds={totalSeconds} tasks={choices[0]} tags={choices[1]} onChange={setEdits} disabled={action.busy} />
    <InlineError text={action.error} />
    {deleteConfirm && <div className="danger-confirm"><p>确定删除这条时间记录吗？</p><button type="button" className="button danger" onClick={() => void action.run(async () => { await call('time_entry_delete', { id }); onUpdated(); })} disabled={action.busy}>确认删除</button><button type="button" className="button" onClick={() => setDeleteConfirm(false)}>返回</button></div>}
    {splitValue !== undefined && <div className="split-entry"><label className="form-label">拆分时刻<input type="datetime-local" value={splitValue} onChange={(event) => setSplitValue(event.target.value)} /></label><button type="button" className="button" disabled={action.busy || !(Date.parse(splitValue) / 1000 > startedAt && Date.parse(splitValue) / 1000 < endedAt)} onClick={() => void action.run(async () => { await call('time_entry_split', { id, splitAt: Math.floor(Date.parse(splitValue) / 1000) }); onUpdated(); })}>确认拆分</button></div>}
    <footer className="dialog-actions">{id && <span className="spacer-actions"><button type="button" className="icon-button danger" aria-label="删除记录" onClick={() => setDeleteConfirm(!deleteConfirm)}><Trash2 size={17} /></button>{!fixed && <button type="button" className="icon-button" aria-label="拆分记录" disabled={!(firstSplitAt < endedAt)} onClick={() => setSplitValue(splitValue === undefined ? localInput(Math.max(firstSplitAt, Math.floor((startedAt + endedAt) / 120) * 60)) : undefined)}><Scissors size={17} /></button>}</span>}<button type="button" className="button" onClick={onClose}>取消</button><button className="button primary" disabled={action.busy || !canSubmit} type="submit">{fixed ? '保存补标' : '保存记录'}</button></footer>
  </form></Modal>;
}
