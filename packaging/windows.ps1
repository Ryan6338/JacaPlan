param(
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version,
    [switch]$TestInstall
)
$ErrorActionPreference = 'Stop'
$compiler = @(${env:ProgramFiles(x86)}, $env:ProgramFiles) |
    ForEach-Object { Join-Path $_ 'Inno Setup 6\ISCC.exe' } |
    Where-Object { Test-Path $_ -PathType Leaf } | Select-Object -First 1
if (-not $compiler) { $compiler = (Get-Command ISCC.exe -CommandType Application).Source }
& $compiler "/DAppVersion=$Version" "$PSScriptRoot\windows.iss"
if ($LASTEXITCODE -ne 0) { throw 'Inno Setup compilation failed' }

if ($TestInstall) {
    # Only run the install and removal test on a disposable Windows runner.
    $base = "$PSScriptRoot\..\dist\jacaplan-$Version-windows-x86_64"
    $dir = Join-Path $env:LOCALAPPDATA 'Programs\JacaPlan'
    $shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'JacaPlan.lnk'
    $command = 'HKCU:\Software\Classes\JacaPlan.Project\shell\open\command'
    if ((Test-Path $dir) -or (Test-Path $shortcut) -or (Test-Path $command)) {
        throw 'Test requires a clean profile'
    }
    $flags = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART'
    $setup = Start-Process "$base-setup.exe" -ArgumentList $flags -PassThru -Wait
    if ($setup.ExitCode -ne 0) { throw 'Install failed' }
    $installed = "$dir\jacaplan.exe"
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
    if ($link.TargetPath -ne $installed -or
        (Get-Item $command).GetValue('') -ne ('"{0}" "%1"' -f $installed) -or
        (Get-FileHash $installed).Hash -ne (Get-FileHash "$base.exe").Hash) {
        throw 'Invalid installed binary, Start menu shortcut or project association'
    }
    $uninstall = Start-Process "$dir\unins000.exe" -ArgumentList $flags -PassThru -Wait
    if ($uninstall.ExitCode -ne 0 -or (Test-Path $installed) -or
        (Test-Path $shortcut) -or (Test-Path $command)) {
        throw 'Uninstall failed'
    }
}
