param([Parameter(Mandatory=$true)][string]$Name, [long]$Window=3803042)
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class M7WindowCapture {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
}
"@
$rect = New-Object M7WindowCapture+RECT
if (-not [M7WindowCapture]::GetWindowRect([IntPtr]$Window, [ref]$rect)) { throw 'GetWindowRect failed' }
$width=$rect.Right-$rect.Left; $height=$rect.Bottom-$rect.Top
if ($width -le 0 -or $height -le 0) { throw "Invalid Forge window bounds: $width x $height" }
$bitmap=New-Object System.Drawing.Bitmap($width,$height)
$graphics=[System.Drawing.Graphics]::FromImage($bitmap)
try { $graphics.CopyFromScreen($rect.Left,$rect.Top,0,0,$bitmap.Size,[System.Drawing.CopyPixelOperation]::SourceCopy); $path=Join-Path $PSScriptRoot ($Name+'.png'); $bitmap.Save($path,[System.Drawing.Imaging.ImageFormat]::Png); Write-Output "Captured window $Window ($width x $height) -> $path" }
finally { $graphics.Dispose(); $bitmap.Dispose() }
