// 本地设置页面，桌面设置提交后由宿主即时生效。
import { useState } from 'react';
import { Bell, Check, FileDown, FileUp, Monitor, ShieldCheck, Tags } from 'lucide-react';
import { call } from '../application/client';
import { InlineError, Modal, PageHeading, useAction, useResource } from './shared';
import { TagModal } from './Tasks';
import type { Preferences, Tag } from './types';

const firstReminderMinutes = 30;
const minReminderMinutes = 1;
const maxReminderMinutes = 240;

/** 检查提醒间隔是否符合宿主的分钟范围。 */
function isReminderIntervalValid(value: number) {
  return Number.isInteger(value) && value >= minReminderMinutes && value <= maxReminderMinutes;
}

/** 在设置和首次启动共用提醒时长输入。 */
function ReminderInput({ value, onChange, autoFocus }: { value: number; onChange: (value: number) => void; autoFocus?: boolean }) {
  return <label className="settings-row"><span><strong>提醒间隔</strong><small>{minReminderMinutes} 至 {maxReminderMinutes} 分钟</small></span>
    <span className="unit-input"><input type="number" min={minReminderMinutes} max={maxReminderMinutes} step={1} required autoFocus={autoFocus} value={value || ''} onChange={(event) => onChange(Number(event.target.value))} />分钟</span>
  </label>;
}

/** 统一设置项的文本和开关布局。 */
function SwitchRow({ label, description, checked, onChange }: { label: string; description: string; checked: boolean; onChange: (value: boolean) => void }) {
  return <label className="settings-row"><span><strong>{label}</strong><small>{description}</small></span>
    <input className="switch" type="checkbox" checked={checked} onChange={(event) => onChange(event.target.checked)} />
  </label>;
}

/** 首次启动时一次提交提醒间隔、自启状态和开始选择。 */
export function Onboarding({ onFinished }: { onFinished: () => void }) {
  const [input, setInput] = useState({ reminderIntervalMinutes: firstReminderMinutes, autostart: true, startTimer: true });
  const action = useAction();
  return <Modal title="首次设置">
    <form className="dialog-form onboarding-form" onSubmit={(event) => void action.run(async () => {
      await call<Preferences>('complete_onboarding', { input });
      onFinished();
    }, event)}>
      <p className="muted">常用任务标签已预置，可在设置中修改。</p>
      <ReminderInput autoFocus value={input.reminderIntervalMinutes} onChange={(reminderIntervalMinutes) => setInput({ ...input, reminderIntervalMinutes })} />
      <SwitchRow label="立即开始计时" description="也可以稍后在今日页开始。" checked={input.startTimer} onChange={(startTimer) => setInput({ ...input, startTimer })} />
      <SwitchRow label="开机自启" description="登录 Windows 后自动启动 Findo。" checked={input.autostart} onChange={(autostart) => setInput({ ...input, autostart })} />
      <InlineError text={action.error} />
      <footer className="dialog-actions"><button className="button primary" type="submit" disabled={!isReminderIntervalValid(input.reminderIntervalMinutes) || action.busy}><Check size={17} />完成设置</button></footer>
    </form>
  </Modal>;
}

/** 获取权威设置并展示编辑表单。 */
export function Settings() {
  const settings = useResource(() => call<Preferences>('settings_get'), 'settings');
  return <><PageHeading title="设置" description="调整 Findo 的提醒频率和桌面行为。" />
    <InlineError text={settings.error} />
    {settings.value && <PreferencesForm initial={settings.value} />}
    {!settings.value && !settings.error && <p className="loading-text">正在读取设置…</p>}
    <DataSettings />
  </>;
}

/** 保存用户改过的提醒和 Windows 桌面选项。 */
function PreferencesForm({ initial }: { initial: Preferences }) {
  const [value, setValue] = useState({ ...initial, trayResident: initial.trayResident ?? true });
  const [message, setMessage] = useState('');
  const action = useAction();
  /** 修改单项设置，并清除上次保存的提示。 */
  function edit(change: Partial<Preferences>) {
    setMessage('');
    setValue((previous) => ({ ...previous, ...change }));
  }
  return <form className="settings-form" onSubmit={(event) => void action.run(async () => {
    setMessage('');
    const { reminderIntervalMinutes, alwaysOnTop, autostart, trayResident } = value;
    const saved = await call<Preferences>('settings_update', { input: { reminderIntervalMinutes, alwaysOnTop, autostart, trayResident } });
    setValue(saved); setMessage('设置已保存');
  }, event)}>
    <section className="surface settings-panel"><header><span className="metric-icon violet"><Bell size={19} /></span><div><h2>工作确认</h2><p>每次确认提交后，重新计算提醒时间。</p></div></header>
      <ReminderInput value={value.reminderIntervalMinutes} onChange={(reminderIntervalMinutes) => edit({ reminderIntervalMinutes })} />
    </section>
    <section className="surface settings-panel"><header><span className="metric-icon blue"><Monitor size={19} /></span><div><h2>桌面行为</h2></div></header>
      <SwitchRow label="确认窗置顶" description="工作确认窗显示在普通窗口上方。" checked={value.alwaysOnTop} onChange={(alwaysOnTop) => edit({ alwaysOnTop })} />
      <SwitchRow label="开机自启" description="登录 Windows 后自动启动 Findo。" checked={value.autostart} onChange={(autostart) => edit({ autostart })} />
      <SwitchRow label="关闭主窗时驻留托盘" description="开启后关闭主窗仍会计时。关闭此项后，关闭主窗会退出 Findo。" checked={value.trayResident} onChange={(trayResident) => edit({ trayResident })} />
    </section>
    <InlineError text={action.error} />
    <div className="settings-footer">{message && <p className="success-note" role="status">{message}</p>}<button className="button primary" type="submit" disabled={!isReminderIntervalValid(value.reminderIntervalMinutes) || action.busy}><Check size={17} />保存设置</button></div>
  </form>;
}

/** 提供独立的标签管理和数据库备份操作。 */
function DataSettings() {
  const [showTags, setShowTags] = useState(false);
  const [showImport, setShowImport] = useState(false);
  const [message, setMessage] = useState('');
  const action = useAction();
  return <section className="surface settings-panel data-settings">
    <header><span className="metric-icon mint"><ShieldCheck size={19} /></span><div><h2>本地数据</h2><p>任务、时间记录和设置保存在本机。</p></div></header>
    <div className="settings-row"><span><strong>任务标签</strong><small>添加、修改或归档标签。</small></span><button className="button" onClick={() => setShowTags(true)}><Tags size={16} />管理标签</button></div>
    <div className="settings-row"><span><strong>完整数据备份</strong><small>保存全部任务、标签和历史记录，可再次导入。</small></span><button className="button" disabled={action.busy} onClick={() => void action.run(async () => {
      setMessage('');
      const result = await call<{ status: 'saved' | 'cancelled'; fileName?: string }>('backup_findo');
      if (result.status === 'saved') setMessage(`已保存 ${result.fileName ?? '完整备份'}`);
    })}><FileDown size={16} />导出 Findo 文件</button></div>
    <div className="settings-row"><span><strong>恢复数据</strong><small>从 .findo 文件恢复任务与时间记录。</small></span><button type="button" className="button" disabled={action.busy} onClick={() => setShowImport(true)}><FileUp size={16} />导入数据</button></div>
    <InlineError text={action.error} />{message && <p className="success-note" role="status">{message}</p>}
    {showTags && <SettingsTagModal onClose={() => setShowTags(false)} />}
    {showImport && <Modal title="导入数据" onClose={() => { if (!action.busy) setShowImport(false); }}><div className="dialog-form">
      <p>导入将替换现有任务、标签和时间记录。请先暂停计时并关闭确认窗。</p>
      <p>必须先将当前数据保存为 .findo 备份文件。取消保存或备份失败都会停止导入。</p>
      <p className="muted">CSV 报表用于留存和阅读。恢复数据请选择 .findo 文件。</p>
      <InlineError text={action.error} />
      <footer className="dialog-actions"><button type="button" className="button" disabled={action.busy} onClick={() => setShowImport(false)}>取消</button><button type="button" className="button primary" disabled={action.busy} onClick={() => void action.run(async () => {
        setMessage('');
        const result = await call<{ status: 'saved' | 'cancelled'; fileName?: string }>('import_data');
        setShowImport(false);
        if (result.status === 'saved') setMessage(`导入完成，旧数据已备份至 ${result.fileName ?? 'Findo 文件'}`);
      })}>选择文件并备份</button></footer>
    </div></Modal>}
  </section>;
}

/** 从设置页打开既有的标签表单。 */
function SettingsTagModal({ onClose }: { onClose: () => void }) {
  const tags = useResource(() => call<Tag[]>('tag_list'), 'settings-tags');
  if (tags.value) return <TagModal tags={tags.value} refresh={tags.refresh} onClose={onClose} />;
  return <Modal title="管理标签" onClose={onClose}>
    <div className="dialog-form">{tags.error ? <InlineError text={tags.error} /> : <p className="muted">正在读取标签…</p>}</div>
  </Modal>;
}
