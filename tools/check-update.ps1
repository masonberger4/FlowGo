# Installs FlowGo, starts it, and runs the installer again the way the app
# does to update itself (INSTALLER_ARGS in crates/flowgo-update). Fails unless
# the running FlowGo is closed and a new one is started. Run by CI on Windows.
param([Parameter(Mandatory)][string]$Installer)
$ErrorActionPreference = 'Stop'

$setup = (Resolve-Path $Installer).Path
Start-Process $setup -ArgumentList '/S' -Wait
$app = Join-Path $env:LOCALAPPDATA 'FlowGo\flowgo.exe'
if (-not (Test-Path $app)) { throw "FlowGo was not installed at $app" }

$old = Start-Process $app -PassThru
Start-Sleep -Seconds 5
if ($old.HasExited) { throw "FlowGo stopped by itself with exit code $($old.ExitCode)" }

Start-Process $setup -ArgumentList '/P', '/R', '/UPDATE'
$new = $null
foreach ($second in 1..60) {
  Start-Sleep -Seconds 1
  $new = Get-Process flowgo -ErrorAction SilentlyContinue | Where-Object Id -ne $old.Id
  if ($old.HasExited -and $new) { break }
}
if (-not $old.HasExited) { throw 'The installer did not close the running FlowGo' }
if (-not $new) { throw 'The installer did not start FlowGo again' }
Write-Output "FlowGo was updated and started again after $second seconds"
$new | Stop-Process
