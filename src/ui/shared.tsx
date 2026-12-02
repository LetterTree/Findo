// 渲染层通用查询、日期格式与组件。业务页面通过类型化调用使用宿主数据。
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { AlertCircle, ArrowUpRight, Check, CircleDot, Clock3, Inbox, X } from 'lucide-react';
import { onChanged } from '../application/client';
import { roundedMinutes } from '../domain/allocation';
import findoIcon from './assets/findo-icon.svg';
import findoWordmark from './assets/findo-wordmark.svg';
import type { Period, TaskStatus, Timer } from './types';

export const taskStatusLabels: Record<TaskStatus, string> = {
  not_started: '待开始', in_progress: '进行中', completed: '已完成', archived: '已归档',
};

/** 两张品牌素材独立布局，让窄侧栏也能保留图标和无障碍名称。 */
export function Brand() {
  return <div className="brand" role="img" aria-label="Findo">
    <img className="brand-icon" src={findoIcon} alt="" width="39" height="39" />
    <img className="brand-wordmark" src={findoWordmark} alt="" width="81" height="26" />
  </div>;
}

/** 在用户本地时区格式化自然日。 */
export function dateKey(date = new Date()): string {
  const month = String(date.getMonth() + 1).padStart(2, '0');
  const day = String(date.getDate()).padStart(2, '0');
  return `${date.getFullYear()}-${month}-${day}`;
}

/** 生成统计宿主使用的范围和时区。 */
export function reportInput(period: Period, anchorDate = dateKey()) {
  return { range: { period, anchorDate }, timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone };
}

/** 以快照接收时的单调时钟为基准，避免页面重挂载时重算起点。 */
export function useHostNow(timer?: Timer, sampledAt?: number): number {
  const [now, setNow] = useState(() => timer && sampledAt != null
    ? timer.now + Math.floor((performance.now() - sampledAt) / 1000)
    : Math.floor(Date.now() / 1000));
  useEffect(() => {
    if (!timer) return;
    const base = sampledAt ?? performance.now();
    function update() {
      if (!document.hidden && timer) setNow(timer.now + Math.floor((performance.now() - base) / 1000));
    }
    update();
    const tick = window.setInterval(update, 1000);
    document.addEventListener('visibilitychange', update);
    return () => {
      window.clearInterval(tick);
      document.removeEventListener('visibilitychange', update);
    };
  }, [timer, sampledAt]);
  return now;
}

/** 壁钟时间用于用户阅读，绝对时点由宿主提供。 */
export function clockAt(seconds: number): string {
  return new Intl.DateTimeFormat('zh-CN', { hour: '2-digit', minute: '2-digit', hour12: false }).format(seconds * 1000);
}

/** 以分钟呈现主计时和提醒倒计时，避免界面暴露秒级读数。 */
export function digital(seconds: number): string {
  return `${roundedMinutes(seconds)} 分钟`;
}

/** 格式化流水、分段与图表的简短时长。 */
export function duration(seconds: number): string {
  const value = roundedMinutes(seconds);
  const hours = Math.floor(value / 60);
  const minutes = value % 60;
  const parts = [hours ? `${hours} 小时` : '', minutes || !hours ? `${minutes} 分钟` : ''];
  return parts.filter(Boolean).join(' ');
}

/** 统一 IPC 错误文案并记录失败上下文。 */
export function errorText(error: unknown): string {
  console.error('Findo 操作失败', error);
  if (typeof error === 'string') return error;
  if (error && typeof error === 'object' && 'message' in error && typeof error.message === 'string') return error.message;
  return '操作未完成，请重试。';
}

/** 将查询结果交给页面，宿主变更或再次聚焦时自动刷新。 */
export function useResource<Value>(query: () => Promise<Value>, key: string) {
  const currentQuery = useRef(query);
  currentQuery.current = query;
  const [value, setValue] = useState<Value>();
  const [error, setError] = useState('');
  const [version, setVersion] = useState(0);
  useEffect(() => {
    let active = true;
    let cleanup: (() => void) | undefined;
    function change() { if (active) setVersion((previous) => previous + 1); }
    void onChanged(change).then((release) => { if (active) cleanup = release; else release(); })
      .catch((failure: unknown) => console.error('Findo 监听注册失败', failure));
    window.addEventListener('focus', change);
    return () => { active = false; cleanup?.(); window.removeEventListener('focus', change); };
  }, []);
  useEffect(() => {
    let active = true;
    void currentQuery.current().then((result) => {
      if (active) { setValue(result); setError(''); }
    }).catch((failure: unknown) => { if (active) setError(errorText(failure)); });
    return () => { active = false; };
  }, [key, version]);
  return { value, error, refresh: () => setVersion((previous) => previous + 1) };
}

/** 复用工作台页面的标题、短说明和就近操作。 */
export function PageHeading({ title, description, action }: { title: string; description: string; action?: ReactNode }) {
  return <header className="page-heading"><div><h1>{title}</h1><p>{description}</p></div>{action}</header>;
}

/** 承载固定工作区的卡片标题及右侧入口。 */
export function SectionTitle({ title, action, onAction }: { title: string; action?: string; onAction?: () => void }) {
  return <header className="section-title"><h2>{title}</h2>{action && <button className="text-button" onClick={onAction}>{action}<ArrowUpRight size={14} /></button>}</header>;
}

/** 给空列表提供明确提示。 */
export function Empty({ children }: { children: ReactNode }) {
  return <div className="empty"><Inbox size={23} aria-hidden="true" /><p>{children}</p></div>;
}

/** 在业务动作附近显示可恢复的错误。 */
export function InlineError({ text }: { text: string }) {
  if (!text) return null;
  return <p className="inline-error" role="alert"><AlertCircle size={16} />{text}</p>;
}

/** 显示任务状态并保留明显的文字标签。 */
export function TaskStatusMark({ status }: { status: TaskStatus }) {
  const Icon = status === 'completed' ? Check : status === 'in_progress' ? Clock3 : CircleDot;
  return <span className={`status-mark ${status}`}><Icon size={12} />{taskStatusLabels[status]}</span>;
}

/** 提供使用浏览器原生模态能力的可键盘关闭表单。 */
export function Modal({ title, onClose, children }: { title: string; onClose?: () => void; children: ReactNode }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => { if (dialog.current && !dialog.current.open) dialog.current.showModal(); }, []);
  return <dialog className="modal" ref={dialog} aria-label={title} onCancel={(event) => { event.preventDefault(); onClose?.(); }}>
    <header className="modal-header"><h2>{title}</h2>{onClose && <button type="button" className="icon-button" aria-label="关闭" onClick={onClose}><X size={20} /></button>}</header>
    {children}
  </dialog>;
}

/** 包住表单提交的等待与失败处理，避免重复触发。 */
export function useAction() {
  const busyRef = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  async function run(action: () => Promise<void>, event?: FormEvent) {
    event?.preventDefault();
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setError('');
    try { await action(); }
    catch (failure) { setError(errorText(failure)); }
    finally { busyRef.current = false; setBusy(false); }
  }
  return { busy, error, run };
}
