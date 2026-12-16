# Repeating steps: added in the app, finished, and back on their own after a
# live midnight; then export and import, and the intro on a PC that drops frames.
param([Parameter(Mandatory)][string]$Installer)
$ErrorActionPreference = "Stop"
$out = "repeat"
New-Item -ItemType Directory -Force $out | Out-Null
. "$PSScriptRoot/common.ps1"

$dir = Join-Path $env:LOCALAPPDATA "Scatterbrain"
$exe = Join-Path $dir "scatterbrain.exe"
$json = Join-Path $dir "scatterbrain.json"
$trace = Join-Path $dir "trace.txt"
function Work { Pause 600; (Get-Content $json -Raw | ConvertFrom-Json).topics[0] }
function Expect($what, $want, $got) { if ("$want" -ne "$got") { Shot "failed"; throw "$what is '$got', expected '$want'" }; Write-Host "$what ok: $got" }
function Quit { Start-Process $exe -ArgumentList "--quit" -Wait; for ($i = 0; (App) -and $i -lt 50; $i++) { Pause 100 }; if (App) { throw "the app did not quit" } }
# the first file dialog of a session takes its time
function Dialog($title) {
  $sw = [Diagnostics.Stopwatch]::StartNew()
  while ([W]::FindWindow("#32770", $title) -eq [IntPtr]::Zero) { if ($sw.Elapsed.TotalSeconds -gt 40) { Shot "failed"; throw "no '$title' dialog" }; Pause 200 }
  Write-Host ("the '$title' dialog came after {0:n1} s" -f $sw.Elapsed.TotalSeconds); Pause 1500
}
# the runner has animations off, which would turn the intro into plain fades
[void][W]::SystemParametersInfo(0x1043, 0, [IntPtr]1, 0)

Install $Installer
New-Item -ItemType File -Force (Join-Path $dir "trace.on") | Out-Null
(New-Object -ComObject Shell.Application).MinimizeAll()

# ---- the intro, at full speed and with 250 ms added to every frame ----
function IntroMs([string]$Slow, [string]$Name) {
  Remove-Item $trace -ErrorAction SilentlyContinue
  $env:SCATTERBRAIN_SLOW_FRAMES = $Slow
  Start-Process $exe
  $env:SCATTERBRAIN_SLOW_FRAMES = $null
  for ($i = 0; $i -lt 240; $i++) {
    Pause 250
    if ($Name -and $i % 4 -eq 0 -and $i -lt 60) { Shot ("$Name-{0:d2}" -f ($i / 4)) }
    $t = Get-Content $trace -Raw -ErrorAction SilentlyContinue
    if ($t -match "light-up done (\d+)") { $end = [long]$Matches[1]; [void]($t -match "light-up (\d+)"); Quit; return $end - [long]$Matches[1] }
  }
  throw "the intro did not finish"
}
$fast = IntroMs "0" ""
$slow = IntroMs "250" "intro-slow"
Write-Host "light-up: $fast ms, with slow frames $slow ms"
if ($slow -lt 3 * $fast) { throw "the intro skipped ahead instead of slowing down" }

# ---- add repeating steps ----
Start-Process $exe; Pause 6000
$c = [W]::Cards()[0]
$L = $c.L + 24; $T = $c.T + 24; $R = $c.R - 24   # the visible card
$cx = [int](($L + $R) / 2)
function RowY($i) { $T + 60 + 24 * $i }
function EntryY($n) { $T + 115 + 24 * [math]::Max($n - 1, 0) }
# in the open entry the day row is the third line; days are 20 px apart from the right
function Day($n, $i) { Click ($R - 14 - (7 - $i) * 20 + 9) ((EntryY $n) + 47) }
function Finish($row) { Swipe ($L + 24) ($R - 10) (RowY $row) }

$real = Get-Date; $clock = [Diagnostics.Stopwatch]::StartNew()
Stop-Service w32time, vmictimesync -Force -ErrorAction SilentlyContinue
try {
  # noon, so nothing below can run into midnight by itself
  Set-Date ((Get-Date).Date.AddHours(12)) | Out-Null
  $today = ([int](Get-Date).DayOfWeek + 6) % 7   # Monday is 0
  $tomorrow = ($today + 1) % 7; $later = ($today + 2) % 7
  Click $cx (EntryY 1); Keys "Water the plants"; Keys "+{ENTER}"; Click ($L + 14 + 30) ((EntryY 1) + 47); Shot "01-daily-chosen"; Keys "{ENTER}"
  Expect "a daily step" "Water the plants 127" ((Work).items[0] | ForEach-Object { "$($_.text) $($_.repeat)" })
  Click $cx (EntryY 2); Keys "Weekly review"; Keys "+{ENTER}"; Day 2 $tomorrow; Shot "02-one-day-chosen"; Keys "{ENTER}"
  Expect "a weekly step" (1 -shl $tomorrow) (Work).items[0].repeat
  Click $cx (EntryY 3); Keys "Take out the bins"; Keys "+{ENTER}"; Day 3 $later; Keys "{ENTER}"
  # ordinary steps up to the cap, then one more repeating step on the full card
  Click $cx (EntryY 4); Keys "Second step{ENTER}"; Keys "Third step{ENTER}"
  Shot "03-full"
  Expect "steps on the card" 6 (Work).items.Count
  Click ($R - 23) (EntryY 6); Keys "Stretch"; Shot "04-repeating-on-a-full-card"; Keys "{ENTER}"
  Expect "steps with one more" 7 (Work).items.Count
  Pause 500; Shot "05-grown-card"
  $cards = [W]::Cards()
  if ($cards[1].T + 24 -lt $T + 117 + 24 * 7) { throw "the grown card covers the one below" }

  # ---- a repeat cannot be cleared while the card is full ----
  Click $cx (RowY 0); Keys "{ENTER}"; Pause 300
  Keys "{TAB}"; Keys "{TAB}"; Keys "d"; Keys "{ENTER}"; Pause 300; Shot "05b-refused"
  Expect "the repeat that was not cleared" 127 (Work).items[0].repeat
  Keys "{ESC}"; Pause 300

  # ---- finish three of the four; Stretch stays undone. Listed: Stretch, bins, review, plants ----
  1..3 | ForEach-Object { Finish 1 }
  $w = Work
  Expect "finished" "Take out the bins, Weekly review, Water the plants" ($w.history.text -join ", ")
  Shot "06-finished"

  # ---- a live midnight; the cards look at the date once a minute ----
  Set-Date ((Get-Date).Date.AddDays(1).AddSeconds(-20)) | Out-Null
  Write-Host "before midnight: $(Get-Date)"; Shot "07-before-midnight"
  Pause 85000
  Write-Host "after midnight: $(Get-Date)"; Shot "08-after-midnight"
  # due again: Stretch (still one), review, plants; the bins wait another day
  Finish 1; Finish 1
  $w = Work
  Expect "finished after midnight" "Weekly review, Water the plants" (($w.history.text | Select-Object -Last 2) -join ", ")
  Expect "copies of the undone step" 1 @($w.items | Where-Object text -eq "Stretch").Count
  Expect "steps stored" 7 $w.items.Count
  Click $cx ($T + 27); Keys "^z"; Pause 500; Shot "09-undone"
  Expect "history after undo" 4 (Work).history.Count
  Finish 1
  Expect "finished again after undo" "Water the plants" ((Work).history.text | Select-Object -Last 1)

  # ---- export, change, import ----
  $copy = Join-Path $env:USERPROFILE "copy.json"; Remove-Item $copy -ErrorAction SilentlyContinue
  Start-Process $exe -ArgumentList "--settings"; Pause 1500
  $r = New-Object W+RECT; [void][W]::GetWindowRect([W]::FindWindow("Scatterbrain", "Scatterbrain settings"), [ref]$r)
  Click ($r.L + 296) ($r.T + 61); Click ($r.L + 64) ($r.T + 208); Dialog "Save As"
  Keys "^a"; Keys $copy; Shot "10-export"; Keys "{ENTER}"; Pause 1500
  $exported = (Get-Content $copy -Raw | ConvertFrom-Json).topics[0].items | ConvertTo-Json -Compress
  Expect "exported steps" ((Work).items | ConvertTo-Json -Compress) $exported
  Click $cx (RowY 0); Keys "{DELETE}"; Pause 900
  Expect "history before import" 6 (Work).history.Count
  Click ($r.L + 170) ($r.T + 208); Dialog "Open"; Keys $copy; Keys "{ENTER}"; Pause 1500; Shot "11-import"
  Click ($r.L + 84) ($r.T + 309); Pause 2500; Shot "12-imported"
  Expect "history after import" 5 (Work).history.Count
  Expect "imported steps" $exported ((Work).items | ConvertTo-Json -Compress)
} finally {
  Set-Date ($real + $clock.Elapsed) | Out-Null
  if (Test-Path $trace) { Copy-Item $trace "$out/trace.txt" }
  if (Test-Path $json) { Copy-Item $json "$out/data.json" }
}
