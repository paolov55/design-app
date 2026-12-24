# Installs silently, checks files and file association, uninstalls, checks that
# nothing is left. Changes the current user's registry: meant for CI.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'

function Assert($condition, $message) {
    if (-not $condition) { throw "FAILED: $message" }
    Write-Host "ok: $message"
}

$dir = Join-Path $env:LOCALAPPDATA 'Programs/Tandem'
$classes = 'HKCU:\Software\Classes'
$uninstall = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Tandem'

$p = Start-Process (Resolve-Path $Setup) -ArgumentList '/S' -Wait -PassThru
Assert ($p.ExitCode -eq 0) 'installer exit code is 0'
Assert (Test-Path "$dir/tandem.exe") 'tandem.exe installed'
Assert ((Get-ItemProperty "$classes\.tandem").'(default)' -eq 'Tandem.Document') '.tandem points to Tandem'
$command = (Get-ItemProperty "$classes\Tandem.Document\shell\open\command").'(default)'
Assert ($command -eq "`"$((Resolve-Path "$dir/tandem.exe").Path)`" `"%1`"") "open command is $command"
Assert (Test-Path $uninstall) 'uninstall entry present'

# NSIS copies the uninstaller to a temporary folder and returns at once unless
# told where it was installed with _?=, which also leaves uninstall.exe behind.
$p = Start-Process "$dir/uninstall.exe" -ArgumentList '/S', "_?=$((Resolve-Path $dir).Path)" -Wait -PassThru
Assert ($p.ExitCode -eq 0) 'uninstaller exit code is 0'
Assert (-not (Test-Path "$dir/tandem.exe")) 'tandem.exe removed'
Assert (-not (Test-Path "$classes\Tandem.Document")) 'file type removed'
Assert (-not (Test-Path "$classes\.tandem")) '.tandem key removed'
Assert (-not (Test-Path $uninstall)) 'uninstall entry removed'
Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
