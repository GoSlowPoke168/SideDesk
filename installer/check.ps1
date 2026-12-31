# Installs an old SideDesk, lets it update itself to the new one, then uninstalls it. Only for a machine that is thrown away.
param([Parameter(Mandatory)][string]$Old, [Parameter(Mandatory)][string]$New)
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'This removes SideDesk and its settings, so it only runs on GitHub.' }
$Old, $New = (Resolve-Path $Old).Path, (Resolve-Path $New).Path
$app = "$env:LOCALAPPDATA\Programs\SideDesk"
$cli = "$app\engine\SideDeskCli.exe"
$data = "$env:LOCALAPPDATA\SideDesk"
$cursor = "$env:USERPROFILE\.cursor\mcp.json"
$link = "$([Environment]::GetFolderPath('Programs'))\SideDesk.lnk"
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing, System.Windows.Forms
$ui = [Windows.Automation.AutomationElement]

function Test-That([string]$what, [scriptblock]$is, [int]$seconds = 0) {
    $until = (Get-Date).AddSeconds($seconds)
    while (-not (& $is)) { if ((Get-Date) -ge $until) { Save-Screen 'failed'; throw "NOT TRUE: $what" }; Start-Sleep -Milliseconds 300 }
    "ok: $what"
}
function Save-Screen([string]$name) {
    $size = [Windows.Forms.SystemInformation]::VirtualScreen
    $picture = [Drawing.Bitmap]::new($size.Width, $size.Height)
    [Drawing.Graphics]::FromImage($picture).CopyFromScreen(0, 0, 0, 0, $picture.Size)
    $picture.Save("$PSScriptRoot\..\dist\$name.png")
}
function Find-Named([string]$name) {
    $window = $ui::RootElement.FindFirst('Children', [Windows.Automation.PropertyCondition]::new($ui::NameProperty, 'SideDesk'))
    if ($window) { $window.FindFirst('Descendants', [Windows.Automation.PropertyCondition]::new($ui::NameProperty, $name)) }
}
function Invoke-Named([string]$name) { (Find-Named $name).GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke() }
function Get-Installed { (Get-Item "$app\SideDesk.exe").VersionInfo.ProductVersion }
function Start-Helper {
    $start = [Diagnostics.ProcessStartInfo]::new($cli, 'mcp')
    $start.RedirectStandardInput = $start.RedirectStandardOutput = $true
    [Diagnostics.Process]::Start($start)
}

$version = (Get-Item $New).VersionInfo.ProductVersion.Trim()
Start-Process $Old '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART' -Wait
Test-That 'the old version is installed' { (Get-Installed) -eq '0.0.1' }
Test-That 'it is in the Start menu' { Test-Path $link }
New-Item -ItemType Directory -Force (Split-Path $cursor) | Out-Null
& $cli connect cursor
Test-That 'an AI tool is connected' { (Get-Content $cursor -Raw) -match 'SideDeskCli' }
$helper = Start-Helper

# Stands in for GitHub.
$server = Start-Job -ArgumentList $New, $version {
    param($file, $version)
    $listener = [Net.HttpListener]::new()
    $listener.Prefixes.Add('http://localhost:8123/')
    $listener.Start()
    $notes = "Checked by a machine.`n`n## New`n`n- **It updates itself.** Really.`n`n## Download"
    $release = @{ tag_name = "v$version"; html_url = 'https://example.com'; body = $notes; assets = @(@{ name = 'SideDesk-Setup.exe'; browser_download_url = 'http://localhost:8123/setup'
                digest = 'sha256:' + (Get-FileHash $file -Algorithm SHA256).Hash.ToLower() }) } | ConvertTo-Json -Depth 5
    while ($true) {
        $context = $listener.GetContext()
        $bytes = if ($context.Request.Url.AbsolutePath -eq '/setup') { [IO.File]::ReadAllBytes($file) } else { [Text.Encoding]::UTF8.GetBytes($release) }
        $context.Response.ContentLength64 = $bytes.Length
        $context.Response.OutputStream.Write($bytes, 0, $bytes.Length)
        $context.Response.Close()
    }
}
$env:SIDEDESK_TEST_UPDATE_URL = 'http://localhost:8123/releases'
Start-Process "$app\SideDesk.exe"
Test-That 'SideDesk finds the update' { Find-Named 'Update SideDesk' } 90
Invoke-Named 'Update SideDesk'
Test-That 'it offers the update' { Find-Named 'Update now' } 20
Save-Screen 'offer'
Invoke-Named 'Update now'
Test-That 'the new version is installed' { (Test-Path "$app\SideDesk.exe") -and (Get-Installed) -eq $version } 120
Test-That 'SideDesk opens again and says what is new' { Find-Named "What's new in SideDesk $version" } 60
Save-Screen 'news'
Start-Sleep 15
Test-That 'it stays open' { Find-Named "What's new in SideDesk $version" }
Test-That 'a chat that was open keeps its helper' { -not $helper.HasExited }
Test-That 'the AI tool is still connected' { (Get-Content $cursor -Raw) -match 'SideDeskCli' }
$second = Start-Helper
Remove-Job $server -Force

Start-Process "$app\unins000.exe" '/VERYSILENT /SUPPRESSMSGBOXES /DELETEDATA=1' -Wait
Test-That 'the program is gone' { -not (Test-Path $app) } 30
Test-That 'its settings are gone' { -not (Test-Path $data) } 10
Test-That 'the Start menu link is gone' { -not (Test-Path $link) }
Test-That 'the AI tool is disconnected' { (Get-Content $cursor -Raw) -notmatch 'SideDeskCli' }
Test-That 'nothing of it runs' { $helper.HasExited -and $second.HasExited -and -not (Get-Process SideDesk* -ErrorAction Ignore) }
Test-That 'its notifications are gone' { -not (Get-ChildItem HKCU:\Software\Classes\AppUserModelId -ErrorAction Ignore | Where-Object { "$($_.GetValue('IconUri'))$($_.GetValue('DisplayName'))" -match 'SideDesk' }) }
Test-That 'Windows no longer lists it' { -not (Get-ChildItem HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall | Where-Object { $_.GetValue('DisplayName') -eq 'SideDesk' }) }
