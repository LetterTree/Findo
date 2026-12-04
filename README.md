# Findo

<img src="src/ui/assets/findo-icon.svg" width="64" height="64" alt="Findo 三段式狗牌图标">

Findo 是一款 Windows 桌面应用，把待办、时间记录和复盘放在一起。到提醒时间时，回想一下刚才做了什么，选出相关任务，再拖动分隔条分配时间。任务、备注和时间流水保存在本机的 SQLite 数据库中。

## 名字和图标

Findo 把 **Find** 和 **Do** 叠在一个 `d` 上，呼应「看看时间花在哪儿了」。发音让人想到常见的小狗名 Fido，所以图标做成一枚狗牌。牌身的三块色片对应确认窗里用分隔条切开的时间。鼠标移到顶栏品牌上时，狗牌会绕挂孔轻摆一下。

## 主要功能

- **工作确认**按设定间隔弹出。晚一点回来确认时，可以一次分配实际过去的整段时间。支持多选已有任务、临时新建任务、记录休息和备注，也可以顺手勾选任务完成。
- 在**今日概览**查看当前区间、各时段用时、全天时间去向和待办摘要。悬停「预览」可在浮窗里查看完整待办，首页布局保持原样。柱宽随窗口自动调整。
- 在**任务看板**给任务加标签、查看累计耗时并标记完成。**时间流水**支持补录和编辑历史时段，也可查看某个任务的完整记录。
- 在**时间统计**按日、周、月查看用时，图表可按任务类别或具体任务拆分。覆盖本地凌晨 `04:00` 的时段只扣除其中的休息。CSV 报表保留完整记录，供阅读和留存。
- 在**本地数据**中导出 `.findo` 文件备份全部任务、标签及历史流水，也可从该格式恢复数据。恢复前必须保存旧数据的 `.findo` 备份。
- **桌面设置**支持确认窗置顶、托盘驻留和开机自启。提醒默认静音，计时可以暂停，确认可以稍后处理。

## 界面截图

以下截图使用演示数据。

### 今日概览

![默认大小的工作台显示顶部导航、当前计时、时段柱图、时间去向和待办任务](doc/screenshots/1203_today.png)

![今日概览的待办预览浮窗按状态显示完整任务列表](doc/screenshots/1204_today_task_preview.png)

### 任务看板

![任务看板根据任务数量与窗口宽度自动分配列数](doc/screenshots/1204_task_board.png)

### 工作确认

![工作确认窗中选了两个任务和休息，可拖动分隔条改变时长](doc/screenshots/1203_confirmation.png)

### 时间统计

![时间统计日视图显示按类别拆分的时段柱图与白底汇总卡](doc/screenshots/1203_statistics.png)

## 安装与运行

Findo 面向 **Windows x64**，运行需要 Microsoft Edge WebView2 Runtime。

### 免安装版

从 [GitHub 下载最新版 Findo.exe](https://github.com/LetterTree/Findo/releases/latest/download/Findo.exe)，双击即可运行。使用开机自启时，先把程序放到固定目录，再保存自启设置。

### 从源码安装

在 Windows 上安装 Node.js 22.18 或更新版本、Rust MSVC 工具链和 Visual Studio C++ 构建工具。下载并解压源码后，在项目根目录运行下面的命令。[源码版本](https://github.com/LetterTree/Findo/tags)

```powershell
npm ci
npm run tauri build
```

生成的 NSIS 安装包位于 `src-tauri/target/release/bundle/nsis/`，双击安装包即可安装。

升级时，先从托盘退出旧版，再打开新版。任务和时间记录可以接着用，备份入口在应用设置中。

## 开发与测试

应用使用 Tauri 2、React、TypeScript 和 SQLite。安装好构建工具后，在项目根目录启动桌面开发版。

```powershell
npm ci
npm run tauri dev
```

- `npm run dev` 可用演示数据在浏览器中预览，访问 `/?window=confirmation` 可单独预览确认窗。
- `npm test` 运行前端分配与数据库迁移测试。
- 在 `src-tauri` 中运行 `cargo test --locked --no-default-features`，验证计时、存储、流水和统计。
- [Windows 固定开机启动](doc/1203_Windows_固定开机启动.md)
- [Findo 文件协议](doc/1204_Findo_文件协议.md)
- [0.2.0 发布说明](doc/1204_Findo_0.2.0_发布说明.md)
- [0.1.9 发布说明](doc/1204_Findo_0.1.9_发布说明.md)
- [0.1.8 发布说明](doc/1204_Findo_0.1.8_发布说明.md)
- [0.1.7 发布说明](doc/1203_Findo_0.1.7_发布说明.md)
- [0.1.6 发布说明](doc/1202_Findo_0.1.6_发布说明.md)

## 许可

Findo 源码公开，采用 [PolyForm Noncommercial 1.0.0](LICENSE)。在条款允许的范围内，可出于非商用目的使用、修改和分享。其他商业使用须另行取得权利人授权。条款也明确允许符合定义的教育机构、慈善组织等机构使用。第三方依赖继续遵循各自的许可证。
