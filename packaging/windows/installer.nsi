
Unicode true
ManifestDPIAware true
RequestExecutionLevel user

!ifndef APP_VERSION
  !error "APP_VERSION is required"
!endif
!ifndef OUT_FILE
  !error "OUT_FILE is required"
!endif
!ifndef FILES_NSH
  !error "FILES_NSH is required"
!endif
!ifndef MANIFEST_FILE
  !error "MANIFEST_FILE is required"
!endif
!ifndef VCREDIST
  !error "VCREDIST is required"
!endif
!ifndef EST_SIZE_KB
  !define EST_SIZE_KB 0
!endif

!ifdef FAST_COMPRESSION
  SetCompressor zlib
!else
  SetCompressor /SOLID lzma
  SetCompressorDictSize 32
!endif

!ifndef APP_NAME
  !define APP_NAME "Kbach Search"
!endif
!define APP_EXE "kbach-search.exe"
!define MANIFEST_NAME "install-manifest.txt"
!ifndef UNINST_KEY
  !define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\KbachSearch"
!endif
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!ifndef RUN_VALUE
  !define RUN_VALUE "kbach-search"
!endif
!define ERROR_ALREADY_EXISTS 183
!ifndef APP_MUTEX
  !define APP_MUTEX "Local\kbach-search-instance"
!endif
!ifndef APP_DATA_DIR
  !define APP_DATA_DIR "$LOCALAPPDATA\kbach-search"
!endif
!define UPDATE_WAIT_ATTEMPTS 120
!define UPDATE_WAIT_MS 250
!getdllversion "${VCREDIST}" VC_
!define VC_VERSION "${VC_1}.${VC_2}.${VC_3}.${VC_4}"

Name "${APP_NAME}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\${APP_NAME}"
InstallDirRegKey HKCU "${UNINST_KEY}" "InstallLocation"
BrandingText "${APP_NAME} ${APP_VERSION}"

VIProductVersion "${APP_VERSION}.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "FileDescription" "${APP_NAME} Setup"
VIAddVersionKey "LegalCopyright" "Kbach Search"
VIAddVersionKey "FileVersion" "${APP_VERSION}"
VIAddVersionKey "ProductVersion" "${APP_VERSION}"

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"
!include "Sections.nsh"
!include "WordFunc.nsh"
!include "FileFunc.nsh"

Var UpdateMode

!define MUI_ABORTWARNING
!define MUI_ICON "${__FILEDIR__}\..\..\assets\icon.ico"
!define MUI_UNICON "${__FILEDIR__}\..\..\assets\icon.ico"
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Launch ${APP_NAME}"
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchApp

!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"


!macro CheckNotRunningFn un
Function ${un}CheckNotRunning
  Push $R0
  Push $R1
  check:
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "${APP_MUTEX}") p .R0 ?e'
  Pop $R1
  StrCmp $R0 0 clear
  System::Call 'kernel32::CloseHandle(p R0)'
  StrCmp $R1 ${ERROR_ALREADY_EXISTS} running clear
  running:
  IfSilent silentfail
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${APP_NAME} is running. Right-click its tray icon, choose Quit, then select Retry." IDRETRY check
  Abort
  silentfail:
  SetErrorLevel 5
  Abort
  clear:
  Pop $R1
  Pop $R0
FunctionEnd
!macroend
!insertmacro CheckNotRunningFn ""
!insertmacro CheckNotRunningFn "un."

!macro ValidRelFn un
Function ${un}ValidRel
  Exch $0
  Push $1
  Push $2
  Push $3
  StrCmp $0 "" bad
  StrCpy $1 $0 1
  StrCmp $1 "\" bad
  StrCmp $1 "/" bad
  StrLen $2 $0
  StrCpy $3 0
  scan:
  IntCmp $3 $2 ok 0 ok
  StrCpy $1 $0 1 $3
  StrCmp $1 ":" bad
  StrCmp $1 "*" bad
  StrCmp $1 "?" bad
  StrCpy $1 $0 2 $3
  StrCmp $1 ".." bad
  IntOp $3 $3 + 1
  Goto scan
  ok:
  StrCpy $0 1
  Goto done
  bad:
  StrCpy $0 0
  done:
  Pop $3
  Pop $2
  Pop $1
  Exch $0
FunctionEnd
!macroend
!insertmacro ValidRelFn ""
!insertmacro ValidRelFn "un."

!macro RemoveOwnedFn un
Function ${un}RemoveOwned
  Exch $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  Push $R5
  IfFileExists "$R0\${MANIFEST_NAME}" 0 done
  FileOpen $R1 "$R0\${MANIFEST_NAME}" r
  IfErrors done
  next:
  FileRead $R1 $R2
  IfErrors eof
  trim:
  StrCpy $R3 $R2 1 -1
  StrCmp $R3 "$\n" cut
  StrCmp $R3 "$\r" cut
  Goto trimmed
  cut:
  StrCpy $R2 $R2 -1
  Goto trim
  trimmed:
  StrCpy $R3 $R2 2
  StrCpy $R4 $R2 "" 2
  Push $R4
  Call ${un}ValidRel
  Pop $R5
  StrCmp $R5 1 0 next
  StrCmp $R3 "F|" file
  StrCmp $R3 "D|" dir next
  file:
  Delete "$R0\$R4"
  Goto next
  dir:
  RMDir "$R0\$R4"
  Goto next
  eof:
  FileClose $R1
  Delete "$R0\${MANIFEST_NAME}"
  done:
  Pop $R5
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd
!macroend
!insertmacro RemoveOwnedFn ""
!insertmacro RemoveOwnedFn "un."


Function LaunchApp
  SetOutPath "$INSTDIR"
  Exec '"$INSTDIR\${APP_EXE}"'
FunctionEnd

Function WaitForApp
  Push $R0
  Push $R1
  Push $R2
  StrCpy $R2 0
  wait:
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "${APP_MUTEX}") p .R0 ?e'
  Pop $R1
  StrCmp $R0 0 +2
  System::Call 'kernel32::CloseHandle(p R0)'
  StrCmp $R1 ${ERROR_ALREADY_EXISTS} busy
  IfFileExists "$INSTDIR\${APP_EXE}" 0 done
  ClearErrors
  FileOpen $R0 "$INSTDIR\${APP_EXE}" a
  IfErrors busy
  FileClose $R0
  Goto done
  busy:
  IntOp $R2 $R2 + 1
  IntCmp $R2 ${UPDATE_WAIT_ATTEMPTS} timeout
  Sleep ${UPDATE_WAIT_MS}
  Goto wait
  timeout:
  Pop $R2
  Pop $R1
  Pop $R0
  SetErrorLevel 5
  Abort
  done:
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd

Function GuardInstallDir
  StrLen $0 "$INSTDIR"
  ${If} $0 <= 3
    MessageBox MB_OK|MB_ICONSTOP "Choose a folder, not a drive root."
    SetErrorLevel 4
    Abort
  ${EndIf}
FunctionEnd

Function VCRuntimeInstalled
  SetRegView 64
  ClearErrors
  ReadRegDWORD $1 HKLM "SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64" "Installed"
  ReadRegDWORD $2 HKLM "SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64" "Major"
  ReadRegDWORD $3 HKLM "SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64" "Minor"
  ReadRegDWORD $4 HKLM "SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64" "Bld"
  ReadRegDWORD $5 HKLM "SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64" "Rbld"
  SetRegView 32
  StrCpy $0 0
  IfErrors done
  ${If} $1 = 1
    ${VersionCompare} "$2.$3.$4.$5" "${VC_VERSION}" $6
    ${If} $6 != 2
      StrCpy $0 1
    ${EndIf}
  ${EndIf}
  done:
FunctionEnd

Function EnsureVCRuntime
  Call VCRuntimeInstalled
  StrCmp $0 1 done
  InitPluginsDir
  File "/oname=$PLUGINSDIR\vc_redist.x64.exe" "${VCREDIST}"
  DetailPrint "Installing Microsoft Visual C++ runtime (x64)"
  IfSilent quiet
  ExecShellWait "runas" "$PLUGINSDIR\vc_redist.x64.exe" "/install /passive /norestart" SW_SHOWNORMAL
  Goto recheck
  quiet:
  ExecShellWait "runas" "$PLUGINSDIR\vc_redist.x64.exe" "/install /quiet /norestart" SW_HIDE
  recheck:
  Call VCRuntimeInstalled
  StrCmp $0 1 done
  IfSilent 0 +3
  SetErrorLevel 6
  Abort
  MessageBox MB_OK|MB_ICONSTOP "The Microsoft Visual C++ runtime (x64) is required and was not installed. ${APP_NAME} was not installed. Run Setup again and accept the Windows permission prompt."
  Abort
  done:
FunctionEnd

Section "${APP_NAME}" SecMain
  SectionIn RO
  ${If} $UpdateMode == 1
    Call WaitForApp
  ${EndIf}
  Call CheckNotRunning
  Call GuardInstallDir
  Call EnsureVCRuntime

  ReadRegStr $R8 HKCU "${UNINST_KEY}" "InstallLocation"
  ${If} $R8 != ""
  ${AndIf} $R8 != $INSTDIR
    Push $R8
    Call RemoveOwned
    Delete "$R8\uninstall.exe"
    RMDir "$R8"
  ${EndIf}
  Push $INSTDIR
  Call RemoveOwned

  CreateDirectory "$INSTDIR"
  !include "${FILES_NSH}"
  SetOutPath "$INSTDIR"
  File "/oname=${MANIFEST_NAME}" "${MANIFEST_FILE}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  ; Windows Defender scans a new executable on its first run, about 1.3 s for this one. Pay it during setup.
  ExecWait '"$INSTDIR\${APP_EXE}" --version'

  CreateShortcut "$SMPROGRAMS\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0

  ReadRegStr $0 HKCU "${RUN_KEY}" "${RUN_VALUE}"
  ${If} $0 != ""
    StrCpy $1 '"$INSTDIR\${APP_EXE}"'
    StrLen $2 $1
    StrCpy $3 $0 $2
    ${If} $R8 != ""
      StrCpy $4 '"$R8\${APP_EXE}"'
      StrLen $5 $4
      StrCpy $6 $0 $5
    ${Else}
      StrCpy $6 ""
      StrCpy $4 "-"
    ${EndIf}
    ${If} $3 == $1
    ${OrIf} $6 == $4
      WriteRegStr HKCU "${RUN_KEY}" "${RUN_VALUE}" '$1 --background'
    ${EndIf}
  ${EndIf}

  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "${APP_NAME}"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE},0"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" ${EST_SIZE_KB}
SectionEnd

Section /o "Desktop shortcut" SecDesktop
  SetOutPath "$INSTDIR"
  CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
SectionEnd

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "${APP_NAME} requires 64-bit Windows (x64)."
    SetErrorLevel 3
    Abort
  ${EndIf}
  IfFileExists "$DESKTOP\${APP_NAME}.lnk" 0 +2
  SectionSetFlags ${SecDesktop} ${SF_SELECTED}
  ; NSIS cuts ` /D=...` off the command line before GetParameters sees it.
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
  ${AndIf} $1 == ""
    StrCpy $UpdateMode 1
  ${EndIf}
FunctionEnd

Function .onInstSuccess
  ${If} $UpdateMode == 1
  ${AndIf} ${Silent}
    Call LaunchApp
  ${EndIf}
FunctionEnd

Function .onInstFailed
  ${If} $UpdateMode == 1
  ${AndIf} ${Silent}
  ${AndIf} ${FileExists} "$INSTDIR\${APP_EXE}"
    GetErrorLevel $0
    SetOutPath "$INSTDIR"
    Exec '"$INSTDIR\${APP_EXE}" --update-failed $0'
  ${EndIf}
FunctionEnd


Section "Uninstall"
  Call un.CheckNotRunning

  IfFileExists "$INSTDIR\${MANIFEST_NAME}" +2 0
  MessageBox MB_OK|MB_ICONEXCLAMATION "${MANIFEST_NAME} is missing, so installed files cannot be identified and will be left in place. Shortcuts and registry entries are still removed."
  Push $INSTDIR
  Call un.RemoveOwned
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  ReadRegStr $R8 HKCU "${UNINST_KEY}" "InstallLocation"
  StrCmp $R8 $INSTDIR 0 skip_registration
  Delete "$SMPROGRAMS\${APP_NAME}.lnk"
  Delete "$DESKTOP\${APP_NAME}.lnk"

  ReadRegStr $0 HKCU "${RUN_KEY}" "${RUN_VALUE}"
  StrCpy $1 '"$INSTDIR\${APP_EXE}"'
  StrLen $2 $1
  StrCpy $3 $0 $2
  ${If} $0 != ""
  ${AndIf} $3 == $1
    DeleteRegValue HKCU "${RUN_KEY}" "${RUN_VALUE}"
  ${EndIf}

  DeleteRegKey HKCU "${UNINST_KEY}"
  ; The meaning-search model the app downloaded on demand (424 MB); it can always be downloaded again.
  RMDir /r "${APP_DATA_DIR}\models\granite-r1-107m"
  RMDir "${APP_DATA_DIR}\models"
  RMDir /r "${APP_DATA_DIR}\updates"
  skip_registration:
SectionEnd
