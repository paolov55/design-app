# Turns the picture at KINWELL_FROM into a JPEG at KINWELL_TO.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationCore
$from = [IO.File]::OpenRead($env:KINWELL_FROM)
$photo = [Windows.Media.Imaging.BitmapDecoder]::Create($from,
    [Windows.Media.Imaging.BitmapCreateOptions]::PreservePixelFormat,
    [Windows.Media.Imaging.BitmapCacheOption]::OnLoad)
$jpeg = New-Object Windows.Media.Imaging.JpegBitmapEncoder
$jpeg.QualityLevel = 92
$jpeg.Frames.Add($photo.Frames[0])
$to = [IO.File]::Create($env:KINWELL_TO)
$jpeg.Save($to)
$to.Close()
$from.Close()
