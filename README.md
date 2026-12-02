# Findo

Findo 是一款本地桌面应用，用来记录时间花在了哪些任务上。按设定间隔弹出确认窗后，可以选已有任务或新建任务，拖动分隔条分配刚过去的时间，也可以记录休息和备注。

- 今日概览显示当前区间、已确认时段、时间去向和待办。
- 任务看板可标记完成，时间流水可编辑和补录。
- 统计支持按日、周、月和任务查看，并导出 CSV 或 Excel。

首发平台是 Windows x64。应用使用 Tauri 2、React、TypeScript 和 SQLite，数据保存在本机。

## Windows 开发

准备 Node.js 22.18 或更新版本、Rust MSVC 工具链、Visual Studio C++ 构建工具和 Microsoft Edge WebView2 Runtime。在仓库根目录运行：

```powershell
npm ci
npm run tauri dev
```

`npm run tauri build` 生成 Windows 安装包。`npm run dev` 可用演示数据在浏览器中预览，访问 `/?window=confirmation` 可单独预览确认窗。

## 测试与文档

- `npm test` 运行前端分配与数据库迁移测试。
- 在 `src-tauri` 中运行 `cargo test --locked --no-default-features`，验证计时、存储、流水和统计。
- [0.1.6 发布说明](doc/1202_Findo_0.1.6_发布说明.md)
- [产品需求](doc/1128_FineDO_PRD.md) · [总体设计](doc/1128_FineDO_Overall_Architecture.md)
