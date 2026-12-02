/** 前端入口负责装配 React 整体界面。 */
import { createRoot } from 'react-dom/client';
import { App } from './ui/App';

const root = document.getElementById('root');
if (!root) throw new Error('缺少 Findo 页面根节点');
createRoot(root).render(<App />);
