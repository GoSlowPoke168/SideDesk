# Removes SideDesk for this user. Your project files are not touched.
$ErrorActionPreference = 'Stop'
$setup = "$env:LOCALAPPDATA\Programs\SideDesk\unins000.exe"
if (Test-Path $setup) { Start-Process $setup; return }
if (Get-Process SideDesk, SideDeskEngine -ErrorAction Ignore) { throw 'Turn the agent desktop and Linux off, close SideDesk, then run this again.' }
if (Get-Process SideDeskCli -ErrorAction Ignore) { throw 'Close the AI tool sessions that are connected to SideDesk, then run this again.' }
$app = "$env:LOCALAPPDATA\Programs\SideDesk"
$cli = "$app\engine\SideDeskCli.exe"
if (Test-Path $cli) {
    & $cli down
    & $cli down linux
    if ($LASTEXITCODE) { throw 'Linux is still on. Turn it off in SideDesk, then run this again.' }
    & $cli disconnect all
    if ($LASTEXITCODE) { throw 'Some AI tools still point to SideDesk, as listed above. Remove "sidedesk" from their settings, then run this again.' }
    if ((Read-Host 'Also turn off the Windows child sessions setting that SideDesk used? It is harmless when left on. (y/n)') -eq 'y') { Start-Process $cli disable -Verb RunAs -Wait }
}

$ids = Get-ChildItem 'HKCU:\Software\Classes\AppUserModelId' -ErrorAction Ignore | Where-Object { "$($_.GetValue('IconUri'))$($_.GetValue('DisplayName'))" -match 'SideDesk' }
foreach ($id in $ids) {
    $clsid = $id.GetValue('CustomActivator')
    if ($clsid) { Remove-Item "HKCU:\Software\Classes\CLSID\$clsid" -Recurse -ErrorAction Ignore }
    Remove-Item "HKCU:\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\$($id.PSChildName)" -Recurse -ErrorAction Ignore
    Remove-Item $id.PSPath -Recurse
}
# Only Windows PowerShell can reach the Windows Hello key; without the files removed below it opens nothing.
powershell.exe -NoProfile -Command {
    try {
        Add-Type -AssemblyName System.Runtime.WindowsRuntime
        $wait = [WindowsRuntimeSystemExtensions].GetMethod('AsTask', [type[]]@([Windows.Foundation.IAsyncAction, Windows.Foundation, ContentType = WindowsRuntime]))
        $delete = [Windows.Security.Credentials.KeyCredentialManager, Windows.Security.Credentials, ContentType = WindowsRuntime]::DeleteAsync('SideDesk')
        $null = $wait.Invoke($null, @($delete)).Wait(10000)
    } catch { }
}

foreach ($path in "$([Environment]::GetFolderPath('Programs'))\SideDesk.lnk", $app, "$env:LOCALAPPDATA\SideDesk") {
    if (Test-Path $path) { Remove-Item $path -Recurse -Force }
}
'SideDesk is removed. Copies of settings files it changed are still next to them, named .bak-sidedesk.'
if (Get-ChildItem 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss' -ErrorAction Ignore | Where-Object { $_.GetValue('DistributionName') -eq 'SideDesk' }) {
    'The Linux called "SideDesk" is still in WSL, since it may hold your files. To delete it with everything in it: wsl --unregister SideDesk'
}
