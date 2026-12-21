$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$sig = @"
using System;
using System.Runtime.InteropServices;
public class K {
  [DllImport("user32.dll")] public static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, UIntPtr dwExtra);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
}
"@
Add-Type -TypeDefinition $sig

Start-Process explorer.exe -ArgumentList "/select,`"C:\Users\Administrator\AppData\Local\Temp\jyzip-e2e\src\hello.txt`""
Start-Sleep -Seconds 4

$proc = Get-Process explorer | Where-Object { $_.MainWindowTitle -eq "src" } | Select-Object -First 1
if (-not $proc) { Write-Output "NO-WINDOW"; exit 1 }
$null = [K]::SetForegroundWindow($proc.MainWindowHandle)
Start-Sleep -Milliseconds 800

# Shift+F10 打开选中文件（hello.txt）的右键菜单
[K]::keybd_event(0x10, 0, 0, [UIntPtr]::Zero)
[K]::keybd_event(0x79, 0, 0, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 80
[K]::keybd_event(0x79, 0, 2, [UIntPtr]::Zero)
[K]::keybd_event(0x10, 0, 2, [UIntPtr]::Zero)
Start-Sleep -Seconds 2

$bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap($bounds.Width, $bounds.Height)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen(0, 0, 0, 0, $bmp.Size)
$bmp.Save("C:\Users\Administrator\AppData\Local\Temp\jyzip-menu-test.png", [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
Write-Output "SAVED"
