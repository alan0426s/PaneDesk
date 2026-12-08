# Simulate a borderless fullscreen "game" window to test PaneDesk's game-avoid.
# Detection mirrors src-tauri/src/dock_game.rs::check_once():
#   1) foreground window is not PaneDesk itself  -> separate powershell process, OK
#   2) visible, not minimized                   -> ShowDialog() keeps it foreground
#   3) no WS_CAPTION (borderless)                -> FormBorderStyle = None
#   4) covers >=95% of a monitor                 -> Bounds = PrimaryScreen.Bounds
#   5) no need to whitelist powershell in apps  -> auto path uses 3 + 4
#
# Usage (PowerShell):
#   powershell -ExecutionPolicy Bypass -File scripts\simulate-game.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\simulate-game.ps1 -Seconds 15
# Press ESC / click the window to close; -Seconds N auto-closes (handy to verify restore).
# NOTE: turn ON game-avoid first (Dock settings / Island / Control center / tray menu).

param([int]$Seconds = 0)

Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

# Make form bounds physical pixels; without this, DPI scaling can make the window
# smaller than the screen in physical coords and covers_monitor's 95% check fails.
try {
  Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class SimDpi {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
'@
  [void][SimDpi]::SetProcessDPIAware()
} catch { }

$screen = [System.Windows.Forms.Screen]::PrimaryScreen
$form = New-Object System.Windows.Forms.Form
$form.FormBorderStyle = [System.Windows.Forms.FormBorderStyle]::None
$form.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
$form.Bounds = $screen.Bounds
$form.BackColor = [System.Drawing.Color]::FromArgb(18, 20, 28)
$form.KeyPreview = $true
$form.Text = 'PaneDesk game-avoid simulator'

$label = New-Object System.Windows.Forms.Label
$label.Dock = [System.Windows.Forms.DockStyle]::Fill
$label.TextAlign = [System.Drawing.ContentAlignment]::MiddleCenter
$label.ForeColor = [System.Drawing.Color]::FromArgb(235, 238, 245)
$label.Font = New-Object System.Drawing.Font('Segoe UI', 22, [System.Drawing.FontStyle]::Bold)
$label.Text = "SIMULATED GAME - borderless fullscreen`n`nPaneDesk should enter game-avoid within 100ms`nDock / Island will lower or hide`n`nPress ESC or click to close"
$form.Controls.Add($label)

$form.Add_KeyDown({ if ($_.KeyCode -eq [System.Windows.Forms.Keys]::Escape) { $form.Close() } })
$label.Add_Click({ $form.Close() })

# Launched from a button, the new process window starts in background and Windows
# foreground lock rejects SetForegroundWindow/Activate. Simulate an ALT keypress
# first (system treats it as user-initiated) so check_once() can see this window.
try {
  Add-Type -MemberDefinition '[DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra); [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);' -Name SimFg -Namespace PaneDesk -UsingNamespace System.Runtime.InteropServices
} catch { }
$form.Add_Shown({
  try {
    [PaneDesk.SimFg]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero)   # ALT down
    [PaneDesk.SimFg]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)   # ALT up
    [void][PaneDesk.SimFg]::SetForegroundWindow($form.Handle)
  } catch { }
})

if ($Seconds -gt 0) {
  $timer = New-Object System.Windows.Forms.Timer
  $timer.Interval = $Seconds * 1000
  $timer.Add_Tick({ $timer.Stop(); $form.Close() })
  $timer.Start()
}

$form.ShowDialog() | Out-Null
$form.Dispose()
