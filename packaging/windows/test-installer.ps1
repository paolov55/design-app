# Installs silently, checks files and file association, uninstalls, checks that
# nothing is left. Changes the current user's registry: meant for CI.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'

function Assert($condition, $message) {
    if (-not $condition) { throw "FAILED: $message" }
    Write-Host "ok: $message"
}

$dir = Join-Path $env:LOCALAPPDATA 'Programs/Kinwell Design'
$classes = 'HKCU:\Software\Classes'
$uninstall = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Kinwell Design'

$p = Start-Process (Resolve-Path $Setup) -ArgumentList '/S' -Wait -PassThru
Assert ($p.ExitCode -eq 0) 'installer exit code is 0'
Assert (Test-Path "$dir/kinwell-design.exe") 'kinwell-design.exe installed'
Assert (Test-Path "$dir/licenses/U2-Netp-LICENSE.txt") 'licence texts installed'
Assert (Test-Path "$dir/licenses/Third-party-licenses.txt") 'library notices installed'
foreach ($ext in '.kinwell', '.tandem') {
    Assert ((Get-ItemProperty "$classes\$ext").'(default)' -eq 'KinwellDesign.Document') "$ext points to Kinwell Design"
}
$command = (Get-ItemProperty "$classes\KinwellDesign.Document\shell\open\command").'(default)'
Assert ($command -eq "`"$((Resolve-Path "$dir/kinwell-design.exe").Path)`" `"%1`"") "open command is $command"
Assert (Test-Path $uninstall) 'uninstall entry present'

# NSIS copies the uninstaller to a temporary folder and returns at once unless
# told where it was installed with _?=, which also leaves uninstall.exe behind.
$p = Start-Process "$dir/uninstall.exe" -ArgumentList '/S', "_?=$((Resolve-Path $dir).Path)" -Wait -PassThru
Assert ($p.ExitCode -eq 0) 'uninstaller exit code is 0'
Assert (-not (Test-Path "$dir/kinwell-design.exe")) 'kinwell-design.exe removed'
Assert (-not (Test-Path "$dir/licenses")) 'licence texts removed'
Assert (-not (Test-Path "$classes\KinwellDesign.Document")) 'file type removed'
foreach ($ext in '.kinwell', '.tandem') {
    Assert (-not (Test-Path "$classes\$ext")) "$ext key removed"
}
Assert (-not (Test-Path $uninstall)) 'uninstall entry removed'
Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
