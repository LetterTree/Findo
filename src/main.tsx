/** 前端入口负责装配 React 整体界面。 */
import { createRoot } from 'react-dom/client';
import { App } from './ui/App';

const scrollIdleTimers = new WeakMap<Element, number>();

/** 在主窗、确认窗和弹层共用滚动条反馈，滚动结束后恢复透明。 */
function markScrollbarActive(event: Event) {
  const element = event.target === document ? document.scrollingElement : event.target;
  if (!(element instanceof Element)) return;
  const pending = scrollIdleTimers.get(element);
  window.clearTimeout(pending);
  if (pending === undefined) element.setAttribute('data-scroll-active', '');
  scrollIdleTimers.set(element, window.setTimeout(() => {
    element.removeAttribute('data-scroll-active');
    scrollIdleTimers.delete(element);
  }, 700));
}

const root = document.getElementById('root');
if (!root) throw new Error('缺少 Findo 页面根节点');
// 捕获不冒泡的滚动事件，动态挂载的容器也使用同一反馈。
document.addEventListener('scroll', markScrollbarActive, { capture: true, passive: true });
createRoot(root).render(<App />);
