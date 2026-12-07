# Updating from the previous release: over a running copy with the installer's
# pages, silently over a running copy, silently with the app closed, and in one
# click from Settings, About. Every step must end without an error dialog, with
# the data file unchanged, and with the app running again where it was running.
param(
  [Parameter(Mandatory)][string]$Installer,
  [Parameter(Mandatory)][string]$Previous,
  [Parameter(Mandatory)][string]$Latest
)
$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force update | Out-Null
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices;
public class W {
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr c);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
}
"@
[W]::SetProcessDpiAwarenessContext([IntPtr](-4)) | Out-Null

$dir = Join-Path $env:LOCALAPPDATA "Scatterbrain"
$exe = Join-Path $dir "scatterbrain.exe"
$json = Join-Path $dir "scatterbrain.json"
$key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Scatterbrain"
$new = ((Split-Path $Installer -Leaf) -replace "^Scatterbrain_(.*)_x64-setup\.exe$", '$1')
$old = ((Split-Path $Previous -Leaf) -replace "^Scatterbrain_(.*)_x64-setup\.exe$", '$1')
Write-Host "previous $old, new $new, latest release $Latest"

function Shot([string]$Name) {
  $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
  $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
  $bmp.Save("update/$Name.png", [System.Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $bmp.Dispose()
}
function Click($x, $y) { [W]::SetCursorPos($x, $y) | Out-Null; Start-Sleep -Milliseconds 80; [W]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 50; [W]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 200 }
function Installed { (Get-ItemProperty $key).DisplayVersion }
function App { Get-Process scatterbrain -ErrorAction SilentlyContinue }
# what the person typed, without window positions, which a relaunch may rewrite
function Content { (Get-Content $json -Raw | ConvertFrom-Json).topics | ForEach-Object { $_.PSObject.Properties.Remove("position"); $_ } | ConvertTo-Json -Depth 20 -Compress }
function Expect([string]$Step, [string]$Version, [bool]$Running, [string]$Data) {
  Start-Sleep -Seconds 3
  if ((Installed) -ne $Version) { throw "$Step installed $(Installed), expected $Version" }
  if ($Running -and -not (App)) { throw "$Step left the app closed" }
  if ((Content) -ne $Data) { throw "$Step changed the data file" }
  if (Test-Path (Join-Path $dir "scatterbrain.old.exe")) { Write-Host "$Step had to move a locked exe aside" }
  Write-Host "$Step ok: version $Version, running $([bool](App)), data unchanged"
}

# the previous release, running, with its first-run cards
$p = Start-Process $Previous -ArgumentList "/S" -Wait -PassThru
if ($p.ExitCode -ne 0) { throw "previous installer exit code $($p.ExitCode)" }
Start-Process $exe; Start-Sleep -Seconds 6
if (-not (App)) { throw "the previous release did not start" }
Start-Sleep -Seconds 2   # let a first-run save land
$data = Content
Shot "01-previous-running"

# 1. the installer's pages over the running previous release: Install, then Finish (which starts the app)
$wsh = New-Object -ComObject WScript.Shell
$p = Start-Process $Installer -PassThru
$sw = [Diagnostics.Stopwatch]::StartNew()
$n = 0
while (-not $p.HasExited) {
  if ($sw.Elapsed.TotalSeconds -gt 90) { Shot "02-stuck"; throw "the interactive installer did not finish, an error dialog is likely open" }
  Start-Sleep -Seconds 2
  Shot ("02-interactive-{0:d2}" -f $n); $n++
  [void]$wsh.AppActivate($p.Id); Start-Sleep -Milliseconds 200
  [System.Windows.Forms.SendKeys]::SendWait("{ENTER}")
}
if ($p.ExitCode -ne 0) { throw "interactive installer exit code $($p.ExitCode)" }
Expect "interactive update over the running previous release" $new $true $data

# 2. silently over the running new version: the copy is asked to quit, so this is quick and nothing is forced
$before = (App).Id
$sw = [Diagnostics.Stopwatch]::StartNew()
$p = Start-Process $Installer -ArgumentList "/S" -PassThru; [void]$p.Handle; $p.WaitForExit()   # -Wait would also wait for the app the installer starts again
Write-Host ("silent update over a running copy took {0:n1} s" -f $sw.Elapsed.TotalSeconds)
if ($p.ExitCode -ne 0) { throw "silent installer exit code $($p.ExitCode)" }
Expect "silent update over a running copy" $new $true $data
if ((App).Id -eq $before) { throw "the running copy was not replaced" }
if (Test-Path (Join-Path $dir "scatterbrain.old.exe")) { throw "the running copy did not quit when asked" }
Shot "03-silent-running"

# 3. silently with the app closed: nothing to close, and nothing is started
Start-Process $exe -ArgumentList "--quit" -Wait
for ($i = 0; (App) -and $i -lt 50; $i++) { Start-Sleep -Milliseconds 200 }
if (App) { throw "--quit did not close the app" }
$p = Start-Process $Installer -ArgumentList "/S" -PassThru; [void]$p.Handle; $p.WaitForExit()   # -Wait would also wait for the app the installer starts again
if ($p.ExitCode -ne 0) { throw "silent installer with the app closed exit code $($p.ExitCode)" }
Expect "silent update with the app closed" $new $false $data

# 4. one click in Settings, About. The app pretends to be older so the latest
# release counts as an update; it downloads that release, checks it and runs it.
$env:SCATTERBRAIN_PRETEND_VERSION = "1.0.0"
Start-Process $exe; Start-Sleep -Seconds 6
Remove-Item Env:SCATTERBRAIN_PRETEND_VERSION
Start-Process $exe -ArgumentList "--settings"; Start-Sleep -Seconds 2
$h = [W]::FindWindow("Scatterbrain", "Scatterbrain settings")
if ($h -eq [IntPtr]::Zero) { throw "settings window not found" }
$r = New-Object W+RECT; [W]::GetWindowRect($h, [ref]$r) | Out-Null
Click ($r.L + 375) ($r.T + 61); Start-Sleep -Milliseconds 400   # About tab
Click ($r.L + 80) ($r.T + 210); Start-Sleep -Seconds 6           # Check for updates
Shot "04-update-offered"
Click ($r.L + 200) ($r.T + 210)                                   # Update to <latest>
Start-Sleep -Seconds 2; Shot "05-downloading"
for ($i = 0; (Installed) -ne $Latest -and $i -lt 90; $i++) { Start-Sleep -Seconds 1 }
Shot "06-after-one-click"
# releases from before the in-app update do not start the app again themselves
Expect "one-click update to $Latest" $Latest ($Latest -eq $new) $data
Shot "07-done"

Start-Process (Join-Path $dir "uninstall.exe") -ArgumentList "/S" -Wait
Write-Host "Uninstalled"
