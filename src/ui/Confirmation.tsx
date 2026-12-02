// 确认窗口入口，保持活动段草稿与固定历史表单各自独立。
import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState, type RefObject } from 'react';
import { ArrowLeft, ArrowRight, Check, Clock3, History, X } from 'lucide-react';
import { call, getConfirmationEntryId, hideConfirmationWindow, onConfirmationCloseRequested, onConfirmationMode, setConfirmationMode } from '../application/client';
import { allocationIssue } from '../domain/allocation';
import { AllocationEditor, editsFromEntry, emptyEdits } from './AllocationEditor';
import { Brand, clockAt, duration, errorText, InlineError, useAction, useHostNow, useResource } from './shared';
import type { ConfirmationContext, Edits, EntryDetail, Tag, Task } from './types';

/** 读取两种确认表单共用的任务与标签。 */
function loadChoices() {
  return Promise.all([call<Task[]>('task_list'), call<Tag[]>('tag_list')]);
}

/** 根据宿主窗口目标切换确认表单，保留同窗补标背后的活动草稿。 */
export function Confirmation() {
  const [entryId, setEntryId] = useState(getConfirmationEntryId);
  const [modeError, setModeError] = useState('');
  const [returnToActive, setReturnToActive] = useState(false);
  const [flow, setFlow] = useState(0);
  const [isDismissed, setDismissed] = useState(false);
  const activeDismissal = useRef<(() => void) | null>(null);
  const choices = useResource(loadChoices, 'confirmation-options');

  // 编辑器就绪才接手关窗，未就绪时宿主使用已保存的草稿。
  const requestClose = useEffectEvent((event: Event) => {
    if (entryId || !activeDismissal.current) return;
    event.preventDefault();
    activeDismissal.current();
  });
  useLayoutEffect(() => onConfirmationCloseRequested((event) => requestClose(event)), []);

  useEffect(() => {
    let alive = true;
    let cleanup: (() => void) | undefined;
    void onConfirmationMode((id) => {
      if (!alive) return;
      setEntryId(id);
      if (id) return;
      setReturnToActive(false);
      setDismissed(false);
    }).then((unlisten) => { if (alive) cleanup = unlisten; else unlisten(); })
      .catch((failure: unknown) => { if (alive) setModeError(errorText(failure)); });
    return () => { alive = false; cleanup?.(); };
  }, []);

  /** 使用同一个桌面窗切到指定的固定流水。 */
  async function openGap(id: string) {
    setModeError('');
    try {
      await setConfirmationMode(id);
      setReturnToActive(true);
      setEntryId(id);
    } catch (failure) { setModeError(errorText(failure)); }
  }

  /** 固定表单保存后回到活动草稿，暂停补标则关闭当前窗。 */
  async function leaveFixed() {
    if (returnToActive) {
      await setConfirmationMode(null);
      setEntryId(null);
      setReturnToActive(false);
      return;
    }
    await hideConfirmationWindow();
  }

  /** 关闭以后清除本次补标范围，重开时按宿主当前快照初始化。 */
  function closeActive() {
    setDismissed(true);
    setFlow((previous) => previous + 1);
  }

  return <main className="confirmation-shell">
    <header className="confirmation-top"><Brand /><span className="confirmation-context">工作确认</span></header>
    <InlineError text={modeError || choices.error} />
    {!choices.value && !choices.error && <p className="loading-text">正在读取任务…</p>}
    {choices.value && <div className="confirmation-content">
      {(!entryId || returnToActive) && !isDismissed && <div className="confirmation-view" hidden={Boolean(entryId)}>
        <ActiveConfirmation key={flow} choices={choices.value} onGap={openGap} onClosed={closeActive} visible={!entryId} activeDismissal={activeDismissal} />
      </div>}
      {entryId && <FixedConfirmation key={entryId} id={entryId} choices={choices.value} canReturn={returnToActive} onExit={leaveFixed} />}
    </div>}
  </main>;
}

interface ActiveProps {
  choices: [Task[], Tag[]];
  activeDismissal: RefObject<(() => void) | null>;
  onGap: (entryId: string) => Promise<void>;
  onClosed: () => void;
  visible: boolean;
}

/** 获取开放区间和提示范围，仅在活动段变更时重建编辑器。 */
function ActiveConfirmation({ choices, onGap, onClosed, visible, activeDismissal }: ActiveProps) {
  const gapScope = useRef<{ activeSegmentId: string; lowerBoundAt: number } | undefined>(undefined);
  const context = useResource(async () => {
    const snapshot = await call<ConfirmationContext | null>('confirmation_get_current', gapScope.current);
    const activeSegmentId = snapshot?.timer.activeSegmentId;
    if (activeSegmentId && snapshot.lowerBoundAt != null) gapScope.current = { activeSegmentId, lowerBoundAt: snapshot.lowerBoundAt };
    else gapScope.current = undefined;
    return snapshot;
  }, visible ? 'visible' : 'hidden');
  const action = useAction();
  const timer = context.value?.timer;
  const activeSegmentId = timer?.activeSegmentId;
  if (!context.value || !timer || !activeSegmentId || timer.startedAt == null) {
    return <div className="confirmation-wait"><InlineError text={context.error} /><h1>工作确认</h1><p>{context.value === undefined ? '正在读取当前区间…' : '当前没有待确认的区间。'}</p><button className="button" onClick={() => void action.run(hideConfirmationWindow)}>关闭</button><InlineError text={action.error} /></div>;
  }
  return <ActiveEditor key={activeSegmentId} choices={choices} context={context.value} onClosed={onClosed} onGap={onGap} activeDismissal={activeDismissal} />;
}

/** 编辑开放区间。宿主负责最终收口和正式计时迁移。 */
function ActiveEditor({ choices, context, onClosed, onGap, activeDismissal }: Omit<ActiveProps, 'visible'> & { context: ConfirmationContext }) {
  const [edits, setEdits] = useState(context.draft ?? emptyEdits);
  const lastEdits = useRef(edits);
  const version = useRef(0);
  const sentVersion = useRef(0);
  const inFlight = useRef<Promise<unknown>>(Promise.resolve());
  const [draftError, setDraftError] = useState('');
  const now = useHostNow(context.timer);
  const action = useAction();
  const { activeSegmentId, startedAt } = context.timer;
  const total = Math.max(0, now - (startedAt ?? now));
  const invalidAllocation = Boolean(allocationIssue(total, edits.segments.length, edits.boundariesSeconds));
  const dismissFromWindow = useEffectEvent(dismiss);
  useLayoutEffect(() => {
    activeDismissal.current = () => dismissFromWindow();
    return () => { activeDismissal.current = null; };
  }, [activeDismissal]);

  useEffect(() => {
    if (!activeSegmentId || version.current === sentVersion.current || action.busy) return;
    const revision = version.current;
    const pending = window.setTimeout(() => {
      inFlight.current = inFlight.current.catch(() => undefined).then(async () => {
        await call('confirmation_save_draft', { activeSegmentId, edits });
        sentVersion.current = revision;
        setDraftError('');
      });
      void inFlight.current.catch((failure: unknown) => setDraftError(errorText(failure)));
    }, 450);
    return () => window.clearTimeout(pending);
  }, [activeSegmentId, edits, action.busy]);

  /** 标记一版新编辑，供短延迟合并写入。 */
  function update(next: Edits) { version.current += 1; lastEdits.current = next; setEdits(next); }

  /** 暂离与提交均携带当前完整表单，等待已发出的旧写入结束。 */
  async function finish(command: 'confirmation_submit' | 'confirmation_dismiss') {
    if (!activeSegmentId) return;
    await inFlight.current.catch(() => undefined);
    await call(command, { activeSegmentId, edits: lastEdits.current });
    onClosed();
  }

  /** 原生关窗和稍后处理共享一次完整草稿提交。 */
  function dismiss() { void action.run(() => finish('confirmation_dismiss')); }

  return <form className="confirmation-form" onSubmit={(event) => {
    event.preventDefault();
    if (!invalidAllocation) void action.run(() => finish('confirmation_submit'));
  }}>
    <div className="confirmation-body">
      <section className="confirmation-hero">
        <div><span className="eyebrow"><span className="live-dot" />区间仍在计时</span><h1>刚才做了什么？</h1><p>为本次区间选择任务并划分时间。</p></div>
        <div className="confirmation-time"><span><Clock3 size={15} /> {clockAt(startedAt ?? now)} – {clockAt(now)}</span><strong>{duration(total)}</strong></div>
      </section>
      {context.pendingGap && <button type="button" className="gap-notice" data-testid="pending-gap" onClick={() => void onGap(context.pendingGap!.id)}>
        <History size={18} /><span>有一段未分配时间待补标 <small>{clockAt(context.pendingGap.startedAt)} – {clockAt(context.pendingGap.endedAt)}</small></span><b>去补标 <ArrowRight size={15} /></b>
      </button>}
      <AllocationEditor edits={edits} totalSeconds={total} tasks={choices[0]} tags={choices[1]} onChange={update} disabled={action.busy} />
    </div>
    <footer className="confirmation-footer">
      <InlineError text={action.error || draftError} />
      <div className="confirmation-actions">
        <button className="button" type="button" data-testid="confirmation-dismiss" disabled={action.busy} onClick={dismiss}>稍后处理</button>
        <button type="submit" className="button primary" data-testid="confirmation-submit" disabled={action.busy || invalidAllocation}><Check size={17} />确认并继续</button>
      </div>
    </footer>
  </form>;
}

interface FixedProps {
  id: string;
  choices: [Task[], Tag[]];
  canReturn: boolean;
  onExit: () => Promise<void>;
}

/** 读取已经落盘的固定区间与预填草稿。 */
function FixedConfirmation(props: FixedProps) {
  const detail = useResource(() => call<EntryDetail>('time_entry_get', { id: props.id }), props.id);
  const action = useAction();
  if (detail.value) return <FixedEditor {...props} detail={detail.value} />;
  return <div className="confirmation-wait"><InlineError text={detail.error || action.error} /><p>正在读取历史区间…</p>
    <button className="button" onClick={() => void action.run(props.onExit)}>{props.canReturn ? '返回当前确认' : '关闭'}</button></div>;
}

/** 只更新指定历史流水，活动段仍由宿主继续计时。 */
function FixedEditor({ id, choices, canReturn, onExit, detail }: FixedProps & { detail: EntryDetail }) {
  const [edits, setEdits] = useState(() => editsFromEntry(detail));
  const [expectedMarkStatus] = useState(detail.entry.markStatus);
  const action = useAction();
  const { startedAt, endedAt } = detail.entry;
  const total = endedAt - startedAt;
  const invalidAllocation = Boolean(allocationIssue(total, edits.segments.length, edits.boundariesSeconds));
  return <form className="confirmation-form" onSubmit={(event) => {
    event.preventDefault();
    if (!invalidAllocation) void action.run(async () => {
      await call('time_entry_update', { id, input: { ...edits, expectedMarkStatus } });
      await onExit();
    });
  }}>
    <div className="confirmation-body">
      <section className="confirmation-hero fixed"><div><span className="eyebrow"><History size={16} />固定区间</span><h1>补标未分配时间</h1><p>保存此区间的实际时间用途。</p></div>
        <div className="confirmation-time"><span><Clock3 size={15} />{clockAt(startedAt)} – {clockAt(endedAt)}</span><strong>{duration(total)}</strong></div>
      </section>
      <AllocationEditor edits={edits} totalSeconds={total} tasks={choices[0]} tags={choices[1]} onChange={setEdits} disabled={action.busy} />
    </div>
    <footer className="confirmation-footer">
      <InlineError text={action.error} />
      <div className="confirmation-actions">
        <button className="button" type="button" onClick={() => void action.run(onExit)} disabled={action.busy}>{canReturn ? <ArrowLeft size={16} /> : <X size={16} />}{canReturn ? '返回当前确认' : '关闭'}</button>
        <button className="button primary" type="submit" disabled={action.busy || invalidAllocation}><Check size={17} />保存补标</button>
      </div>
    </footer>
  </form>;
}
