# Mouse, keyboard and screenshot helpers shared by the test scripts. Set $out
# to the folder for the screenshots before using Shot.
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public class W {
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr c);
  [DllImport("user32.dll")] public static extern bool SystemParametersInfo(uint a, uint p, IntPtr v, uint f);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr h, int i);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc cb, IntPtr l);
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  // the cards are tool windows, settings and the weekly list are not
  public static List<RECT> Cards() {
    var o = new List<RECT>();
    EnumWindows((h, l) => {
      var c = new StringBuilder(64); GetClassName(h, c, 64);
      if (c.ToString() == "Scatterbrain" && IsWindowVisible(h) && (GetWindowLong(h, -20) & 0x80) != 0) { RECT r; GetWindowRect(h, out r); o.Add(r); }
      return true; }, IntPtr.Zero);
    o.Sort((a, b) => a.T.CompareTo(b.T));
    return o;
  }
}
"@
[W]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null

function Shot([string]$Name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $bmp.Save((Join-Path (Get-Location) "$out/$Name.png"), [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $bmp.Dispose()
}
function Pause($ms) { Start-Sleep -Milliseconds $ms }
function Click($x, $y) { [void][W]::SetCursorPos($x, $y); Pause 80; [W]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero); Pause 50; [W]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero); Pause 200 }
function Keys($s) { [System.Windows.Forms.SendKeys]::SendWait($s); Pause 200 }
function Swipe($x1, $x2, $y) {
  [void][W]::SetCursorPos($x1, $y); Pause 120; [W]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero); Pause 120
  for ($i = 1; $i -le 12; $i++) { [void][W]::SetCursorPos([int]($x1 + ($x2 - $x1) * $i / 12), $y); Pause 12 }
  Pause 80; [W]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero); Pause 900
}
function App { Get-Process scatterbrain -ErrorAction SilentlyContinue }
# -Wait would also wait for the app the installer starts again
function Install([string]$Path) {
  $p = Start-Process $Path -ArgumentList "/S" -PassThru; [void]$p.Handle; $p.WaitForExit()
  if ($p.ExitCode -ne 0) { throw "$Path exit code $($p.ExitCode)" }
}
