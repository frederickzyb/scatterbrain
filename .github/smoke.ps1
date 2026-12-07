param([Parameter(Mandatory)][string]$Installer)
$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force smoke | Out-Null

Write-Host "Installing $Installer"
$p = Start-Process -FilePath $Installer -ArgumentList "/S" -PassThru; [void]$p.Handle; $p.WaitForExit()   # -Wait would also wait for the app the installer starts again
if ($p.ExitCode -ne 0) { throw "installer exit code $($p.ExitCode)" }

$dir = Join-Path $env:LOCALAPPDATA "Scatterbrain"
$exe = Join-Path $dir "scatterbrain.exe"
$json = Join-Path $dir "scatterbrain.json"
if (-not (Test-Path $exe)) { Get-ChildItem $dir -Recurse | Out-String | Write-Host; throw "exe missing at $exe" }

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System; using System.Text; using System.Runtime.InteropServices; using System.Collections.Generic;
public class Win {
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr c);
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] public struct DEVMODE {
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmDeviceName; public short dmSpecVersion, dmDriverVersion, dmSize, dmDriverExtra; public int dmFields;
    public int dmPositionX, dmPositionY, dmDisplayOrientation, dmDisplayFixedOutput; public short dmColor, dmDuplex, dmYResolution, dmTTOption, dmCollate;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmFormName; public short dmLogPixels; public int dmBitsPerPel, dmPelsWidth, dmPelsHeight, dmDisplayFlags, dmDisplayFrequency;
    public int dmICMMethod, dmICMIntent, dmMediaType, dmDitherType, dmReserved1, dmReserved2, dmPanningWidth, dmPanningHeight; }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool EnumDisplaySettings(string d, int n, ref DEVMODE m);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int ChangeDisplaySettings(ref DEVMODE m, int f);
  public static int SetMode(int w, int h) {
    var m = new DEVMODE(); m.dmSize = (short)Marshal.SizeOf(m);
    if (!EnumDisplaySettings(null, -1, ref m)) return -99;
    m.dmPelsWidth = w; m.dmPelsHeight = h; m.dmFields = 0x80000 | 0x100000;
    return ChangeDisplaySettings(ref m, 0);
  }
  [DllImport("user32.dll")] public static extern bool SystemParametersInfo(uint a, uint p, IntPtr v, uint f);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, IntPtr e);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr h, int i);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  public static int CloseDialogs() {
    int n = 0;
    EnumWindows((h, l) => {
      var sb = new StringBuilder(64); GetClassName(h, sb, 64);
      if (sb.ToString() == "#32770" && IsWindowVisible(h)) { PostMessage(h, 0x10, IntPtr.Zero, IntPtr.Zero); n++; }
      return true; }, IntPtr.Zero);
    return n;
  }
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  public static List<string> List() {
    var o = new List<string>(); int z = 0;
    EnumWindows((h, l) => {
      var sb = new StringBuilder(64); GetClassName(h, sb, 64); var c = sb.ToString(); z++;
      if (c == "Scatterbrain" || c == "Progman" || c == "WorkerW") {
        RECT r; GetWindowRect(h, out r); var t = new StringBuilder(64); GetWindowText(h, t, 64);
        o.Add(string.Format("z{0} {1} vis={2} exstyle=0x{3:X} rect={4},{5},{6},{7} title={8}", z, c, IsWindowVisible(h), GetWindowLong(h, -20), r.L, r.T, r.R, r.B, t));
      }
      return true; }, IntPtr.Zero);
    return o;
  }
}
"@
# physical pixels everywhere, also after the scaling changes at the end
[Win]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null
function Save-Screen([string]$Path) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $bmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $bmp.Dispose()
}
function Save-Windows([string]$Path) { [Win]::List() | Set-Content $Path; Get-Content $Path | Write-Host }
function Shot([string]$Name) { Save-Screen "smoke/$Name.png" }
# a 5x nearest-neighbour enlargement of part of a shot, for judging soft edges
function Zoom([string]$Name, $x, $y, $w, $h, [string]$Suffix = "") {
  $full = [System.Drawing.Bitmap]::FromFile((Resolve-Path "smoke/$Name.png"))
  $big = New-Object System.Drawing.Bitmap ($w * 5), ($h * 5)
  $g = [System.Drawing.Graphics]::FromImage($big)
  $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::NearestNeighbor
  $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::Half
  $g.DrawImage($full, [System.Drawing.Rectangle]::new(0, 0, $w * 5, $h * 5), [System.Drawing.Rectangle]::new($x, $y, $w, $h), [System.Drawing.GraphicsUnit]::Pixel)
  $big.Save((Join-Path (Get-Location) "smoke/$Name$Suffix-zoom.png"), [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $big.Dispose(); $full.Dispose()
}
function MoveTo($x, $y) { [Win]::SetCursorPos($x, $y) | Out-Null }
function Down() { [Win]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero) }
function Up() { [Win]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero) }
function Click($x, $y) { MoveTo $x $y; Start-Sleep -Milliseconds 80; Down; Start-Sleep -Milliseconds 50; Up; Start-Sleep -Milliseconds 150 }
function DblClick($x, $y) { MoveTo $x $y; Start-Sleep -Milliseconds 80; Down; Up; Start-Sleep -Milliseconds 90; Down; Up; Start-Sleep -Milliseconds 200 }
function Drag($x1, $y1, $x2, $y2, $steps = 24, $ms = 14) {
  MoveTo $x1 $y1; Start-Sleep -Milliseconds 120; Down; Start-Sleep -Milliseconds 120
  for ($i = 1; $i -le $steps; $i++) { MoveTo ([int]($x1 + ($x2 - $x1) * $i / $steps)) ([int]($y1 + ($y2 - $y1) * $i / $steps)); Start-Sleep -Milliseconds $ms }
  Start-Sleep -Milliseconds 120; Up; Start-Sleep -Milliseconds 150
}
# drag with screenshots along the way: before release at the given fractions, then after release
function DragFrames($x1, $y1, $x2, $y2, $steps, $ms, [string]$Name, $release = $true) {
  MoveTo $x1 $y1; Start-Sleep -Milliseconds 120; Down; Start-Sleep -Milliseconds 120
  $n = 0
  for ($i = 1; $i -le $steps; $i++) {
    MoveTo ([int]($x1 + ($x2 - $x1) * $i / $steps)) ([int]($y1 + ($y2 - $y1) * $i / $steps)); Start-Sleep -Milliseconds $ms
    if ($i -eq [int]($steps * 0.3) -or $i -eq [int]($steps * 0.6) -or $i -eq $steps) { Shot ("$Name-drag{0}" -f $n); $n++ }
  }
  if ($release) {
    Up
    $at = 0
    foreach ($after in 60, 150, 300, 600) { Start-Sleep -Milliseconds ($after - $at); $at = $after; Shot ("$Name-after{0}" -f $after) }
  }
}
function CardRects {
  [Win]::List() | Where-Object { $_ -match "Scatterbrain" -and $_ -notmatch "title=Scatterbrain settings" -and $_ -match "rect=(-?\d+),(-?\d+),(-?\d+),(-?\d+)" } | ForEach-Object {
    [void]($_ -match "rect=(-?\d+),(-?\d+),(-?\d+),(-?\d+)"); [pscustomobject]@{ L = [int]$Matches[1]; T = [int]$Matches[2]; R = [int]$Matches[3]; B = [int]$Matches[4] }
  }
}
function Keys($s) { [System.Windows.Forms.SendKeys]::SendWait($s); Start-Sleep -Milliseconds 150 }
function Hover($x, $y, $ms) { MoveTo $x $y; Start-Sleep -Milliseconds $ms }
function Pause($ms) { Start-Sleep -Milliseconds $ms }
function Shell() { New-Object -ComObject Shell.Application }

# tuck the runner's own console away and close any stray system dialog so the desktop is visible
(Shell).MinimizeAll()
Write-Host ("closed dialogs: " + [Win]::CloseDialogs())
Start-Sleep -Seconds 1

New-Item -ItemType File -Force (Join-Path $dir "trace.on") | Out-Null
Write-Host "---- Run key before first start ----"; reg query HKCU\Software\Microsoft\Windows\CurrentVersion\Run | Write-Host
# the runner has client area animations off, which would turn the intro into plain fades
[Win]::SystemParametersInfo(0x1043, 0, [IntPtr]1, 0) | Out-Null
Start-Process -FilePath $exe
for ($i = 0; $i -lt 16; $i++) { Start-Sleep -Milliseconds 250; Shot ("intro-{0:D2}" -f $i) }
Start-Sleep -Seconds 4

$app = Get-Process scatterbrain -ErrorAction SilentlyContinue
if (-not $app) { throw "scatterbrain.exe is not running" }
Write-Host "Process alive, pid $($app.Id)"

# Every process that belongs to the app (the exe plus anything it spawned).
function Get-AppProcs {
  $all = Get-CimInstance Win32_Process
  $ids = [System.Collections.Generic.HashSet[int]]::new()
  foreach ($w in $all) {
    if ($w.Name -ieq "scatterbrain.exe") { [void]$ids.Add($w.ProcessId) }
  }
  foreach ($w in $all) {
    if ($ids.Contains([int]$w.ParentProcessId) -and -not $ids.Contains([int]$w.ProcessId)) { [void]$ids.Add($w.ProcessId) }
  }
  return $ids | ForEach-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue }
}

$procs = Get-AppProcs
$t0 = ($procs | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
$cpuStart = Get-Date
Start-Sleep -Seconds 5
$procs = Get-AppProcs
$t1 = ($procs | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
$elapsed = ((Get-Date) - $cpuStart).TotalSeconds
$cores = [Environment]::ProcessorCount
$cpuPct = [math]::Round(100 * ($t1 - $t0) / ($elapsed * $cores), 2)
$cpuPctOneCore = [math]::Round(100 * ($t1 - $t0) / $elapsed, 2)

$rows = $procs | ForEach-Object {
  [pscustomobject]@{
    name = $_.ProcessName; pid = $_.Id
    working_set_mb = [math]::Round($_.WorkingSet64 / 1MB, 1)
    private_mb = [math]::Round($_.PrivateMemorySize64 / 1MB, 1)
  }
}
$rows | Format-Table | Out-String | Write-Host
$totalWs = [math]::Round(($procs | Measure-Object -Property WorkingSet64 -Sum).Sum / 1MB, 1)
$totalPriv = [math]::Round(($procs | Measure-Object -Property PrivateMemorySize64 -Sum).Sum / 1MB, 1)

$startFile = Join-Path $dir "last-start.txt"
$startMs = if (Test-Path $startFile) { (Get-Content $startFile).Trim() } else { "n/a" }
$installerMb = [math]::Round((Get-Item $Installer).Length / 1MB, 2)
$exeMb = [math]::Round((Get-Item $exe).Length / 1MB, 2)

Save-Windows "smoke/windows.txt"
Shot "screen"

# Show desktop (same code path as Win+D), then check the cards are still there.
(Shell).ToggleDesktop()
Start-Sleep -Seconds 2
Save-Windows "smoke/windows-after-show-desktop.txt"
Shot "screen-after-show-desktop"
(Shell).ToggleDesktop()
Start-Sleep -Seconds 1
$alive = (Get-Process scatterbrain -ErrorAction SilentlyContinue) -ne $null

$summary = [ordered]@{
  process_count = @($procs).Count
  total_working_set_mb = $totalWs
  total_private_mb = $totalPriv
  idle_cpu_percent_all_cores = $cpuPct
  idle_cpu_percent_one_core = $cpuPctOneCore
  startup_to_windows_ms = $startMs
  installer_mb = $installerMb
  exe_mb = $exeMb
  alive_after_show_desktop = $alive
  processes = $rows
}
$summary | ConvertTo-Json -Depth 3 | Set-Content smoke/metrics.json
Write-Host ($summary | ConvertTo-Json -Depth 3)

# ---- a tight picture of the cards for the README (light theme, fresh defaults) ----
$rects = [Win]::List() | Where-Object { $_ -match "Scatterbrain" } | ForEach-Object {
  if ($_ -match "rect=(-?\d+),(-?\d+),(-?\d+),(-?\d+)") { [pscustomobject]@{ L = [int]$Matches[1]; T = [int]$Matches[2]; R = [int]$Matches[3] } }
}
# window rects carry a 24 px transparent margin; the picture keeps 8 of it
$u = @{ L = ($rects.L | Measure-Object -Minimum).Minimum + 16; T = ($rects.T | Measure-Object -Minimum).Minimum + 16; R = ($rects.R | Measure-Object -Maximum).Maximum - 16; B = ($rects.T | Measure-Object -Maximum).Maximum + 24 + 176 + 12 }
$full = [System.Drawing.Bitmap]::FromFile((Resolve-Path "smoke/screen.png"))
$crop = $full.Clone([System.Drawing.Rectangle]::new($u.L, $u.T, $u.R - $u.L, $u.B - $u.T), $full.PixelFormat)
$crop.Save((Join-Path (Get-Location) "smoke/cards.png"), [System.Drawing.Imaging.ImageFormat]::Png); $crop.Dispose(); $full.Dispose()

# ---- interactions on the first card (Work, top of the column, one example step) ----
# window rect is 248 x 440; the card sits 8 px in; header centre is 27 px below the card top
$card = $rects | Sort-Object -Property @{Expression = "L"; Descending = $true }, @{Expression = "T"; Descending = $false } | Select-Object -First 1
# the interaction offsets below were measured with an 8 px margin, so take 16 px off the 24 px one
$L = $card.L + 16; $T = $card.T + 16; $R = $card.R - 16
$cx = [int](($L + $R) / 2)
$titleY = $T + 35
$penX = $R - 30
function ItemY($i) { $T + 68 + 24 * $i }
function EntryY($n) { $T + 123 + 24 * [math]::Max($n - 1, 0) }   # entry box centre with n items listed
function Rects() { ([Win]::List() | Where-Object { $_ -match "Scatterbrain" } | ForEach-Object { if ($_ -match "rect=([^ ]+)") { $Matches[1] } }) -join " " }
Write-Host "card L=$L T=$T R=$R"

(Shell).MinimizeAll(); Write-Host ("closed dialogs before interactions: " + [Win]::CloseDialogs()); Pause 500
Click $cx (EntryY 1)
Keys "Reply to the landlord{ENTER}"; Pause 300; Shot "ui-01-step-added"
Keys "Book the dentist"; Keys "+{ENTER}"; Pause 300; Shot "ui-02-detail-line-open"
Keys "ask about a Tuesday slot{ENTER}"; Pause 300; Shot "ui-04-full-finish-one-first"
Hover $cx (ItemY 2) 900; Shot "ui-05-hover-expands-detail"
Hover ($L - 60) ($T + 300) 500
DblClick $cx (ItemY 1); Pause 300; Shot "ui-06-inline-edit"
Keys "^a"; Keys "Reply to the landlord by Friday{ENTER}"; Pause 300; Shot "ui-07-edited"
Drag ($L + 30) (ItemY 0) ($R - 10) (ItemY 0) 20 12; Pause 120; Shot "ui-08-swipe-leaving"
Pause 700; Shot "ui-09-after-swipe-undo-visible"
Click $cx $titleY; Keys "^z"; Pause 400; Shot "ui-10-after-undo"
Drag ($L + 30) (ItemY 0) ($R - 10) (ItemY 0) 20 12; Pause 6500; Shot "ui-11-undo-gone-last-line"
Click $cx (ItemY 0); Keys "{DELETE}"; Pause 600; Shot "ui-12-delete-key-completes"
Keys "^z"; Pause 400; Shot "ui-13-delete-undone"

# ---- the completion reward: drag past the threshold and back, a slow drag, a fast flick, an emptied list, five in a row ----
MoveTo ($L + 30) (ItemY 0); Pause 120; Down; Pause 120
for ($i = 1; $i -le 12; $i++) { MoveTo ($L + 30 + 10 * $i) (ItemY 0); Pause 30 }; Shot "sw-01-past-threshold"
for ($i = 11; $i -ge 2; $i--) { MoveTo ($L + 30 + 10 * $i) (ItemY 0); Pause 30 }; Shot "sw-02-back-below"
Up; Pause 400; Shot "sw-03-released-below-still-there"
DragFrames ($L + 30) (ItemY 0) ($R - 20) (ItemY 0) 30 30 "sw-04-slow"
DragFrames ($L + 30) (ItemY 0) ($R - 20) (ItemY 0) 4 8 "sw-05-flick"
Pause 1500; Shot "sw-06-list-empty-after-clear"
Click $cx (EntryY 0); foreach ($text in "Water the plants", "Call the bank", "Fix the bike") { Keys "$text{ENTER}"; Pause 200 }
Shot "sw-07-three-added"
# the third one leaves to the left
DragFrames ($R - 30) (ItemY 0) ($L + 20) (ItemY 0) 10 12 "sw-08-combo3-left"
DragFrames ($L + 30) (ItemY 0) ($R - 20) (ItemY 0) 10 12 "sw-09-combo4"
DragFrames ($L + 30) (ItemY 0) ($R - 20) (ItemY 0) 10 12 "sw-10-combo5-and-clear"
Pause 1500
Click $cx (EntryY 0); Keys "Reply to the landlord by Friday{ENTER}"; Pause 200; Keys "Book the dentist"; Keys "+{ENTER}"; Keys "ask about a Tuesday slot{ENTER}"; Pause 400; Shot "sw-11-two-steps-again"
foreach ($n in "sw-08-combo3-left-drag1", "sw-08-combo3-left-drag2", "sw-08-combo3-left-after60", "sw-08-combo3-left-after150", "sw-04-slow-drag1", "sw-04-slow-drag2", "sw-04-slow-after60", "sw-04-slow-after150", "sw-05-flick-after60", "sw-05-flick-after150", "sw-05-flick-after300", "sw-10-combo5-and-clear-after150", "sw-10-combo5-and-clear-after300") {
  Zoom $n ($L - 30) ($T + 40) 300 110
}
# everything must be back at rest: measure again after the celebrations
Pause 2500
$procs = Get-AppProcs
$t0 = ($procs | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum; $c0 = Get-Date
Start-Sleep -Seconds 4
$procs = Get-AppProcs
$t1 = ($procs | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
$after = [ordered]@{
  working_set_mb = [math]::Round(($procs | Measure-Object -Property WorkingSet64 -Sum).Sum / 1MB, 1)
  private_mb = [math]::Round(($procs | Measure-Object -Property PrivateMemorySize64 -Sum).Sum / 1MB, 1)
  idle_cpu_percent_all_cores = [math]::Round(100 * ($t1 - $t0) / (((Get-Date) - $c0).TotalSeconds * [Environment]::ProcessorCount), 2)
}
Write-Host ("after celebrations: " + ($after | ConvertTo-Json -Compress))
$after | ConvertTo-Json | Set-Content smoke/metrics-after-celebrations.json
Hover $penX $titleY 600; Shot "ui-14-pen-hover-empty"
Click $penX $titleY; Pause 300; Keys "Ideas that are not steps yet"; Pause 200; Shot "ui-15-note-editing"
Click ($L - 80) ($T + 300); Pause 400; Shot "ui-16-note-saved-marker"
Hover $penX $titleY 600; Shot "ui-17-note-preview"
Hover ($L - 80) ($T + 300) 600; Shot "ui-17b-preview-closed-after-leaving"
Drag $cx (ItemY 1) $cx (ItemY 0 - 8) 16 16; Pause 400; Shot "ui-18-reordered"
# move the card out of the column, then park it 6 px left of the column so it snaps flush (window x 520)
[Win]::CloseDialogs() | Out-Null; Drag $cx $titleY ($cx - 460) ($titleY + 300) 30 12; Pause 400; Shot "ui-19-card-moved"
Drag ($cx - 460) ($titleY + 300) ($cx - 254) ($titleY + 300) 30 12; Pause 600; Shot "ui-20-card-snapped-to-neighbour"
Write-Host ("position after snap: " + (((Get-Content $json -Raw | ConvertFrom-Json).topics[0].position) | ConvertTo-Json -Compress))
Write-Host ("rects after drags: " + (Rects))
$hx = $cx - 254; $hy = $titleY + 300
[Win]::CloseDialogs() | Out-Null; Drag $hx $hy $hx ($hy - 150) 20 12; Pause 500
Write-Host ("rects after repeat drag: " + (Rects))
Shot "ui-20b-after-repeat-drag"

Start-Process -FilePath $exe -ArgumentList "--settings"; Pause 1500; Shot "ui-21-settings-topics"
$set = [Win]::List() | Where-Object { $_ -match "title=Scatterbrain settings" } | Select-Object -First 1
if ($set -match "rect=(-?\d+),(-?\d+),(-?\d+),(-?\d+)") { $sL = [int]$Matches[1]; $sT = [int]$Matches[2] } else { throw "settings window not found" }
$tabY = $sT + 61
$tabs = @(61, 140, 218, 296, 375)   # centres of the five section tabs
Click ($sL + $tabs[1]) $tabY; Pause 400; Shot "ui-22-settings-appearance"
Click ($sL + $tabs[2]) $tabY; Pause 400; Shot "ui-23-settings-behaviour"
Click ($sL + $tabs[3]) $tabY; Pause 400; Shot "ui-24-settings-data"
Click ($sL + $tabs[4]) $tabY; Pause 400; Shot "ui-24a-settings-about"
Click ($sL + 80) ($sT + 210); Pause 4000; Shot "ui-24a2-after-update-check"
# live settings: lock positions (drag must then do nothing), preview the intro, switch to the dark theme
Click ($sL + $tabs[2]) $tabY; Pause 300
Click ($sL + 24) ($sT + 176); Pause 300; Shot "ui-24b-lock-checked"
Drag $hx ($hy - 150) $hx ($hy - 300) 20 12; Pause 400; Shot "ui-24c-locked-card-did-not-move"
Write-Host ("rects while locked: " + (Rects))
Click ($sL + 24) ($sT + 176); Pause 300
# the first card sits at 520,158 after the drags above; zooms show the halo at 5x
# the settings window covers the first card, so the lit light theme is judged on the second card
$first = CardRects | Sort-Object L | Select-Object -First 1
$second = CardRects | Where-Object { $_.L -gt $first.L } | Sort-Object T | Select-Object -First 1
Write-Host ("work card " + ($first | ConvertTo-Json -Compress) + " home card " + ($second | ConvertTo-Json -Compress))
Click ($sL + 365) ($sT + 211); Pause 300; Shot "ui-24d-preview-trace"; Pause 600; Shot "ui-24d-preview-mid"; Pause 800; Shot "ui-24d-preview-home"; Pause 2300
Zoom "ui-24d-preview-home" ($second.L + 10) ($second.T + 10) 140 80; Zoom "ui-24d-preview-home" ($second.R - 150) ($second.T + 10) 140 80 "-corner"
# the preview leaves the cards in front, so the first click only brings the settings window back
Click ($sL + $tabs[1]) $tabY; Pause 300; Click ($sL + $tabs[1]) $tabY; Pause 300
Click ($sL + 310) ($sT + 142); Pause 500; Shot "ui-24e-theme-dropdown"
Keys "{DOWN}{DOWN}{ENTER}"; Pause 600; Shot "ui-24f-dark-live"
Keys "%{F4}"; Pause 400
Start-Process -FilePath $exe -ArgumentList "--week"; Pause 1500; Shot "ui-25-done-this-week"
Keys "%{F4}"; Pause 400
Start-Process -FilePath $exe -ArgumentList "--replay"; Pause 300; Shot "ui-26-replay-trace"; Pause 600; Shot "ui-26-replay-mid"; Pause 2500; Shot "ui-27-replay-end"
Zoom "ui-26-replay-trace" ($first.L + 10) ($first.T + 10) 140 80; Zoom "ui-26-replay-mid" ($first.L + 10) ($first.T + 10) 140 80; Zoom "ui-26-replay-mid" ($first.R - 150) ($first.T + 10) 140 80 "-corner"; Zoom "ui-27-replay-end" ($first.L + 10) ($first.T + 10) 140 80

Write-Host "---- data file ----"
Get-Content $json | Write-Host
Get-ChildItem $dir | Select-Object Name, Length | Format-Table | Out-String | Write-Host

# ---- upgrade in place: run the installer again while the app is running ----
Pause 1500   # let the debounced save land
Write-Host "---- Run key ----"; reg query HKCU\Software\Microsoft\Windows\CurrentVersion\Run | Write-Host
$before = (Get-Content $json -Raw | ConvertFrom-Json)
$autostartBefore = (Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -ErrorAction SilentlyContinue).Scatterbrain
$un = Join-Path $dir "uninstall.exe"
$unBefore = (Get-Item $un).LastWriteTimeUtc   # the exe keeps its build time, the uninstaller is written fresh
$oldPid = (Get-Process scatterbrain).Id
$p = Start-Process -FilePath $Installer -ArgumentList "/S" -PassThru; [void]$p.Handle; $p.WaitForExit()   # -Wait would also wait for the app the installer starts again
if ($p.ExitCode -ne 0) { throw "upgrade installer exit code $($p.ExitCode)" }
Start-Sleep -Seconds 3
$new = Get-Process scatterbrain -ErrorAction SilentlyContinue
if (-not $new) { throw "the app was not running again after the upgrade" }
if ($new.Id -eq $oldPid) { throw "the old copy was not replaced" }
if (Test-Path (Join-Path $dir "scatterbrain.old.exe")) { throw "the running copy did not close in time and had to be moved aside" }
if ((Get-Item $un).LastWriteTimeUtc -le $unBefore) { throw "the installer did not write the new files" }
$after = (Get-Content $json -Raw | ConvertFrom-Json)
$autostartAfter = (Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -ErrorAction SilentlyContinue).Scatterbrain
# the relaunched copy may write the file again, so compare the content without window positions
function Content($d) { $d.topics | ForEach-Object { $_.PSObject.Properties.Remove("position"); $_ } | ConvertTo-Json -Depth 20 -Compress }
if ((Content $before) -ne (Content $after)) { throw "the data file changed during the upgrade" }
if (-not $autostartBefore -or $autostartBefore -ne $autostartAfter) { throw "autostart entry changed: '$autostartBefore' -> '$autostartAfter'" }
Write-Host ("upgrade kept the data file ({0} topics, first '{1}') and the autostart entry" -f $after.topics.Count, $after.topics[0].title)
Start-Sleep -Seconds 2
(Shell).MinimizeAll(); Pause 500
Shot "ui-28-after-upgrade-dark"
$titles = ((Get-Content $json -Raw | ConvertFrom-Json).topics | ForEach-Object { $_.title }) -join ", "
Write-Host "topics after upgrade and restart: $titles"
Start-Process -FilePath $exe -ArgumentList "--week"; Pause 1500; Shot "ui-29-dark-week"
Keys "%{F4}"; Pause 300
Start-Process -FilePath $exe -ArgumentList "--settings"; Pause 1500; Shot "ui-30-dark-settings"
Keys "%{F4}"; Pause 300

# ---- the same launch and one swipe at 125 and 150 % display scaling ----
# a 1024x768 display only offers 100 and 125 %, a larger mode also offers 150 %
Write-Host ("display mode 1600x1200: " + [Win]::SetMode(1600, 1200)); Pause 2000
Write-Host ("screen now: " + [System.Windows.Forms.Screen]::PrimaryScreen.Bounds)
foreach ($dpi in 125, 150) {
  Stop-Process -Name scatterbrain -Force -ErrorAction SilentlyContinue; Pause 1000
  # relative to the recommended scaling: 1 is the next step up (125 %), 2 the one after (150 %)
  $ok = [Win]::SystemParametersInfo(0x009F, [uint32]($dpi / 25 - 4), [IntPtr]::Zero, 1)
  Write-Host "dpi $dpi override set: $ok"; Pause 2500
  Write-Host ("screen at $dpi : " + [System.Windows.Forms.Screen]::PrimaryScreen.Bounds)
  Start-Process -FilePath $exe; Pause 5000; (Shell).MinimizeAll(); Pause 500
  Shot "dpi-$dpi"
  # the Work card still holds two steps, so both scalings have one to swipe
  $c = CardRects | Sort-Object L | Select-Object -First 1
  $cards = CardRects; Write-Host ("dpi $dpi card rects: " + (($cards | ForEach-Object { "$($_.L),$($_.T),$($_.R),$($_.B)" }) -join " "))
  $f = $dpi / 100.0
  Zoom "dpi-$dpi" ($c.L + 10) ($c.T + 10) 200 100
  DragFrames ([int]($c.L + 54 * $f)) ([int]($c.T + 84 * $f)) ([int]($c.R - 26 * $f)) ([int]($c.T + 84 * $f)) 12 12 "dpi-$dpi-swipe"
  $procs = Get-AppProcs
  Write-Host ("dpi $dpi working set MB: " + [math]::Round(($procs | Measure-Object -Property WorkingSet64 -Sum).Sum / 1MB, 1))
}
[Win]::SystemParametersInfo(0x009F, 0, [IntPtr]::Zero, 1) | Out-Null
[Win]::SetMode(1024, 768) | Out-Null

Stop-Process -Name scatterbrain -Force -ErrorAction SilentlyContinue
Start-Sleep -Seconds 2
if (Test-Path $un) { Start-Process -FilePath $un -ArgumentList "/S" -Wait }
Write-Host "Uninstalled"
