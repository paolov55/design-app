# Turns the picture at KINWELL_FROM into a JPEG at KINWELL_TO, or into a PNG
# when KINWELL_PNG is set.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationCore
$from = [IO.File]::OpenRead($env:KINWELL_FROM)
$photo = [Windows.Media.Imaging.BitmapDecoder]::Create($from,
    [Windows.Media.Imaging.BitmapCreateOptions]::PreservePixelFormat,
    [Windows.Media.Imaging.BitmapCacheOption]::OnLoad)
if ($env:KINWELL_PNG) {
    $encoder = New-Object Windows.Media.Imaging.PngBitmapEncoder
} else {
    $encoder = New-Object Windows.Media.Imaging.JpegBitmapEncoder
    $encoder.QualityLevel = 92
}
$encoder.Frames.Add($photo.Frames[0])
$to = [IO.File]::Create($env:KINWELL_TO)
$encoder.Save($to)
$to.Close()
$from.Close()
