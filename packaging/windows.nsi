Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"
!include "WinVer.nsh"
Name "RustBrAuto 0.1.0-alpha.1"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\RustBrAuto"
InstallDirRegKey HKCU "Software\RustBrAuto" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "0.1.0.1"
VIAddVersionKey "ProductName" "RustBrAuto"
VIAddVersionKey "FileDescription" "RustBrAuto per-user installer (unsigned development release)"
VIAddVersionKey "FileVersion" "0.1.0-alpha.1"
VIAddVersionKey "LegalCopyright" "RustBrAuto contributors"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  SetRegView 64
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_OK|MB_ICONSTOP "RustBrAuto requires Windows 10 or Windows 11."
    Abort
  ${EndIf}
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "RustBrAuto requires 64-bit Windows 10 or Windows 11."
    Abort
  ${EndIf}
FunctionEnd
Function un.onInit
  SetRegView 64
FunctionEnd

Section "RustBrAuto"
  SetOutPath "$INSTDIR"
  File "${STAGE}\RustBrAuto.exe"
  File "${STAGE}\MicrosoftEdgeWebview2Setup.exe"
  File "${STAGE}\README.md"
  File "${STAGE}\USER-GUIDE.md"
  File "${STAGE}\LIMITATIONS.md"
  File "${STAGE}\SECURITY.md"
  File "${STAGE}\LICENSE-MIT"
  File "${STAGE}\LICENSE-APACHE"
  File "${STAGE}\THIRD-PARTY-NOTICES.txt"
  File "${STAGE}\DEPENDENCIES.json"
  ExecWait '"$INSTDIR\RustBrAuto.exe" --check-runtime' $0
  ${If} $0 != 0
    IfSilent runtime_missing
    MessageBox MB_YESNO|MB_ICONQUESTION "Microsoft Edge WebView2 Runtime is required. Install it using the included Microsoft-signed bootstrapper? This needs an Internet connection." IDNO runtime_missing
    ExecWait '"$INSTDIR\MicrosoftEdgeWebview2Setup.exe" /silent /install' $0
    ExecWait '"$INSTDIR\RustBrAuto.exe" --check-runtime' $0
    ${If} $0 != 0
      Goto runtime_missing
    ${EndIf}
    Goto runtime_done
    runtime_missing:
      DetailPrint "WebView2 runtime missing. Run MicrosoftEdgeWebview2Setup.exe before starting RustBrAuto."
      IfSilent runtime_done
      MessageBox MB_OK "Install Microsoft WebView2 Runtime before starting RustBrAuto. The bootstrapper is included in the installation directory."
    runtime_done:
  ${EndIf}
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateDirectory "$SMPROGRAMS\RustBrAuto"
  CreateShortcut "$SMPROGRAMS\RustBrAuto\RustBrAuto.lnk" "$INSTDIR\RustBrAuto.exe"
  CreateShortcut "$SMPROGRAMS\RustBrAuto\Uninstall.lnk" "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "Software\RustBrAuto" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustBrAuto" "DisplayName" "RustBrAuto 0.1.0-alpha.1 (unsigned)"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustBrAuto" "DisplayVersion" "0.1.0-alpha.1"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustBrAuto" "UninstallString" '$\"$INSTDIR\Uninstall.exe$\"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustBrAuto" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustBrAuto" "NoRepair" 1
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\RustBrAuto.exe"
  Delete "$INSTDIR\MicrosoftEdgeWebview2Setup.exe"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\USER-GUIDE.md"
  Delete "$INSTDIR\LIMITATIONS.md"
  Delete "$INSTDIR\SECURITY.md"
  Delete "$INSTDIR\LICENSE-MIT"
  Delete "$INSTDIR\LICENSE-APACHE"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  Delete "$INSTDIR\DEPENDENCIES.json"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\RustBrAuto\RustBrAuto.lnk"
  Delete "$SMPROGRAMS\RustBrAuto\Uninstall.lnk"
  RMDir "$SMPROGRAMS\RustBrAuto"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\RustBrAuto"
  DeleteRegKey HKCU "Software\RustBrAuto"
  ; User workspaces and vaults are deliberately preserved.
SectionEnd
