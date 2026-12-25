# Installs Kinwell Design, starts it with the example design and takes a picture of its
# window. Fails if the app does not open a window or does not stay open. Meant
# for CI: it installs into the current user's profile.
param(
    [Parameter(Mandatory)][string]$Setup,
    [string]$Out = 'dist/screenshots'
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path

# Hosted runners start at 1024x768, smaller than the app's smallest window.
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null }
catch { Write-Warning "Could not change the resolution: $_" }

$install = Start-Process (Resolve-Path $Setup) -ArgumentList '/S' -Wait -PassThru
if ($install.ExitCode -ne 0) { throw "Installer exit code $($install.ExitCode)" }
$dir = Join-Path $env:LOCALAPPDATA 'Programs/Kinwell Design'

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class Win32 {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window, int command);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
}
'@

$app = Start-Process "$dir/kinwell-design.exe" -ArgumentList '--sample' -PassThru `
    -RedirectStandardError "$Out/windows-errors.txt" -RedirectStandardOutput "$Out/windows-output.txt"
try {
    for ($i = 0; $i -lt 60 -and $app.MainWindowHandle -eq 0; $i++) {
        Start-Sleep 1
        $app.Refresh()
        if ($app.HasExited) { break }
    }
    Start-Sleep 15
    $app.Refresh()
    if ($app.HasExited) {
        Get-Content "$Out/windows-errors.txt" | Write-Host
        throw "Kinwell Design closed by itself with exit code $($app.ExitCode)"
    }
    if ($app.MainWindowHandle -eq 0) { throw 'Kinwell Design is running but has no window' }
    Write-Host "Window title: $($app.MainWindowTitle)"

    [Win32]::ShowWindow($app.MainWindowHandle, 3) | Out-Null # maximize
    [Win32]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    Start-Sleep 5
    $rect = New-Object Win32+Rect
    [Win32]::GetWindowRect($app.MainWindowHandle, [ref]$rect) | Out-Null
    $screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $window = [System.Drawing.Rectangle]::FromLTRB($rect.Left, $rect.Top, $rect.Right, $rect.Bottom)
    $window.Intersect($screen)
    Write-Host "Screen $($screen.Width)x$($screen.Height), window $($window.Width)x$($window.Height)"

    $image = New-Object System.Drawing.Bitmap $window.Width, $window.Height
    $graphics = [System.Drawing.Graphics]::FromImage($image)
    $graphics.CopyFromScreen($window.Location, [System.Drawing.Point]::Empty, $window.Size)
    $image.Save("$Out/windows.png", [System.Drawing.Imaging.ImageFormat]::Png)
    $graphics.Dispose()
    $image.Dispose()
}
finally {
    if (-not $app.HasExited) { Stop-Process -Id $app.Id -Force; $app.WaitForExit() }
    Get-Content "$Out/windows-errors.txt" -ErrorAction SilentlyContinue | Write-Host
}
