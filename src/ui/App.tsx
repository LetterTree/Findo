// 桌面渲染入口与工作台导航。独立确认窗与主窗共用主题。
import { useEffect, useState } from 'react';
import { isTauri } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { ArrowUpRight, ChartNoAxesColumnIncreasing, Clock3, LayoutDashboard, ListTodo, Minus, Settings as SettingsIcon, Square, SquaresExclude, TimerReset, X } from 'lucide-react';
import { call, isConfirmationWindow, onQuickBackfill } from '../application/client';
import { Confirmation } from './Confirmation';
import { Reports } from './Reports';
import { Onboarding, Settings } from './Settings';
import { Tasks } from './Tasks';
import { Timeline } from './Timeline';
import { Today } from './Today';
import { Brand, digital, useHostNow, useResource } from './shared';
import type { Preferences, Timer } from './types';
import './styles.css';
import './workspace.css';

const navigation = [
  { id: 'today', label: '今日', icon: LayoutDashboard },
  { id: 'tasks', label: '任务看板', icon: ListTodo },
  { id: 'timeline', label: '时间流水', icon: Clock3 },
  { id: 'statistics', label: '统计', icon: ChartNoAxesColumnIncreasing },
  { id: 'settings', label: '设置', icon: SettingsIcon },
] as const;
type Page = typeof navigation[number]['id'];

/** 加载与窗口身份匹配的桌面界面。 */
export function App() {
  return isConfirmationWindow() ? <Confirmation /> : <Workspace />;
}

/** 显示工作台、近期计时状态和具体业务页面。 */
function Workspace() {
  const [page, setPage] = useState<Page>('today');
  const [taskFilter, setTaskFilter] = useState<string>();
  const [quickBackfill, setQuickBackfill] = useState(false);
  const timer = useResource(async () => {
    const snapshot = await call<Timer>('timer_get_state');
    return { snapshot, sampledAt: performance.now() };
  }, 'workspace-timer');
  const preferences = useResource(() => call<Preferences>('settings_get'), 'workspace-preferences');
  const nativeWindow = isTauri();
  const viewTimeline = (taskId?: string) => { setTaskFilter(taskId); setPage('timeline'); };
  useEffect(() => {
    let active = true;
    let release: (() => void) | undefined;
    void onQuickBackfill(() => {
      if (!active) return;
      setTaskFilter(undefined);
      setQuickBackfill(true);
      setPage('timeline');
    }).then((unlisten) => { if (active) release = unlisten; else unlisten(); })
      .catch((failure: unknown) => console.error('Findo 托盘补录监听失败', failure));
    return () => { active = false; release?.(); };
  }, []);
  return <div className="workspace">
    <header className="workspace-header">
      <div className="header-brand" data-tauri-drag-region={nativeWindow ? 'deep' : undefined}><Brand /></div>
      <WorkspaceNav page={page} onNavigate={(next) => { if (next === 'timeline') setTaskFilter(undefined); setPage(next); }} />
      {nativeWindow && <div className="window-drag-region" data-tauri-drag-region aria-hidden="true" />}
      <HeaderTimer timer={timer.value?.snapshot} sampledAt={timer.value?.sampledAt} onOpen={() => setPage('today')} />
      {nativeWindow && <WindowControls />}
    </header>
    <div className="workspace-scroll" key={page}>
      <main className="page-body">
        {page === 'today' && <Today timer={timer.value?.snapshot} sampledAt={timer.value?.sampledAt} reminderIntervalMinutes={preferences.value?.reminderIntervalMinutes} timerError={timer.error} onTimerChanged={timer.refresh} onTasks={() => setPage('tasks')} onReports={() => setPage('statistics')} />}
        {page === 'tasks' && <Tasks onTimeline={viewTimeline} />}
        {page === 'timeline' && <Timeline taskFilter={taskFilter} quickBackfill={quickBackfill} onQuickBackfillOpened={() => setQuickBackfill(false)} />}
        {page === 'statistics' && <Reports onTimeline={viewTimeline} />}
        {page === 'settings' && <Settings />}
      </main>
    </div>
    {preferences.value?.onboardingRequired && <Onboarding onFinished={() => { preferences.refresh(); timer.refresh(); }} />}
  </div>;
}

/** 用当前页面推导同一块白框的位置，切换入口共用滑动效果。 */
function WorkspaceNav({ page, onNavigate }: { page: Page; onNavigate: (page: Page) => void }) {
  const activeIndex = navigation.findIndex(({ id }) => id === page);
  return <nav className="workspace-nav" aria-label="工作台">
    <span className="nav-indicator" aria-hidden="true" style={{ width: `${100 / navigation.length}%`, transform: `translateX(${activeIndex * 100}%)` }} />
    {navigation.map(({ id, label, icon: Icon }) => (
      <button key={id} type="button" data-testid={`nav-${id}`} className="nav-link" aria-label={label} title={label} aria-current={page === id ? 'page' : undefined} onClick={() => onNavigate(id)}>
        <Icon size={16} strokeWidth={1.8} aria-hidden="true" />
        <span>{label}</span>
      </button>
    ))}
  </nav>;
}

/** 桌面主窗的窗口按钮，交由宿主执行窗口操作。 */
function WindowControls() {
  const [maximized, setMaximized] = useState(false);
  const desktopWindow = getCurrentWindow();
  const maximizeLabel = maximized ? '还原' : '最大化';

  useEffect(() => {
    const currentWindow = getCurrentWindow();
    let active = true;
    let release: (() => void) | undefined;

    /** 复用系统尺寸事件，让拖靠、双击和按钮共用一个最大化状态。 */
    async function syncMaximized() {
      try {
        const value = await currentWindow.isMaximized();
        if (active) setMaximized(value);
      } catch (error) {
        console.error('Findo 无法读取窗口状态', error);
      }
    }

    void currentWindow.onResized(syncMaximized).then((unlisten) => {
      if (active) release = unlisten;
      else unlisten();
    }).catch((error: unknown) => console.error('Findo 无法监听窗口尺寸', error));
    void syncMaximized();
    return () => { active = false; release?.(); };
  }, []);

  /** 交给宿主处理窗口操作，关闭仍走现有的托盘逻辑。 */
  function applyWindowAction(action: 'minimize' | 'toggleMaximize' | 'close') {
    void desktopWindow[action]().catch((error: unknown) => console.error('Findo 窗口操作失败', error));
  }

  return <div className="window-actions" role="group" aria-label="窗口控制">
    <button type="button" aria-label="最小化" title="最小化" onClick={() => applyWindowAction('minimize')}><Minus size={15} aria-hidden="true" /></button>
    <button type="button" aria-label={maximizeLabel} title={maximizeLabel} onClick={() => applyWindowAction('toggleMaximize')}>
      {maximized ? <SquaresExclude size={13} aria-hidden="true" /> : <Square size={13} aria-hidden="true" />}
    </button>
    <button type="button" className="window-close" aria-label="关闭" title="关闭" onClick={() => applyWindowAction('close')}><X size={16} aria-hidden="true" /></button>
  </div>;
}

/** 在顶栏显示计时状态，点击回到今日页。 */
function HeaderTimer({ timer, sampledAt, onOpen }: { timer?: Timer; sampledAt?: number; onOpen: () => void }) {
  const now = useHostNow(timer, sampledAt);
  const active = timer?.status === 'running' || timer?.status === 'waiting_confirmation';
  return <button type="button" className="header-timer" aria-label="查看当前计时" title="查看当前计时" onClick={onOpen}>
    <TimerReset size={16} aria-hidden="true" />
    <b>{active ? digital(now - (timer.startedAt ?? now)) : timer?.status === 'paused' ? '已暂停' : '未开始'}</b>
    <ArrowUpRight size={12} aria-hidden="true" />
  </button>;
}
