// 任务看板、任务编辑和标签管理。保存通过宿主命令，列表按任务状态分栏。
import { useState } from 'react';
import { Archive, ArrowUpRight, Check, Clock3, Plus, Search, Tag as TagIcon } from 'lucide-react';
import { call } from '../application/client';
import { duration, Empty, InlineError, Modal, PageHeading, taskStatusLabels, useAction, useResource } from './shared';
import type { Tag, Task, TaskStatus } from './types';

const columns: TaskStatus[] = ['not_started', 'in_progress', 'completed'];

/** 按状态呈现任务，并提供快速编辑和历史耗时入口。 */
export function Tasks({ onTimeline }: { onTimeline: (id: string) => void }) {
  const data = useResource(() => Promise.all([call<Task[]>('task_list'), call<Tag[]>('tag_list')]), 'tasks-board');
  const [search, setSearch] = useState('');
  const [tagId, setTagId] = useState('');
  const [archived, showArchived] = useState(false);
  const [editor, setEditor] = useState<Task | 'new' | null>(null);
  const [showTags, setShowTags] = useState(false);
  const action = useAction();
  const tags = data.value?.[1] ?? [];
  const tasks = (data.value?.[0] ?? []).filter((task) => (!tagId || task.tagId === tagId) && task.name.toLocaleLowerCase().includes(search.trim().toLocaleLowerCase()));
  const visibleColumns: TaskStatus[] = archived ? ['archived'] : columns;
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
    <div className="board" style={{ '--column-count': visibleColumns.length } as React.CSSProperties}>
      {visibleColumns.map((status) => {
        const rows = tasks.filter((task) => task.status === status);
        return <section key={status} className="board-column" data-status={status}><header><span className={`status-dot ${status}`} aria-hidden="true" /><h2>{taskStatusLabels[status]}</h2><small>{rows.length}</small></header>
          {!rows.length && <Empty>这里还没有任务</Empty>}
          {rows.map((task) => {
            const tag = tags.find((row) => row.id === task.tagId);
            // 卡片先读任务名称，标签与累计用时收进同一行。
            return <article className="task-card" key={task.id} style={{ '--task-color': tag?.color } as React.CSSProperties}>
              <div className="task-card-top"><button className="task-title" onClick={() => setEditor(task)}>{task.name}</button><button className="icon-button" aria-label={`编辑${task.name}`} title="编辑任务" onClick={() => setEditor(task)}><ArrowUpRight size={17} /></button></div>
              {task.note && <p>{task.note}</p>}
              <footer><div className="task-card-meta"><span className="tag-chip"><i className="color-dot" style={{ backgroundColor: tag?.color }} aria-hidden="true" />{tag?.name ?? '未分类'}</span><button className="text-button" title="查看累计用时流水" onClick={() => onTimeline(task.id)}><Clock3 size={14} aria-hidden="true" />{duration(task.totalSeconds)}</button></div>
                {status !== 'completed' && status !== 'archived' && <button className="icon-button" title="完成任务" aria-label={`完成${task.name}`} disabled={action.busy} onClick={() => setStatus(task, 'completed')}><Check size={17} /></button>}
              </footer>
            </article>;
          })}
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
