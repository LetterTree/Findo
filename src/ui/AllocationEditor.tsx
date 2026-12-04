// 确认和历史编辑共用的分配表单，负责草稿变更及指针、键盘交互。
import { useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from 'react';
import { Check, CirclePlus, Coffee, GripVertical, Plus, RotateCcw, Search, X } from 'lucide-react';
import { allocationIssue, allocationIssueText, allocationRailEnd, boundariesFromDurations, boundaryRange, evenBoundaries, moveBoundary, roundedMinutes, secondsPerMinute, segmentDurations } from '../domain/allocation';
import { duration, TaskStatusMark } from './shared';
import type { Edits, EntryDetail, Segment, Tag, Task, TaskRef } from './types';

export const emptyEdits: Edits = { newTasks: [], segments: [], boundariesSeconds: [], completeTasks: [] };
const fallbackTagColor = '#8269d4';
const segmentColors = ['#8b6bdf', '#4b9a92', '#cd8c56', '#778ecc', '#cc719b', '#968b54'];
const recentTaskLimit = 8;

/** 为任务引用生成列表与完成状态共用的标识。 */
function taskKey(task: TaskRef): string {
  return task.kind === 'existing' ? `task:${task.taskId}` : `draft:${task.clientKey}`;
}

/** 为段生成稳定标识，并保留草稿中唯一的休息、未分配槽位。 */
function segmentKey(segment: Segment): string {
  return segment.kind === 'task' ? taskKey(segment.task) : segment.kind;
}

/** 历史流水有预填时沿用原顺序，正式记录按任务、休息、未分配恢复。 */
export function editsFromEntry({ entry, draft }: EntryDetail): Edits {
  if (draft) return draft;
  const segments: Segment[] = entry.allocations.map((row) => ({
    kind: 'task', task: { kind: 'existing', taskId: row.taskId }, note: row.note ?? undefined,
  }));
  const durations = entry.allocations.map((row) => row.durationSeconds);
  if (entry.restSeconds > 0) {
    segments.push({ kind: 'rest', note: entry.restNote ?? undefined });
    durations.push(entry.restSeconds);
  }
  if ((entry.unallocatedSeconds ?? 0) > 0 && segments.length > 0) {
    segments.push({ kind: 'unallocated' });
    durations.push(entry.unallocatedSeconds ?? 0);
  }
  return { ...emptyEdits, segments, boundariesSeconds: boundariesFromDurations(durations), note: entry.note ?? undefined };
}

interface AllocationEditorProps {
  edits: Edits;
  totalSeconds: number;
  tasks: Task[];
  tags: Tag[];
  onChange: (edits: Edits) => void;
  disabled?: boolean;
}

/** 获取当前分段的用户名称和显示颜色。 */
function describeSegment(segment: Segment, position: number, edits: Edits, tasks: Task[], tags: Tag[]) {
  if (segment.kind === 'rest') return { name: '休息', color: '#469888' };
  if (segment.kind === 'unallocated') return { name: '未分配', color: '#a6a2b3' };
  const reference = segment.task;
  const task = reference.kind === 'existing'
    ? tasks.find((row) => row.id === reference.taskId)
    : edits.newTasks.find((row) => row.clientKey === reference.clientKey);
  const selectedTagId = reference.kind === 'existing' ? edits.taskTags?.find((row) => row.taskId === reference.taskId)?.tagId : undefined;
  return { name: task?.name ?? '历史任务', color: tags.find((tag) => tag.id === (selectedTagId ?? task?.tagId))?.color || segmentColors[position % segmentColors.length] || fallbackTagColor };
}

/** 在实际业务视图中编辑任务、分段、备注与完成意图。 */
export function AllocationEditor({ edits, totalSeconds, tasks, tags, onChange, disabled }: AllocationEditorProps) {
  const [query, setQuery] = useState('');
  const [newTaskName, setNewTaskName] = useState('');
  const [newTagId, setNewTagId] = useState('');
  const [creating, setCreating] = useState(false);
  const [undo, setUndo] = useState<Edits>();
  const activeTags = tags.filter((tag) => tag.archivedAt == null);
  const segments = edits.segments.length ? edits.segments : [{ kind: 'unallocated' } as const];
  const maxSegments = roundedMinutes(totalSeconds);
  const canAdd = edits.segments.length < maxSegments;
  const issue = allocationIssue(totalSeconds, edits.segments.length, edits.boundariesSeconds);
  const timelineSeconds = Math.max(totalSeconds, ...edits.boundariesSeconds, 0);
  const durations = segmentDurations(timelineSeconds, edits.boundariesSeconds);
  // 最近确认用过的任务优先，未使用的任务沿用看板原有顺序。
  const searchText = query.trim().toLocaleLowerCase();
  const options = tasks.filter((task) => task.status !== 'archived' && task.name.toLocaleLowerCase().includes(searchText))
    .sort((left, right) => (right.latestEntryAt ?? Number.MIN_SAFE_INTEGER) - (left.latestEntryAt ?? Number.MIN_SAFE_INTEGER))
    .slice(0, recentTaskLimit);

  /** 更新草稿，并给结构编辑和拖动保留一步撤销。 */
  function apply(next: Edits, canUndo = false) {
    if (canUndo) setUndo(edits);
    onChange(next);
  }

  /** 额外分段采用均分，便于在初始位置微调。 */
  function append(segment: Segment, updated: Edits = edits) {
    if (!canAdd) return;
    const nextSegments = [...updated.segments, segment];
    apply({ ...updated, segments: nextSegments, boundariesSeconds: evenBoundaries(totalSeconds, nextSegments.length) }, true);
  }

  /** 移除段释放选择名额，原时长并入未分配段或相邻段。 */
  function remove(index: number) {
    const removed = edits.segments[index];
    if (!removed) return;
    const nextSegments = edits.segments.slice();
    const nextDurations = durations.slice();
    if (nextSegments.length > 1) {
      const unallocated = nextSegments.findIndex((row, position) => row.kind === 'unallocated' && position !== index);
      const recipient = unallocated >= 0 ? unallocated : index > 0 ? index - 1 : 1;
      nextDurations[recipient] += nextDurations[index];
    }
    nextSegments.splice(index, 1);
    nextDurations.splice(index, 1);
    const removedTask = removed.kind === 'task' ? taskKey(removed.task) : '';
    const newTasks = removed.kind === 'task' && removed.task.kind === 'draft'
      ? edits.newTasks.filter((task) => `draft:${task.clientKey}` !== removedTask) : edits.newTasks;
    const completeTasks = edits.completeTasks.filter((task) => taskKey(task) !== removedTask);
    const taskTags = removed.kind === 'task' && removed.task.kind === 'existing'
      ? edits.taskTags?.filter((task) => `task:${task.taskId}` !== removedTask) : edits.taskTags;
    apply({ ...edits, newTasks, segments: nextSegments, completeTasks, taskTags, boundariesSeconds: boundariesFromDurations(nextDurations) }, true);
  }

  /** 从候选选择或取消选择一个已有任务。 */
  function toggleTask(taskId: string) {
    const index = edits.segments.findIndex((segment) => segmentKey(segment) === `task:${taskId}`);
    if (index >= 0) { remove(index); return; }
    append({ kind: 'task', task: { kind: 'existing', taskId } });
  }

  /** 新任务保持为草稿引用，提交时由宿主一次保存。 */
  function createTask() {
    const name = newTaskName.trim();
    const tagId = newTagId || activeTags[0]?.id;
    if (!canAdd || !name || !tagId) return;
    const clientKey = crypto.randomUUID();
    append({ kind: 'task', task: { kind: 'draft', clientKey } }, { ...edits, newTasks: [...edits.newTasks, { clientKey, name, tagId }] });
    setCreating(false);
    setNewTaskName('');
  }

  /** 单独改变任务完成意图，不影响时长。 */
  function toggleComplete(task: TaskRef) {
    const key = taskKey(task);
    const found = edits.completeTasks.some((candidate) => taskKey(candidate) === key);
    apply({ ...edits, completeTasks: found ? edits.completeTasks.filter((candidate) => taskKey(candidate) !== key) : [...edits.completeTasks, task] });
  }

  /** 标签先写入草稿，正式确认或补标时与时间分配一起保存。 */
  function selectTag(task: Task, tagId: string) {
    const taskTags = (edits.taskTags ?? []).filter((item) => item.taskId !== task.id);
    if (tagId !== task.tagId) taskTags.push({ taskId: task.id, tagId });
    apply({ ...edits, taskTags });
  }

  return <fieldset className="allocation-editor" disabled={disabled}>
    <section className="editor-step">
      <header className="editor-step-heading"><div><h2>选择任务</h2><p>{maxSegments > 0 ? `已选 ${edits.segments.length} 项 · 最多 ${maxSegments} 项（含休息和留出的未分配）` : allocationIssueText('empty', totalSeconds)}</p></div>
        <button type="button" className="button small" disabled={!canAdd && !creating} onClick={() => setCreating((previous) => !previous)}><Plus size={15} />新建任务</button>
      </header>
      {creating && <div className="inline-create">
        <input autoFocus maxLength={160} aria-label="新任务名称" placeholder="任务名称" value={newTaskName} onChange={(event) => setNewTaskName(event.target.value)} onKeyDown={(event) => { if (event.key === 'Enter') { event.preventDefault(); createTask(); } }} />
        <select aria-label="新任务标签" value={newTagId || activeTags[0]?.id || ''} onChange={(event) => setNewTagId(event.target.value)}>
          {activeTags.map((tag) => <option value={tag.id} key={tag.id}>{tag.name}</option>)}
        </select>
        <button type="button" className="button primary small" disabled={!canAdd || !newTaskName.trim() || !activeTags.length} onClick={createTask}>添加</button>
      </div>}
      <label className="search-box"><Search size={17} /><input aria-label="搜索已有任务" placeholder="搜索已有任务" value={query} onChange={(event) => setQuery(event.target.value)} /></label>
      <div className="picker-options">
        {options.map((task) => {
          const selected = edits.segments.some((segment) => segmentKey(segment) === `task:${task.id}`);
          const selectedTag = edits.taskTags?.find((item) => item.taskId === task.id)?.tagId ?? task.tagId;
          const color = tags.find((tag) => tag.id === selectedTag)?.color || fallbackTagColor;
          return <button className={`task-option${selected ? ' selected' : ''}`} type="button" aria-pressed={selected} key={task.id} disabled={!selected && !canAdd} onClick={() => toggleTask(task.id)}>
            <span className="color-dot" style={{ backgroundColor: color }} aria-hidden="true" /><span className="task-option-name">{task.name}</span>{selected ? <Check size={13} aria-hidden="true" /> : <Plus size={13} aria-hidden="true" />}
          </button>;
        })}
        {options.length === 0 && <span className="muted">{query ? '未找到匹配任务' : '还没有可选任务'}</span>}
      </div>
    </section>
    <section className="editor-step">
      <header className="editor-step-heading"><div><h2>分配时间</h2><p>拖动分隔线，调整各段时长。</p></div>
        {undo && <button type="button" className="text-button" onClick={() => { onChange(undo); setUndo(undefined); }}><RotateCcw size={14} />撤销</button>}
      </header>
      {issue === 'too-many' && <p className="inline-error" role="alert">{allocationIssueText(issue, totalSeconds)}</p>}
      {issue === 'invalid-boundaries' && <div className="inline-error" role="alert">{allocationIssueText(issue, totalSeconds)}<button type="button" className="text-button" onClick={() => apply({ ...edits, boundariesSeconds: evenBoundaries(totalSeconds, edits.segments.length) }, true)}>重新分配</button></div>}
      <AllocationBar
        segments={segments.map((segment, index) => ({ ...describeSegment(segment, index, edits, tasks, tags), kind: segment.kind }))}
        boundaries={edits.boundariesSeconds} totalSeconds={totalSeconds} disabled={disabled}
        onChange={(boundariesSeconds) => apply({ ...edits, boundariesSeconds }, true)}
      />
      <div className="segment-rows">
        {edits.segments.map((segment, index) => {
          const info = describeSegment(segment, index, edits, tasks, tags);
          const reference = segment.kind === 'task' ? segment.task : undefined;
          const task = reference?.kind === 'existing' ? tasks.find((row) => row.id === reference.taskId) : undefined;
          const selectedTag = task && (edits.taskTags?.find((item) => item.taskId === task.id)?.tagId ?? task.tagId);
          return <div className={`segment-row${segment.kind === 'rest' ? ' rest-row' : ''}`} key={segmentKey(segment)}>
            <div className="segment-name">{segment.kind === 'rest' ? <Coffee size={14} aria-hidden="true" /> : <span className="color-dot" style={{ backgroundColor: info.color }} />}<span>{info.name}</span></div>
            <span className="segment-duration">{duration(durations[index] ?? 0)}</span>
            {task && selectedTag && <select className="segment-tag" aria-label={`${info.name}标签`} value={selectedTag} onChange={(event) => selectTag(task, event.target.value)}>
              {tags.filter((tag) => tag.archivedAt == null || tag.id === selectedTag).map((tag) => <option key={tag.id} value={tag.id}>{tag.name}</option>)}
            </select>}
            {segment.kind !== 'unallocated' && <input className="segment-note" aria-label={`${info.name}备注`} placeholder="备注（可选）" value={segment.note ?? ''} onChange={(event) => {
              const nextSegments = edits.segments.map((row, rowIndex) => rowIndex === index ? { ...row, note: event.target.value } : row);
              apply({ ...edits, segments: nextSegments });
            }} />}
            {segment.kind === 'task' && (task?.status === 'completed'
              ? <span className="inline-check"><TaskStatusMark status={task.status} /></span>
              : <label className="inline-check"><input type="checkbox" aria-label={`${info.name}标记完成`} checked={edits.completeTasks.some((task) => taskKey(task) === taskKey(segment.task))} onChange={() => toggleComplete(segment.task)} />标记完成</label>)}
            <button type="button" className="icon-button remove-segment" aria-label={`移除${info.name}`} onClick={() => remove(index)}><X size={15} /></button>
          </div>;
        })}
      </div>
      <div className="segment-actions">
        {!edits.segments.some((segment) => segment.kind === 'rest') && <button type="button" className="button small" data-testid="add-rest" disabled={!canAdd} onClick={() => append({ kind: 'rest' })}><Coffee size={15} />添加休息</button>}
        {edits.segments.length > 0 && !edits.segments.some((segment) => segment.kind === 'unallocated') && <button type="button" className="button small" disabled={!canAdd} onClick={() => append({ kind: 'unallocated' })}><CirclePlus size={15} />留出未分配</button>}
      </div>
    </section>
    <label className="form-label">整段备注 <span className="muted">（可选）</span><textarea rows={2} placeholder="有什么需要记下来的？" value={edits.note ?? ''} onChange={(event) => apply({ ...edits, note: event.target.value })} /></label>
  </fieldset>;
}

interface AllocationBarProps {
  segments: { name: string; color: string; kind: Segment['kind'] }[];
  boundaries: number[];
  totalSeconds: number;
  disabled?: boolean;
  onChange: (boundaries: number[]) => void;
}

/** 将指针位移换算为内部边界；保存动作只在手势完成时触发。 */
function AllocationBar({ segments, boundaries, totalSeconds, disabled, onChange }: AllocationBarProps) {
  const track = useRef<HTMLDivElement>(null);
  const gesture = useRef<{ index: number; anchor: number; secondsPerPixel: number; initial: number[]; result: number[] } | undefined>(undefined);
  const [preview, setPreview] = useState<number[]>();
  const [dragIndex, setDragIndex] = useState(-1);
  const visible = preview ?? boundaries;
  const railEnd = allocationRailEnd(totalSeconds, visible);
  const sliceWidths = segmentDurations(railEnd, visible);
  const durations = segmentDurations(totalSeconds, visible);

  /** 采样初始轨道比例，防止时间更新改变同次手势换算。 */
  function begin(index: number, event: PointerEvent<HTMLButtonElement>) {
    if (disabled || event.button !== 0 || !track.current) return;
    const width = track.current.getBoundingClientRect().width;
    if (width <= 0) return;
    const initial = boundaries.slice();
    gesture.current = { index, anchor: event.clientX, secondsPerPixel: railEnd / width, initial, result: initial };
    setDragIndex(index);
    event.currentTarget.setPointerCapture(event.pointerId);
  }

  /** 只更新分配条预览，业务草稿等到手势释放。 */
  function move(event: PointerEvent<HTMLButtonElement>) {
    const active = gesture.current;
    if (!active) return;
    const candidate = active.initial[active.index] + (event.clientX - active.anchor) * active.secondsPerPixel;
    active.result = moveBoundary(active.initial, active.index, candidate, totalSeconds);
    setPreview(active.result);
  }

  /** 完成或撤销当前手势。 */
  function finish(commit: boolean) {
    const active = gesture.current;
    gesture.current = undefined;
    if (commit && active && active.result[active.index] !== active.initial[active.index]) onChange(active.result);
    setDragIndex(-1);
    setPreview(undefined);
  }

  /** 用键盘移动同一边界，Home/End 跳至最近的可用刻度。 */
  function keyMove(index: number, event: KeyboardEvent<HTMLButtonElement>) {
    if (event.key === 'Escape' && gesture.current) { finish(false); return; }
    if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
    event.preventDefault();
    const boundary = boundaries[index];
    const candidate = event.key === 'Home' ? 0 : event.key === 'End' ? totalSeconds
      : event.key === 'ArrowLeft' ? (roundedMinutes(boundary) - 1) * secondsPerMinute
      : (Math.floor(boundary / secondsPerMinute) + 1) * secondsPerMinute;
    const next = moveBoundary(boundaries, index, candidate, totalSeconds);
    if (next[index] !== boundary) onChange(next);
  }

  return <div className="allocation-rail" ref={track}>
    <div className="allocation-track">
      {segments.map((segment, index) => <div className={`allocation-slice${segment.kind === 'rest' ? ' rest-slice' : ''}`} data-kind={segment.kind} key={`${segment.name}:${index}`} style={{ '--segment-color': segment.color, width: `${(sliceWidths[index] ?? 0) * 100 / railEnd}%` } as CSSProperties} title={`${segment.name} · ${duration(durations[index] ?? 0)}`}>
        <span>{segment.name}</span>
      </div>)}
    </div>
    {visible.map((boundary, index) => {
      const range = boundaryRange(visible, index, totalSeconds);
      const currentMinute = roundedMinutes(boundary);
      const lowerMinute = range ? Math.min(currentMinute, roundedMinutes(range.lower)) : currentMinute;
      const upperMinute = range ? Math.max(currentMinute, roundedMinutes(range.upper)) : currentMinute;
      return <button key={index} type="button" role="separator" aria-orientation="vertical" aria-valuemin={lowerMinute} aria-valuemax={upperMinute} aria-valuenow={currentMinute} aria-valuetext={duration(boundary)} aria-label={`调整${segments[index]?.name}与${segments[index + 1]?.name}的分界`} data-testid={`allocation-handle-${index}`} className={`allocation-handle${index === dragIndex ? ' dragging' : ''}`} disabled={disabled || !range || (range.lower === range.upper && boundary === range.lower && index !== dragIndex)}
        style={{ left: `${boundary * 100 / railEnd}%` }} onPointerDown={(event) => begin(index, event)} onPointerMove={move} onPointerUp={() => finish(true)} onPointerCancel={() => finish(false)} onLostPointerCapture={() => { if (gesture.current) finish(false); }} onKeyDown={(event) => keyMove(index, event)}><GripVertical size={15} /></button>;
    })}
  </div>;
}
