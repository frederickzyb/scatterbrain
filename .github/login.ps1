# Start at login, measured at real logins of a standard user over a local
# remote desktop session: moving over from the Run key, how early the app
# starts, the light-up on a busy PC, and what uninstalling leaves.
param([Parameter(Mandatory)][string]$Installer, [Parameter(Mandatory)][string]$Previous)
$ErrorActionPreference = "Stop"
$out = "login"
New-Item -ItemType Directory -Force $out | Out-Null
. "$PSScriptRoot/common.ps1"

$user = "tester"; $pass = "Aa1!" + [guid]::NewGuid().ToString("N")
$share = "C:\logintest"
New-Item -ItemType Directory -Force $share | Out-Null
icacls $share /grant "*S-1-5-32-545:(OI)(CI)M" | Out-Null
Copy-Item $Installer "$share\new.exe"; Copy-Item $Previous "$share\previous.exe"
New-LocalUser $user -Password (ConvertTo-SecureString $pass -AsPlainText -Force) | Out-Null
Add-LocalGroupMember -Group Users -Member $user -ErrorAction SilentlyContinue
Add-LocalGroupMember -Group "Remote Desktop Users" -Member $user

$ts = "HKLM:\System\CurrentControlSet\Control\Terminal Server"
Set-ItemProperty $ts fDenyTSConnections 0
Set-ItemProperty "$ts\WinStations\RDP-Tcp" UserAuthentication 0
Set-Service TermService -StartupType Manual; Start-Service TermService
# no first-login animation or privacy page in front of the desktop
New-Item "HKLM:\SOFTWARE\Policies\Microsoft\Windows\OOBE" -Force | Out-Null
Set-ItemProperty "HKLM:\SOFTWARE\Policies\Microsoft\Windows\OOBE" DisablePrivacyExperience 1 -Type DWord
Set-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System" EnableFirstLogonAnimation 0 -Type DWord
New-Item "HKCU:\Software\Microsoft\Terminal Server Client" -Force | Out-Null
Set-ItemProperty "HKCU:\Software\Microsoft\Terminal Server Client" AuthenticationLevelOverride 0 -Type DWord
cmdkey /generic:TERMSRV/127.0.0.2 /user:$env:COMPUTERNAME\$user /pass:$pass | Out-Null

function UserProcess([string]$Name) {
  Get-CimInstance Win32_Process -Filter "Name='$Name'" | Where-Object { (Invoke-CimMethod -InputObject $_ -MethodName GetOwner).User -eq $user } | Select-Object -First 1
}
function Login {
  Start-Process mstsc -ArgumentList "/v:127.0.0.2", "/w:1000", "/h:700"
  for ($i = 0; $i -lt 240; $i++) {
    Start-Sleep -Milliseconds 500
    $e = UserProcess "explorer.exe"
    if ($e) { return $e.CreationDate }
    if ($i % 20 -eq 19) { Shot "login-wait-$i" }
  }
  throw "$user did not get a desktop"
}
function Logout {
  $id = (Get-Process -Id (UserProcess "explorer.exe").ProcessId).SessionId
  logoff $id
  for ($i = 0; (UserProcess "explorer.exe") -and $i -lt 60; $i++) { Start-Sleep 1 }
  Start-Sleep 5
  Get-Process mstsc -ErrorAction SilentlyContinue | Stop-Process -Force
}
# run a script inside the user's session, with the user's own rights
function AsUser([string]$Script) {
  Remove-Item "$share\step.*" -ErrorAction SilentlyContinue
  Set-Content "$share\step.ps1" "`$ErrorActionPreference = 'Stop'`n& { try { $Script } catch { `"failed: `$_`" } } *>&1 | Out-File $share\step.txt -Encoding utf8`nNew-Item $share\step.done"
  $a = New-ScheduledTaskAction -Execute powershell.exe -Argument "-ExecutionPolicy Bypass -WindowStyle Hidden -File $share\step.ps1"
  Register-ScheduledTask -TaskName logintest -Action $a -Principal (New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive) -Force | Out-Null
  Start-ScheduledTask -TaskName logintest
  for ($i = 0; -not (Test-Path "$share\step.done"); $i++) { if ($i -gt 120) { Shot "step-stuck"; throw "a step did not finish: $(Get-Content $share\step.txt -Raw)" }; Start-Sleep 1 }
  $t = Get-Content "$share\step.txt" -Raw
  Write-Host $t
  if ($t -match "failed: ") { throw "a step failed" }
  $t
}
$head = @'
$dir = "$env:LOCALAPPDATA\Scatterbrain"; $exe = "$dir\scatterbrain.exe"; $name = "Scatterbrain-$env:USERNAME"
$run = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$approved = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
function Install($p) { $p = Start-Process $p -ArgumentList "/S" -PassThru; [void]$p.Handle; $p.WaitForExit(); "installer exit $($p.ExitCode)" }
function State { cmd /c "schtasks /query /tn $name >nul 2>&1"; "task=$($LASTEXITCODE -eq 0) run=$([bool](Get-ItemProperty $run -ErrorAction SilentlyContinue).Scatterbrain) autostart=$((Get-Content $dir\scatterbrain.json -Raw | ConvertFrom-Json).settings.autostart)" }
'@
function Expect([string]$What, [string]$Text, [string]$Pattern) { if ($Text -notmatch $Pattern) { throw "$What : expected $Pattern" }; Write-Host "$What ok" }
$data = "C:\Users\$user\AppData\Local\Scatterbrain"
function Stamp([string]$What) {
  for ($i = 0; $i -lt 180; $i++) {
    $t = Get-Content "$data\trace.txt" -Raw -ErrorAction SilentlyContinue
    if ($t -match "(?m)^$What (\d+)") { return [DateTimeOffset]::FromUnixTimeMilliseconds([long]$Matches[1]).LocalDateTime }
    Start-Sleep -Milliseconds 500
  }
  Write-Host $t; Shot "no-stamp"; throw "no '$What' in the trace"
}

# ---- the old release sets the Run entry, the new one moves it to a task ----
[void](Login); Start-Sleep 20; Shot "01-first-login"
$t = AsUser ($head + @'

"admin: $(([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrators'))"
Install C:\logintest\previous.exe; Start-Process $exe; Start-Sleep 5; "before: $(State)"
Install C:\logintest\new.exe; Start-Sleep 6; "after: $(State)"
schtasks /query /tn $name /xml
New-Item "$dir\trace.on" -Force | Out-Null
# an ordinary startup app to compare with
Set-ItemProperty $run Marker 'cmd /c echo.>C:\logintest\marker'
Set-ItemProperty "HKCU:\Control Panel\Desktop" UserPreferencesMask ([byte[]](0x9E,0x3E,0x07,0x80,0x12,0,0,0)) -Type Binary
'@)
Expect "standard user" $t "admin: False"
Expect "the old release uses the Run key" $t "before: task=False run=True"
Expect "moved to the task" $t "after: task=True run=False autostart=True"
Shot "02-moved-over"
Logout

# ---- a fresh login: how early does it start ----
$desktop = Login
$started = Stamp "started login=true"; $shown = Stamp "cards shown"; Shot "03-cards-shown"
for ($i = 0; -not (Test-Path "$share\marker") -and $i -lt 120; $i++) { Start-Sleep -Milliseconds 500 }
$marker = (Get-Item "$share\marker").LastWriteTime
$lit = Stamp "light-up"
for ($i = 0; $i -lt 6; $i++) { Shot "04-light-up-$i"; Start-Sleep -Milliseconds 300 }
[void](Stamp "light-up done")
$s = [ordered]@{
  app_started = ($started - $desktop).TotalSeconds; cards_shown = ($shown - $desktop).TotalSeconds
  run_key_app_started = ($marker - $desktop).TotalSeconds; light_up = ($lit - $desktop).TotalSeconds
}
Write-Host "seconds after Explorer started: $($s | ConvertTo-Json -Compress)"
$s | ConvertTo-Json | Set-Content "$out/timing.json"
Copy-Item "$data\trace.txt" "$out/trace-calm.txt"
if ($s.app_started -gt 5) { throw "the app started late" }
if ($started -ge $marker) { throw "the app did not start before an ordinary startup app" }
Logout

# ---- a login on a busy PC: the cards are there, the light-up waits for the load to end ----
Remove-Item "$data\trace.txt"
$busy = 1..[Environment]::ProcessorCount | ForEach-Object { Start-Process powershell -ArgumentList "-Command", "while (`$true) {}" -WindowStyle Hidden -PassThru }
[void](Login); $shown = Stamp "cards shown"; Start-Sleep 12
Shot "05-busy"
if ((Get-Content "$data\trace.txt" -Raw) -match "light-up") { throw "the light-up did not wait for the load to end" }
$busy | Stop-Process -Force; $free = Get-Date
$lit = Stamp "light-up"; [void](Stamp "light-up done")
Write-Host ("the light-up came {0:n1} s after the load ended, {1:n1} s after the cards" -f ($lit - $free).TotalSeconds, ($lit - $shown).TotalSeconds)
Copy-Item "$data\trace.txt" "$out/trace-busy.txt"

# ---- an entry switched off in Task Manager stays off, switching on again works, uninstalling removes it ----
$t = AsUser ($head + @'

Start-Process $exe -ArgumentList "--quit" -Wait; Start-Sleep 2
schtasks /delete /tn $name /f
Set-ItemProperty $run Scatterbrain "`"$exe`""
New-Item $approved -Force | Out-Null; Set-ItemProperty $approved Scatterbrain ([byte[]](3,0,0,0,0,0,0,0,0,0,0,0)) -Type Binary
Start-Process $exe; Start-Sleep 5; "switched off: $(State)"
Start-Process $exe -ArgumentList "--quit" -Wait; Start-Sleep 2
(Get-Content "$dir\scatterbrain.json" -Raw) -replace '"autostart": false', '"autostart": true' | ForEach-Object { [IO.File]::WriteAllText("$dir\scatterbrain.json", $_) }
Start-Process $exe; Start-Sleep 5; "on again: $(State)"
$p = Start-Process "$dir\uninstall.exe" -ArgumentList "/S" -PassThru; [void]$p.Handle; $p.WaitForExit()
for ($i = 0; (Test-Path $exe) -and $i -lt 30; $i++) { Start-Sleep 1 }
Start-Sleep 2; "uninstalled: $(State)"
'@)
Expect "switched off in Task Manager" $t "switched off: task=False run=False autostart=False"
Expect "switched on" $t "on again: task=True run=False autostart=True"
Expect "uninstalled" $t "uninstalled: task=False run=False"
Logout
