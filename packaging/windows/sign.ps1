# Signs one file with the command in WINDOWS_SIGN_COMMAND, where {file} stands
# for the file path. Any signing service with a command line tool fits.
# Does nothing when the variable is empty. See docs/SIGNING.md.
param([Parameter(Mandatory)][string]$File)
$ErrorActionPreference = 'Stop'

if (-not $env:WINDOWS_SIGN_COMMAND) { return }
$command = $env:WINDOWS_SIGN_COMMAND.Replace('{file}', "`"$File`"")
$global:LASTEXITCODE = 0
Invoke-Expression $command
if ($LASTEXITCODE -ne 0) { throw "Signing failed for $File (exit $LASTEXITCODE)" }
