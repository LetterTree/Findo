// 任务看板、任务编辑和标签管理。保存通过宿主命令，列表按任务状态分栏。
import { useLayoutEffect, useRef, useState } from 'react';
import { Archive, Clock3, Plus, Search, Tag as TagIcon } from 'lucide-react';
import { call } from '../application/client';
import { duration, Empty, InlineError, Modal, PageHeading, taskStatusLabels, useAction, useResource } from './shared';
import type { Tag, Task, TaskStatus } from './types';

const columns: TaskStatus[] = ['not_started', 'in_progress', 'completed'];

/** 优先把剩余列宽分给每列任务最多的状态，减少看板的整体高度。 */
function boardColumnSpans(counts: number[], slots: number) {
  const spans = counts.map(() => 1);
  if (slots < counts.length) return spans;
  for (let remaining = slots - spans.length; remaining > 0; remaining--) {
    const target = counts.reduce((best, count, index) =>
      count / spans[index] > counts[best] / spans[best] ? index : best, 0);
    if (counts[target] <= spans[target]) break;
    spans[target]++;
  }
  return spans;
}

/** 按状态呈现任务，并提供快速编辑和历史耗时入口。 */
export function Tasks({ onTimeline }: { onTimeline: (id: string) => void }) {
  const data = useResource(() => Promise.all([call<Task[]>('task_list'), call<Tag[]>('tag_list')]), 'tasks-board');
  const [search, setSearch] = useState('');
  const [tagId, setTagId] = useState('');
  const [archived, showArchived] = useState(false);
  const [editor, setEditor] = useState<Task | 'new' | null>(null);
  const [showTags, setShowTags] = useState(false);
  const boardRef = useRef<HTMLDivElement>(null);
  const [slots, setSlots] = useState(3);
  // 每列预留约 200 像素，最小主窗可容纳四列，任务变化时重新分配列宽。
  useLayoutEffect(() => {
    const board = boardRef.current;
    if (!board) return;
    function measure() {
      setSlots(Math.max(1, Math.min(6, Math.floor((board!.clientWidth + 8) / 200))));
    }
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(board);
    return () => observer.disconnect();
  }, []);
  const action = useAction();
  const tags = data.value?.[1] ?? [];
  const tasks = (data.value?.[0] ?? []).filter((task) => (!tagId || task.tagId === tagId) && task.name.toLocaleLowerCase().includes(search.trim().toLocaleLowerCase()));
  const visibleColumns: TaskStatus[] = archived ? ['archived'] : columns;
  const groups = visibleColumns.map((status) => ({ status, rows: tasks.filter((task) => task.status === status) }));
  const stacked = slots < groups.length;
  const spans = boardColumnSpans(groups.map(({ rows }) => rows.length), slots);
  const boardColumns = stacked ? 1 : spans.reduce((sum, span) => sum + span, 0);
  /** 保存任务状态并重读受影响的列表。 */
  function setStatus(task: Task, status: TaskStatus) {
    void action.run(async () => { await call('task_set_status', { id: task.id, status }); data.refresh(); });
  }
  return <>
    <PageHeading title="任务看板" description="管理任务、进度与累计耗时。" action={<div className="button-group"><button className="button" onClick={() => setShowTags(true)}><TagIcon size={16} />标签</button><button className="button primary" data-testid="new-task" onClick={() => setEditor('new')}><Plus size={17} />新建任务</button></div>} />
    <div className="filter-bar"><label className="search-box"><Search size={16} /><input aria-label="搜索任务" placeholder="搜索任务" value={search} onChange={(event) => setSearch(event.target.value)} /></label>
      <select aria-label="按标签筛选" value={tagId} onChange={(event) => setTagId(event.target.value)}><option value="">全部标签</option>{tags.map((tag) => <option value={tag.id} key={tag.id}>{tag.name}</option>)}</select>
      <button className={`button${archived ? ' selected' : ''}`} aria-pressed={archived} onClick={() => showArchived(!archived)}><Archive size={16} />已归档</button>
    </div>
    <InlineError text={data.error || action.error} />
    <div ref={boardRef} className="board" style={{ '--column-count': boardColumns } as React.CSSProperties}>
      {groups.map(({ status, rows }, index) => {
        const span = spans[index];
        return <section key={status} className="board-column" data-status={status} style={{ '--group-columns': stacked ? 1 : span } as React.CSSProperties}><header><span className={`status-dot ${status}`} aria-hidden="true" /><h2>{taskStatusLabels[status]}</h2><small>{rows.length}</small></header>
          {!rows.length && <Empty>这里还没有任务</Empty>}
          <div className="board-cards">{rows.map((task) => {
            const tag = tags.find((row) => row.id === task.tagId);
            // 标签和可编辑标题同排，备注留在页脚上方，让操作始终贴底。
            return <article className="task-card" key={task.id} style={{ '--task-color': tag?.color } as React.CSSProperties}>
              <div className="task-card-top"><span className="tag-chip" title={tag?.name ?? '未分类'}><i className="color-dot" style={{ backgroundColor: tag?.color }} aria-hidden="true" /><span>{tag?.name ?? '未分类'}</span></span><button className="task-title" title="编辑任务" onClick={() => setEditor(task)}>{task.name}</button></div>
              {task.note && <p title={task.note}>{task.note}</p>}
              <footer><button className="text-button task-time" title="查看累计用时流水" onClick={() => onTimeline(task.id)}><Clock3 size={12} aria-hidden="true" />{duration(task.totalSeconds)}</button>
                {status !== 'completed' && status !== 'archived' && <button className="task-done" title="完成任务" aria-label={`完成${task.name}`} disabled={action.busy} onClick={() => setStatus(task, 'completed')}>Done</button>}
              </footer>
            </article>;
          })}</div>
        </section>;
      })}
    </div>
    {editor && <TaskModal key={editor === 'new' ? 'new' : editor.id} task={editor === 'new' ? undefined : editor} tags={tags} onClose={() => setEditor(null)} onSaved={() => { data.refresh(); setEditor(null); }} />}
    {showTags && <TagModal tags={tags} refresh={data.refresh} onClose={() => setShowTags(false)} />}
  </>;
}

/** 用一张表单创建或编辑任务，任务状态复用宿主独立命令。 */
function TaskModal({ task, tags, onClose, onSaved }: { task?: Task; tags: Tag[]; onClose: () => void; onSaved: () => void }) {
  const [name, setName] = useState(task?.name ?? '');
  const [tagId, setTagId] = useState(task?.tagId ?? '');
  const [note, setNote] = useState(task?.note ?? '');
  const [status, setStatus] = useState<TaskStatus>(task?.status ?? 'not_started');
  const action = useAction();
  /** 先保存任务字段，再按需更新状态。 */
  async function save() {
    const input = { name: name.trim(), tagId: tagId || null, note: note.trim() || null };
    const result = task ? await call<Task>('task_update', { id: task.id, input }) : await call<Task>('task_create', { input });
    if (status !== result.status) await call('task_set_status', { id: result.id, status });
    onSaved();
  }
  return <Modal title={task ? '编辑任务' : '新建任务'} onClose={onClose}><form className="dialog-form" onSubmit={(event) => void action.run(save, event)}>
    <label className="form-label">任务名称<input required maxLength={160} autoFocus value={name} onChange={(event) => setName(event.target.value)} /></label>
    <div className="form-grid"><label className="form-label">标签<select value={tagId} onChange={(event) => setTagId(event.target.value)}><option value="">默认标签</option>{tags.filter((tag) => !tag.archivedAt || tag.id === tagId).map((tag) => <option key={tag.id} value={tag.id}>{tag.name}</option>)}</select></label>
      {task && <label className="form-label">状态<select value={status} onChange={(event) => setStatus(event.target.value as TaskStatus)}>{Object.entries(taskStatusLabels).map(([value, label]) => <option key={value} value={value}>{label}</option>)}</select></label>}
    </div>
    <label className="form-label">备注<textarea rows={3} value={note} onChange={(event) => setNote(event.target.value)} /></label>
    <InlineError text={action.error} /><footer className="dialog-actions"><button type="button" className="button" onClick={onClose}>取消</button><button className="button primary" type="submit" disabled={action.busy || !name.trim()}>保存任务</button></footer>
  </form></Modal>;
}

/** 添加或编辑标签，提供归档入口。 */
export function TagModal({ tags, refresh, onClose }: { tags: Tag[]; refresh: () => void; onClose: () => void }) {
  const [editing, setEditing] = useState<Tag>();
  const [name, setName] = useState('');
  const [color, setColor] = useState('#8269d4');
  const action = useAction();
  /** 清空当前标签表单。 */
  function clear() { setEditing(undefined); setName(''); setColor('#8269d4'); }
  return <Modal title="管理标签" onClose={onClose}>
    <div className="tag-list">{tags.filter((tag) => tag.archivedAt == null).map((tag) => <button className="tag-chip" key={tag.id} onClick={() => { setEditing(tag); setName(tag.name); setColor(tag.color); }}><span className="color-dot" style={{ backgroundColor: tag.color }} />{tag.name}</button>)}</div>
    <form className="dialog-form" onSubmit={(event) => void action.run(async () => {
      const input = { name: name.trim(), color };
      await call(editing ? 'tag_update' : 'tag_create', editing ? { id: editing.id, input } : { input });
      clear(); refresh();
    }, event)}>
      <div className="form-grid"><label className="form-label">标签名称<input value={name} required maxLength={60} onChange={(event) => setName(event.target.value)} /></label><label className="form-label">颜色<input type="color" value={color} onChange={(event) => setColor(event.target.value)} /></label></div>
      <InlineError text={action.error} /><footer className="dialog-actions">
        {editing && <><button type="button" className="button" onClick={clear}>新增标签</button><button type="button" className="button" disabled={action.busy} onClick={() => void action.run(async () => { await call('tag_archive', { id: editing.id }); clear(); refresh(); })}>归档</button></>}
        <button type="submit" className="button primary" disabled={!name.trim() || action.busy}>{editing ? '保存标签' : '添加标签'}</button>
      </footer>
    </form>
  </Modal>;
}
