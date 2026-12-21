$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$sig = @"
using System;
using System.Runtime.InteropServices;
public struct RECT { public int Left, Top, Right, Bottom; }
public class M {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
}
"@
Add-Type -TypeDefinition $sig

Start-Process explorer.exe -ArgumentList "/select,`"C:\Users\Administrator\AppData\Local\Temp\jyzip-e2e\src\hello.txt`""
Start-Sleep -Seconds 4

$proc = Get-Process explorer | Where-Object { $_.MainWindowTitle -eq "src" } | Select-Object -First 1
if (-not $proc) { Write-Output "NO-WINDOW"; exit 1 }
$h = $proc.MainWindowHandle
if ($h -eq [IntPtr]::Zero) { Write-Output "NO-HANDLE"; exit 1 }
$r = New-Object RECT
$null = [M]::GetWindowRect($h, [ref]$r)
Write-Output "WINDOW $($r.Left),$($r.Top) - $($r.Right),$($r.Bottom)"
$null = [M]::SetForegroundWindow($h)
Start-Sleep -Milliseconds 500

# 第一行列表项（空目录 文件夹），相对窗口左上角偏移
$x = $r.Left + 260
$y = $r.Top + 242
Write-Output "CLICK-AT $x,$y"
$null = [M]::SetCursorPos($x, $y)
Start-Sleep -Milliseconds 300
[M]::mouse_event(0x0008, 0, 0, 0, [UIntPtr]::Zero)
[M]::mouse_event(0x0010, 0, 0, 0, [UIntPtr]::Zero)
Start-Sleep -Seconds 2

$bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap($bounds.Width, $bounds.Height)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen(0, 0, 0, 0, $bmp.Size)
$bmp.Save("C:\Users\Administrator\AppData\Local\Temp\jyzip-menu-test.png", [System.Drawing.Imaging.ImageFormat]::Png)
$g.Dispose(); $bmp.Dispose()
Write-Output "SAVED"
