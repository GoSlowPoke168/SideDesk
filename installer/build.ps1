# Builds SideDesk and dist\SideDesk-Setup.exe. -Test makes a separate copy to try the wizard with; -NoBuild uses the publish folder as it is.
param([switch]$Test, [switch]$NoBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
if (-not $NoBuild) { & "$root\install.ps1" -BuildOnly }
$iscc = "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Install Inno Setup 6 (6.7 or newer, not 7) from https://jrsoftware.org/isdl.php, then run this again.' }
& $iscc /Qp $(if ($Test) { '/DTest' }) "$PSScriptRoot\sidedesk.iss"
if ($LASTEXITCODE) { throw 'building the installer failed' }
