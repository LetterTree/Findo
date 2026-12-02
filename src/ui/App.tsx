// 桌面渲染入口与工作台导航。独立确认窗与主窗共用主题。
import { useEffect, useState } from 'react';
import { ArrowUpRight, CalendarDays, ChartNoAxesColumnIncreasing, Clock3, LayoutDashboard, ListTodo, Settings as SettingsIcon, TimerReset } from 'lucide-react';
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
  const current = navigation.find((entry) => entry.id === page);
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
    <aside className="sidebar">
      <Brand />
      <nav aria-label="工作台">
        {navigation.map(({ id, label, icon: Icon }) => <button key={id} data-testid={`nav-${id}`} className={`nav-link${page === id ? ' active' : ''}`} aria-label={label} title={label} aria-current={page === id ? 'page' : undefined} onClick={() => { if (id === 'timeline') setTaskFilter(undefined); setPage(id); }}><Icon size={18} strokeWidth={1.8} aria-hidden="true" /><span>{label}</span></button>)}
      </nav>
      <SidebarTimer timer={timer.value?.snapshot} sampledAt={timer.value?.sampledAt} onOpen={() => setPage('today')} />
    </aside>
    <div className="workspace-main">
      <header className="topbar">
        <span className="top-location"><span className="breadcrumb">工作台</span><b>{current?.label}</b></span>
        <span className="top-date"><CalendarDays size={15} aria-hidden="true" />{new Intl.DateTimeFormat('zh-CN', { month: 'long', day: 'numeric', weekday: 'long' }).format(new Date())}</span>
      </header>
      <main className="page-body" key={page}>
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

/** 侧栏提供随处可见的计时状态和回到今日页的入口。 */
function SidebarTimer({ timer, sampledAt, onOpen }: { timer?: Timer; sampledAt?: number; onOpen: () => void }) {
  const now = useHostNow(timer, sampledAt);
  const active = timer?.status === 'running' || timer?.status === 'waiting_confirmation';
  return <button className="sidebar-timer" aria-label="查看当前计时" title="查看当前计时" onClick={onOpen}>
    <span className="sidebar-timer-icon"><TimerReset size={18} /></span><span><small>{active ? '当前计时' : '计时状态'}</small><b>{active ? digital(now - (timer.startedAt ?? now)) : timer?.status === 'paused' ? '已暂停' : '未开始'}</b></span><ArrowUpRight size={15} />
  </button>;
}
