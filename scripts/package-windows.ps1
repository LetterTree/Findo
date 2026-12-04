# Windows 免安装包入口。构建或接收 Findo.exe，并更新仓库内的固定启动文件。
param([string]$SourceExe)

$ErrorActionPreference = 'Stop'
$repository = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$currentFolder = Join-Path $repository 'release\current'
$currentExe = Join-Path $currentFolder 'Findo.exe'

if (!$SourceExe) {
    Push-Location -LiteralPath $repository
    try {
        npm.cmd run tauri -- build --no-bundle --target x86_64-pc-windows-msvc
        if ($LASTEXITCODE -ne 0) { throw 'Findo 构建失败。' }
        $SourceExe = Join-Path $repository 'src-tauri\target\x86_64-pc-windows-msvc\release\Findo.exe'
    } finally {
        Pop-Location
    }
}

$source = Get-Item -LiteralPath $SourceExe
if ($source.PSIsContainer -or $source.VersionInfo.ProductName -ne 'Findo') {
    throw '请选择已打包的 Findo.exe。'
}

[IO.Directory]::CreateDirectory($currentFolder) | Out-Null
$stagedExe = Join-Path $currentFolder ('Findo-' + [guid]::NewGuid().ToString('N') + '.tmp')
try {
    # 先复制完整文件，再在同一个目录里替换，避免开机项读到只写了一半的文件。
    [IO.File]::Copy($source.FullName, $stagedExe)
    if ([IO.File]::Exists($currentExe)) {
        [IO.File]::Replace($stagedExe, $currentExe, [NullString]::Value)
    } else {
        [IO.File]::Move($stagedExe, $currentExe)
    }
} catch [System.IO.IOException] {
    throw "更新固定启动文件失败。请从托盘退出 Findo 后重试。$($_.Exception.Message)"
} finally {
    [IO.File]::Delete($stagedExe)
}
Write-Output "已更新 $currentExe"
