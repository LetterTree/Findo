/** 窗口调用宿主及订阅事件的入口。浏览器预览仅在开发模式可用。 */
import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

const previewReady = import.meta.env.DEV && !isTauri() ? import('./preview') : null;

/** 执行页面所需的宿主动作。 */
export async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (previewReady) return (await previewReady).previewCall<T>(command, args);
  return invoke<T>(command, args);
}

/** 判断当前入口是否为确认窗。 */
export function isConfirmationWindow(): boolean {
  return new URLSearchParams(location.search).get('window') === 'confirmation';
}

/** 读取确认窗加载时的固定区间提示。 */
export function getConfirmationEntryId(): string | null {
  return new URLSearchParams(location.search).get('entryId');
}

/** 订阅各窗口的数据变化。 */
export async function onChanged(callback: () => void): Promise<() => void> {
  if (previewReady) return (await previewReady).previewListen('finedo:changed', callback);
  return listen('finedo:changed', callback);
}

/** 处理确认窗的活动段及历史补标切换。 */
export async function onConfirmationMode(callback: (entryId: string | null) => void): Promise<() => void> {
  if (previewReady) return (await previewReady).previewListen('finedo:confirmation-mode', callback);
  const unlisten = await listen<string | null>('finedo:confirmation-mode', (event) => callback(event.payload));
  try {
    callback(await call<string | null>('platform_get_confirmation_mode'));
  } catch (error) {
    console.warn('FineDO 无法读取初始确认窗口模式', error);
  }
  return unlisten;
}

/** 通知主窗口打开快速补录。 */
export async function onQuickBackfill(callback: () => void): Promise<() => void> {
  if (previewReady) return (await previewReady).previewListen('finedo:quick-backfill', callback);
  return listen('finedo:quick-backfill', callback);
}

/** 监听宿主送到当前 WebView 的关闭请求，允许编辑器同步接手。 */
export function onConfirmationCloseRequested(callback: (event: Event) => void): () => void {
  const eventName = 'finedo:confirmation-close-requested';
  window.addEventListener(eventName, callback);
  return () => window.removeEventListener(eventName, callback);
}

/** 结束固定历史补标的窗口操作。 */
export function hideConfirmationWindow(): Promise<void> {
  return call('platform_hide_confirmation');
}

/** 让宿主和 React 使用同一个确认目标。 */
export function setConfirmationMode(entryId: string | null): Promise<void> {
  return call('platform_show_confirmation', { entryId });
}
