# The words in the picture %RBX_PICTURE%, by the reader that is in Windows. No double quotes in here: the whole text is one argument.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null = [Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime]
$null = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime]
$null = [Windows.Graphics.Imaging.BitmapDecoder, Windows.Graphics, ContentType = WindowsRuntime]
$task = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
} | Select-Object -First 1
function Await($what, $type) {
    $one = $task.MakeGenericMethod($type).Invoke($null, @($what))
    if (-not $one.Wait(9000)) { throw 'too slow' }
    $one.Result
}
$file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($env:RBX_PICTURE)) ([Windows.Storage.StorageFile])
$bytes = Await ($file.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
$picture = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($bytes)) ([Windows.Graphics.Imaging.BitmapDecoder])
$dots = Await ($picture.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
$reader = [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()
(Await ($reader.RecognizeAsync($dots)) ([Windows.Media.Ocr.OcrResult])).Text
