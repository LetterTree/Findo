# Windows 固定开机启动

Windows 开机启动仓库内的 `release/current/Findo.exe`。在这台电脑上，仓库位置是 `D:\work\Findo`。自行打开时也可以直接用这个文件。

在 Windows 上安装好 README 列出的构建工具后，先从托盘退出 Findo，再在仓库根目录运行 `npm run package:windows`。打包成功后，这条命令会更新开机使用的文件。

如果已经从其他构建环境打好了包，可以在仓库根目录指定产物。以下命令中的 `路径\Findo.exe` 换成实际路径。

```powershell
npm run package:windows -- -SourceExe '路径\Findo.exe'
```
