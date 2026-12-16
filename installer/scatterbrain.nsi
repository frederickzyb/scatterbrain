; Per-user NSIS installer for Scatterbrain. Built in CI with makensis.
Unicode true
ManifestDPIAware true
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"

!define NAME "Scatterbrain"
; CI passes /DVERSION= from app/Cargo.toml so the installer name matches the build
!ifndef VERSION
  !define VERSION "1.4.0"
!endif
!define EXE "scatterbrain.exe"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"

Name "${NAME}"
OutFile "..\dist\${NAME}_${VERSION}_x64-setup.exe"
InstallDir "$LOCALAPPDATA\${NAME}"
; updates go where the app already is, also when it was installed elsewhere
InstallDirRegKey HKCU "${UNINST_KEY}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText " "

!define MUI_ICON "..\app\assets\icon.ico"
!define MUI_UNICON "..\app\assets\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Start ${NAME}"
!define MUI_FINISHPAGE_NOREBOOTSUPPORT

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Var WasRunning

; Close a running copy so its exe can be replaced. It is first asked to quit,
; which lets it save; only if the exe is still locked after 3 s is it ended,
; and if even that does not free it within another 3 s the locked exe is moved
; aside (Windows allows renaming a running program) so the new one can be
; written anyway. No step can end in a file error.
!macro CloseApp un
Function ${un}CloseApp
  StrCpy $WasRunning 0
  System::Call 'kernel32::OpenMutexW(i 0x00100000, i 0, w "Local\ScatterbrainSingleInstance") p .r0'
  ${If} $0 != 0
    System::Call 'kernel32::CloseHandle(p r0)'
    StrCpy $WasRunning 1
    ; the quit message the app's --quit flag sends (WM_APP + 6); releases
    ; before 1.3.0 ignore it and are ended after the wait below
    FindWindow $0 "Scatterbrain"
    ${If} $0 != 0
      System::Call 'user32::PostMessageW(p r0, i 0x8006, p 0, p 0)'
    ${EndIf}
  ${EndIf}
  Delete "$INSTDIR\scatterbrain.old.exe"
  StrCpy $1 0
  ${DoWhile} ${FileExists} "$INSTDIR\${EXE}"
    ClearErrors
    FileOpen $2 "$INSTDIR\${EXE}" a
    ${IfNot} ${Errors}
      FileClose $2
      ${Break}
    ${EndIf}
    IntOp $1 $1 + 1
    ${If} $1 == 30
      nsExec::Exec 'taskkill /IM ${EXE} /F'
      Pop $2
    ${ElseIf} $1 >= 60
      Rename "$INSTDIR\${EXE}" "$INSTDIR\scatterbrain.old.exe"
      ${Break}
    ${EndIf}
    Sleep 100
  ${Loop}
FunctionEnd
!macroend
!insertmacro CloseApp ""
!insertmacro CloseApp "un."

Section "Install"
  SetOutPath "$INSTDIR"
  ; Upgrades run over the old files. The data file is never touched here, and
  ; the app sets up its own start at login.
  Call CloseApp
  File "..\target\release\${EXE}"
  File "..\app\assets\fonts\OFL.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "${NAME}"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" "$0"
  ; a silent update of a running copy (the in-app update) starts it again;
  ; an interactive install offers that on its last page
  ${If} ${Silent}
  ${AndIf} $WasRunning == 1
    Exec '"$INSTDIR\${EXE}"'
  ${EndIf}
SectionEnd

Section "Uninstall"
  Call un.CloseApp
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\scatterbrain.old.exe"
  Delete "$INSTDIR\OFL.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  ; the app starts through a task, or the Run key where Windows refuses that
  ReadEnvStr $0 USERNAME
  nsExec::Exec 'schtasks /delete /tn "${NAME}-$0" /f'
  Pop $0
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${NAME}"
  DeleteRegKey HKCU "${UNINST_KEY}"
SectionEnd
