# Builds SideDesk and installs it for this user. Turn the agent desktop and Linux off first.
param([switch]$BuildOnly)
$ErrorActionPreference = 'Stop'
$busy = 'Turn the agent desktop and Linux off, close SideDesk, then run this again.'
$target = "$env:LOCALAPPDATA\Programs\SideDesk"
function Test-Running { [bool](Get-Process SideDesk, SideDeskEngine -ErrorAction Ignore | Where-Object Path -like "$target\*") }
if (-not $BuildOnly -and (Test-Running)) { throw $busy }
$dotnet = "$env:LOCALAPPDATA\Microsoft\dotnet\dotnet.exe", (Get-Command dotnet -ErrorAction Ignore).Source, "$env:ProgramFiles\dotnet\dotnet.exe" |
    Where-Object { $_ -and (Test-Path $_) -and ((& $_ --list-sdks) -match '^10\.') } | Select-Object -First 1
$cargo = (Get-Command cargo -ErrorAction Ignore).Source, "$env:USERPROFILE\.cargo\bin\cargo.exe" | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $cargo) { throw 'SideDesk needs Rust to build. Install it from https://rustup.rs, then run this again.' }
if (-not $dotnet) { throw 'SideDesk needs the .NET 10 SDK to build. Install it from https://dotnet.microsoft.com/download/dotnet/10.0, then run this again.' }
$out = "$PSScriptRoot\publish"

if (Test-Path $out) { Remove-Item $out -Recurse -Force }
& $dotnet publish "$PSScriptRoot\src\SideDesk" -c Release -r win-x64 --self-contained true -o $out -v q --nologo
if ($LASTEXITCODE) { throw 'building SideDesk failed' }
# Cargo reads its settings from the folder it runs in.
Push-Location "$PSScriptRoot\rust"
try { & $cargo build --release --locked --quiet } finally { Pop-Location }
if ($LASTEXITCODE) { throw 'building the engine failed' }
New-Item -ItemType Directory -Force "$out\engine" | Out-Null
Copy-Item "$PSScriptRoot\rust\target\release\SideDeskEngine.exe", "$PSScriptRoot\rust\target\release\SideDeskCli.exe" "$out\engine"
if ($BuildOnly) { return }

if (Test-Running) { throw $busy }
# Agents that are connected keep SideDeskCli.exe open; a renamed file can still be replaced.
Get-ChildItem $target -Recurse -File -Exclude unins0* -ErrorAction Ignore | ForEach-Object {
    $file = $_.FullName
    try { Remove-Item $file -Force } catch { if ($file -notlike '*.old') { Move-Item $file "$file.$([guid]::NewGuid().ToString('N')).old" } }
}
New-Item -ItemType Directory -Force $target | Out-Null
Copy-Item "$out\*" $target -Recurse -Force

$link = (New-Object -ComObject WScript.Shell).CreateShortcut("$([Environment]::GetFolderPath('Programs'))\SideDesk.lnk")
$link.TargetPath = "$target\SideDesk.exe"
$link.WorkingDirectory = $target
$link.Save()

$cli = "$target\engine\SideDeskCli.exe"
"Installed in $target. AI tools on this PC:"
# Tools that were connected before stay so, since the path is the same.
& $cli connect
"Or use Connect in the app. Restart a tool's open sessions after connecting it."
