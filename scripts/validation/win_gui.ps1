<#
.SYNOPSIS
  Real user input and screenshots for the manual Windows validation.

.DESCRIPTION
  Validation helper only (docs/validation/windows-validation.md). It sends
  real mouse and keyboard input through user32 and takes screenshots of the
  screen with System.Drawing. Coordinates are physical screen pixels: the
  process is made DPI aware, so they match the screenshot pixels.

  win_gui.ps1 shot <out.png> [<maxWidth>]   screenshot of the Blender window
  win_gui.ps1 screen <out.png>              screenshot of the whole screen
  win_gui.ps1 click <x> <y> [left|right|double]
  win_gui.ps1 move <x> <y>
  win_gui.ps1 drag <x1,y1> <x2,y2>        left-button drag, for a box select
  win_gui.ps1 keys <SendKeys string>        for example "{TAB}" or "^a"
  win_gui.ps1 type <text>                   types the text literally
  win_gui.ps1 focus                         brings the Blender window to the front
  win_gui.ps1 rect                          prints the Blender window rectangle
  win_gui.ps1 place <x,y,w,h>               restores the Blender window and moves it there
  win_gui.ps1 play <file.wav>               plays a WAV on the speakers and waits for its end
#>
param(
  [Parameter(Mandatory = $true, Position = 0)][string]$Command,
  [Parameter(Position = 1)][string]$A,
  [Parameter(Position = 2)][string]$B,
  [Parameter(Position = 3)][string]$C
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class U32 {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint x, uint y, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int ht, bool repaint);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
}
'@
[void][U32]::SetProcessDPIAware()

function Get-BlenderWindow {
  $p = Get-Process blender -ErrorAction SilentlyContinue |
    Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1
  if (-not $p) { throw 'no Blender window' }
  return $p.MainWindowHandle
}

function Get-Rect([IntPtr]$h) {
  $r = New-Object U32+RECT
  [void][U32]::GetWindowRect($h, [ref]$r)
  # A maximized window reaches a few pixels past the screen: clip to the screen.
  $s = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $l = [Math]::Max($r.L, $s.Left); $t = [Math]::Max($r.T, $s.Top)
  $rr = [Math]::Min($r.R, $s.Right); $b = [Math]::Min($r.B, $s.Bottom)
  return [System.Drawing.Rectangle]::FromLTRB($l, $t, $rr, $b)
}

function Save-Shot([System.Drawing.Rectangle]$rect, [string]$out, [int]$maxWidth) {
  $bmp = New-Object System.Drawing.Bitmap $rect.Width, $rect.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($rect.Location, [System.Drawing.Point]::Empty, $rect.Size)
  $g.Dispose()
  if ($maxWidth -gt 0 -and $bmp.Width -gt $maxWidth) {
    $h = [int]($bmp.Height * $maxWidth / $bmp.Width)
    $small = New-Object System.Drawing.Bitmap $maxWidth, $h
    $g2 = [System.Drawing.Graphics]::FromImage($small)
    $g2.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g2.DrawImage($bmp, 0, 0, $maxWidth, $h)
    $g2.Dispose(); $bmp.Dispose(); $bmp = $small
  }
  $bmp.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
  $bmp.Dispose()
  Write-Output ("{0} {1}x{2} at {3},{4}" -f $out, $rect.Width, $rect.Height, $rect.X, $rect.Y)
}

function Mouse([uint32]$flag) { [U32]::mouse_event($flag, 0, 0, 0, [UIntPtr]::Zero) }

switch ($Command) {
  'shot' {
    $max = 0; if ($B) { $max = [int]$B }
    Save-Shot (Get-Rect (Get-BlenderWindow)) $A $max
  }
  'screen' { Save-Shot ([System.Windows.Forms.Screen]::PrimaryScreen.Bounds) $A 0 }
  'rect' { Get-Rect (Get-BlenderWindow) }
  'focus' {
    $h = Get-BlenderWindow
    [void][U32]::ShowWindow($h, 3)  # SW_MAXIMIZE
    [void][U32]::SetForegroundWindow($h)
  }
  'place' {
    $h = Get-BlenderWindow
    [void][U32]::ShowWindow($h, 9)  # SW_RESTORE
    $xywh = $A.Split(',')
    [void][U32]::MoveWindow($h, [int]$xywh[0], [int]$xywh[1], [int]$xywh[2], [int]$xywh[3], $true)
    [void][U32]::SetForegroundWindow($h)
  }
  'play' { (New-Object System.Media.SoundPlayer $A).PlaySync() }
  'move' { [void][U32]::SetCursorPos([int]$A, [int]$B) }
  'click' {
    [void][U32]::SetCursorPos([int]$A, [int]$B)
    Start-Sleep -Milliseconds 150
    $down = 0x2; $up = 0x4
    if ($C -eq 'right') { $down = 0x8; $up = 0x10 }
    Mouse $down; Start-Sleep -Milliseconds 60; Mouse $up
    if ($C -eq 'double') { Start-Sleep -Milliseconds 80; Mouse $down; Start-Sleep -Milliseconds 60; Mouse $up }
  }
  'drag' {
    $p1 = $A.Split(','); $p2 = $B.Split(',')
    [void][U32]::SetCursorPos([int]$p1[0], [int]$p1[1]); Start-Sleep -Milliseconds 150
    Mouse 0x2
    for ($i = 1; $i -le 10; $i++) {
      $x = [int]$p1[0] + ([int]$p2[0] - [int]$p1[0]) * $i / 10
      $y = [int]$p1[1] + ([int]$p2[1] - [int]$p1[1]) * $i / 10
      [void][U32]::SetCursorPos([int]$x, [int]$y); Start-Sleep -Milliseconds 40
    }
    Mouse 0x4
  }
  'keys' { [System.Windows.Forms.SendKeys]::SendWait($A) }
  'type' {
    # Escape the SendKeys special characters so the text goes in literally.
    $escaped = [regex]::Replace($A, '[+^%~(){}\[\]]', { param($m) '{' + $m.Value + '}' })
    [System.Windows.Forms.SendKeys]::SendWait($escaped)
  }
  default { throw "unknown command $Command" }
}
