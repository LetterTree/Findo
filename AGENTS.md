# Findo 开发指南

## 项目与工作位置

- Findo 把待办、时间记录和复盘放在一个桌面应用里。技术栈是 Tauri 2、React、TypeScript 和 SQLite。当前发布 Windows x64 版，界面和业务规则应尽量跨平台。数据目前保存在本机。
- 远程仓库是 `git@github.com:LetterTree/Findo.git`，默认分支是 `main`。这台电脑以 `D:\work\Findo` 为开发目录，WSL 中对应 `/mnt/d/work/Findo`。原 C 盘仓库留作旧工作区备份。开始前用 `git rev-parse --show-toplevel` 和 `git status --short -b` 确认改动落在正确位置。
- 用 GitHub Release 和本机 `release/current/Findo.exe` 的版本信息分别核对公开版和开机使用的版本。制作试用包时按实际产物核对功能。同版本号的试用包和公开包可能不同。
- Findo 使用 `LICENSE` 中的 PolyForm Noncommercial 1.0.0。发布时随产物提供许可正文或官方许可链接，第三方依赖沿用各自的许可证。

## 产品规则

- 确认页候选任务按最近一次确认用时的顺序展示，每次最多八项，搜索可查找其他未归档任务。完成满十四天的任务自动归档，归档保留历史及统计。
- CSV 只用于统计报表导出。完整数据备份与恢复统一使用 `.findo`（Protobuf + Zstd），导入前必须成功保存旧数据的 `.findo` 备份。用户设置和当前计时属于本机状态。协议细则见 `doc/1204_Findo_文件协议.md`，消息定义见 `src-tauri/proto/findo.proto`，实现见 `src-tauri/src/transfer.rs`。

- 提醒间隔只决定何时弹出确认窗。正常确认时按实际起止时间结算，点确认后立即开始下一段。逾期也可以一次分配整个时段，补录可覆盖任意长度的历史时段。
- 确认窗可多选已有任务，也可新建带标签的任务。每个任务最多一个标签，可写备注并勾选完成。用了时间的待开始任务转为进行中。休息可分配用时、可备注，始终是独立类型。界面统一用「未分配」表示未归属时间。
- 页面只显示分钟，不足一分钟向上取整。底层保留真实秒数。分配条只按分钟更新显示，活动段末端持续跟随当前时间。休息也占一个分配位置，可选项数最多等于时段显示的分钟数。
- 活动确认窗点叉和「稍后处理」走同一路径。当前段继续累计，从关闭时起再等一个提醒间隔。暂停时立即停止计时并打开固定时段确认，放弃确认时该段保留为未分配。异常退出时用最后的持久化检查点结算旧活动段，只有原先在计时才在重启时开启新区间。
- 「今日」显示当前区间、已确认时段的任务用时、时间去向、待办任务。提醒余量为设定间隔减当前区间已显示用时，最低为零。柱图每柱对应一个记录的时段，宽度随窗口调整。待办各组最多显示四条，组标题保持真实总数，超出的任务在悬停浮窗中查看。浮窗开合保持首页高度不变。
- 日统计复用分段柱图，周、月趋势按天堆叠，可按任务类型或具体任务查看。原始时段覆盖本地 `04:00` 时，仅在今日「时间去向」和统计口径中扣该段的休息。该段的任务和未分配用时继续计入。今日任务用时柱图、时间流水和导出保留原始记录。时间流水能按任务查看历史，悬停任务可看备注。
- 主窗口默认 `890 × 780`，最小 `880 × 540`。独立确认窗可置顶，默认静音，通过应用窗提醒。托盘左键打开主窗，右键打开菜单。应保留锁屏、休眠和重启后的计时恢复行为。顶栏在支持的窗宽内保持品牌、导航、计时和窗控尺寸稳定，白框滑动，切页立即响应并用 200 毫秒淡入。悬停品牌让狗牌轻摆，动效尊重系统的「减少动态效果」。各页面滚动条轨道透明、无箭头，停止滚动约 700 毫秒后隐藏。

## Findo 文件兼容性（新增特性必查）

- 设计新特性时先评估是否引入或改变持久化业务数据。涉及任务、标签、时间流水、分配、草稿及其关系时，必须同步设计 `.findo` 文件的存储和恢复方式，禁止遗漏新数据。
- 优先通过新的可选字段和稳定 ID 引用扩展 Protobuf 消息，为旧文件定义合理缺省值。字段编号及原有含义保持稳定，废弃编号不得复用。未来多级子任务可使用 `Task.parent_id`，具体扩展示例见协议细则。按真实特性需求增加字段。
- 兼容性要考虑两个方向。新软件应继续恢复旧文件。如果旧软件导入新版文件会造成重要信息丢失或业务语义变化，需要提升文件格式版本并明确拒绝不支持的版本，保留旧版本读入口。
- 实施时同步检查 SQLite 迁移、`src-tauri/proto/findo.proto`、Rust Prost 定义、导出与导入、引用校验、恢复事务及协议文档。修改草稿结构时也需考虑旧草稿的读取和迁移。
- 涉及持久化数据变化时，验收必须覆盖旧文件导入、当前格式导出再恢复、数据及关联一致性。涉及文件规模或读取路径时补充大数据性能回归，保持流式处理。纯界面特性检查是否影响持久化数据即可。

## 代码与资料入口

| 要改什么 | 从哪里找起 |
| --- | --- |
| 窗口、顶栏、样式 | `src/ui/App.tsx`、`src/ui/styles.css`、`src/ui/workspace.css`。全局滚动事件在 `src/main.tsx`。 |
| 今日、待办、分段柱图 | `src/ui/Today.tsx`、`src/ui/TodayTasks.tsx`、`src/ui/PeriodChart.tsx`。 |
| 确认窗、拖动分配 | `src/ui/Confirmation.tsx`、`src/ui/AllocationEditor.tsx`、`src/domain/allocation.ts`。实际提交和结算由 `src-tauri/src/timer.rs` 负责。 |
| 看板、流水、统计、设置 | `src/ui/Tasks.tsx`、`src/ui/Timeline.tsx`、`src/ui/Reports.tsx`、`src/ui/Settings.tsx`。统计与导出口径在 `src-tauri/src/reports.rs`。 |
| 前端与宿主交接 | `src/application/client.ts`、`src/ui/types.ts`、`src-tauri/src/commands.rs`。浏览器演示实现见 `src/application/preview.ts`。变更接口时同步检查调用方、类型、宿主与演示。 |
| 数据与桌面集成 | `src-tauri/src/db.rs` 管 SQLite 和迁移。`src-tauri/src/platform.rs` 管时钟、窗口、托盘、自启和恢复。窗口尺寸、产品版本、资源路径见 `src-tauri/tauri.conf.json`。 |
| 品牌与文档 | `src/ui/assets/`、`src-tauri/icons/`、`README.md`、`doc/screenshots/`。本机 `doc/1128_FineDO_PRD.md` 和 `doc/1128_FineDO_Overall_Architecture.md` 是早期背景，以本文件记录的后续产品决定为准。 |

## 开发与验证

- 从仓库根目录执行 `npm ci` 安装依赖。用 `npm run dev` 打开 `http://127.0.0.1:1420` 看演示数据，加 `/?window=confirmation` 单独看确认窗。装好 Rust MSVC、Visual Studio C++ 构建工具和 WebView2 后，可运行 `npm run tauri dev` 调试原生版。Node.js 使用 `22.18` 或更新版本。
- `npm run build` 做类型检查并生成 `dist/`。`npm test` 跑 `tests/` 的分配和迁移用例。在 `src-tauri/` 执行 `cargo test --locked --no-default-features` 跑宿主业务测试。原生窗口、托盘、自启需要在 Windows 单独核验。
- 本机的临时浏览器回归在 `tmp_tests/`，依赖 `playwright-core` 和 Chrome。生产前端构建后，可从根目录运行 `node --test tmp_tests/1202_findo_ui.mjs`。其他现成用例有 `1202_today_browser.mjs` 和 `1202_statistics_0400.mjs`。这些临时用例随本机工作区保留，其他检出目录可能没有。
- 原生测试使用调试版，启动前给 `FINEDO_TEST_DATA_DIR` 设置独立的绝对目录。正式版使用 Tauri 应用数据目录下的 `finedo.sqlite3`。测试、截图与备份验证用演示或隔离数据，避免改动用户已有记录或自启设置。截图要检查默认窗和最小窗，公开截图使用示例任务。

## 打包、开机启动与发布

- Windows 构建环境齐备时，从仓库根目录运行 `npm run package:windows`。已有构建产物时执行 `npm run package:windows -- -SourceExe '路径\Findo.exe'`。两种方式都会更新 `release/current/Findo.exe`。替换前从托盘退出 Findo，Windows 会锁住正在运行的程序文件。
- 本机开机项沿用 Windows 当前用户 `Run` 里的旧名称 `FineDO`，实际命令是 `"D:\work\Findo\release\current\Findo.exe" --autostart`。每次本地打包后，让固定位置接收选定的新包即可。应用内重新设置自启时，从固定位置打开程序，这个设置会登记当前运行文件的路径。`release/` 是本地输出目录。
- 有 Windows 正式构建环境时，`npm run tauri build` 还可生成 NSIS 安装包。此机也留有 WSL 交叉构建工具，见下一节。免安装包可用本机 `tmp_tests/1202_findo_release.mjs` 核对 x64、图标和嵌入的 `dist/` 资源，交付前检查程序版本。
- 用户明确要求提交或发布时再操作。提交格式参考 `git log`，例如 `发布 Findo 0.1.7，更新顶栏动效与默认窗口`。正式新版同步检查 `package.json`、`package-lock.json`、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock` 和 `src-tauri/tauri.conf.json` 的版本，再更新 README、发布说明和截图。公开发布用版本标签和 GitHub Release 附件，验证下载链接和文件校验值。

## 本机 WSL 工具链

工具还在原 Codex 工作区的 `work/` 下。本机 Windows 位置是 `%USERPROFILE%\Documents\Codex\2026-11-28\a-a-a-todolist\work`。`rust-linux/` 有 Rust 和 Cargo 缓存，`windows-build/` 有 `cargo xwin`、链接器和 Windows SDK 缓存。原 `work/finedo-check.sh` 和 `work/build-windows.sh` 会进入旧 C 盘源码路径，在 `D:\work\Findo` 开发时可按下方方式直接调用工具。先在 Windows 的新仓库根目录执行 `npm run build`，再在 `Ubuntu-24.04` 中执行：

```sh
# 将 <Windows 用户名> 换成本机用户目录名。
findo_tools='/mnt/c/Users/<Windows 用户名>/Documents/Codex/2026-11-28/a-a-a-todolist/work'
export RUSTUP_HOME="$findo_tools/rust-linux/rustup"
export CARGO_HOME="$findo_tools/rust-linux/cargo"
export PATH="$findo_tools/windows-build/bin:$findo_tools/windows-build/sys/usr/lib/llvm-20/bin:$CARGO_HOME/bin:$PATH"
export LD_LIBRARY_PATH="$findo_tools/windows-build/sys/usr/lib/x86_64-linux-gnu:$findo_tools/windows-build/sys/usr/lib/llvm-20/lib"
export XWIN_CACHE_DIR="$findo_tools/windows-build/cache"
cd /mnt/d/work/Findo/src-tauri
cargo test --offline --locked --no-default-features -j 2
cargo xwin build --target x86_64-pc-windows-msvc --release --offline --locked --features custom-protocol -j 2
```

Windows 产物在 `src-tauri/target/x86_64-pc-windows-msvc/release/Findo.exe`。回到 Windows 仓库根目录，用 `npm run package:windows -- -SourceExe 'src-tauri/target/x86_64-pc-windows-msvc/release/Findo.exe'` 更新固定启动文件。

## 协作约定

- 中文、说白话。改动聚焦当前需求，保留用户未提交的修改，删除前核对目标。设计优先复用已有逻辑，业务规则留在所属模块，能查询或推导的数据少做缓存和全局状态。
- 缺少关键实现信息时在对应位置标 `AITODO` 并记录原因。新增文档放 `doc/` 并加月日前缀，`AGENTS.md` 和 `README.md` 这类标准文件名除外。未要求入库的临时测试放 `tmp_tests/`。本机的全局 Git 忽略规则会匹配 `doc/*`，有提交授权时先确认该入库的文档和截图都能被 Git 找到。
