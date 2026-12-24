; "hl2trx server" for Windows: the server (hl2trx.exe) and the program that keeps it by the clock (hl2trx-server.exe:
; server/crates/tray), in Program Files, with a Start menu entry, and Windows' firewall opened for it on private
; networks if wanted. Run again, or a newer one, it updates. /S: silently.
;
;   makensis -DVERSION=1.2.3 -DFROM=folder-with-both -DICON=hl2trx.ico -DOUT=setup.exe windows-server.nsi
Unicode true
ManifestDPIAware true
!include MUI2.nsh
!include x64.nsh
!include LogicLib.nsh
!include Sections.nsh
!include WinVer.nsh

!define NAME "hl2trx server"
!define TRAY "hl2trx-server.exe"
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\hl2trx-server"

Name "${NAME}"
OutFile "${OUT}"
InstallDir "$PROGRAMFILES64\${NAME}"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
BrandingText "hl2trx.com"
VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "${NAME}"
VIAddVersionKey FileDescription "${NAME} setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey LegalCopyright "GPL-3.0-or-later"

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_SMALLDESC
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "hl2trx server is installed"
!define MUI_FINISHPAGE_TEXT "It's in the Start menu. While it runs, its icon is by the clock (perhaps behind the arrow there): click it for the page in your browser, right-click it for its menu, where it can also be started when you sign in and opened to other computers."
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Start it, and open its page"
!define MUI_FINISHPAGE_RUN_FUNCTION Start
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Has the one that runs stop (it lets the radio go first), and makes sure that its files are free.
!macro Free un
Function ${un}Free
    ${If} ${FileExists} "$INSTDIR\${TRAY}"
        DetailPrint "Stopping the server, if it runs..."
        nsExec::Exec '"$INSTDIR\${TRAY}" --quit'
        Pop $0
    ${EndIf}
    again:
    ClearErrors
    ${If} ${FileExists} "$INSTDIR\hl2trx.exe"
        FileOpen $0 "$INSTDIR\hl2trx.exe" a
        ${If} ${Errors}
            MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "hl2trx server is running. Quit it from its icon's menu, by the clock, then Retry. (Another user of this computer may have it running.)" /SD IDCANCEL IDRETRY again
            SetErrorLevel 2
            Abort "hl2trx server is running"
        ${EndIf}
        FileClose $0
    ${EndIf}
FunctionEnd
!macroend
!insertmacro Free ""
!insertmacro Free "un."

; Not elevated, as setup is: by the desktop's own shell
Function Start
    Exec '"$WINDIR\explorer.exe" "$SMPROGRAMS\${NAME}.lnk"'
FunctionEnd

Section "hl2trx server (required)" Program
    SectionIn RO
    Call Free
    SetOutPath "$INSTDIR"
    File "${FROM}\hl2trx.exe"
    File "${FROM}\${TRAY}"
    File "/oname=README.txt" "${README}"
    WriteUninstaller "$INSTDIR\uninstall.exe"
    CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\${TRAY}" "" "" "" "" "" "The Hermes-Lite 2 transceiver's server"
    WriteRegStr HKLM "${KEY}" DisplayName "${NAME}"
    WriteRegStr HKLM "${KEY}" DisplayVersion "${VERSION}"
    WriteRegStr HKLM "${KEY}" DisplayIcon "$INSTDIR\${TRAY}"
    WriteRegStr HKLM "${KEY}" Publisher "madpsy"
    WriteRegStr HKLM "${KEY}" URLInfoAbout "https://hl2trx.com/"
    WriteRegStr HKLM "${KEY}" InstallLocation "$INSTDIR"
    WriteRegStr HKLM "${KEY}" UninstallString '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKLM "${KEY}" QuietUninstallString '"$INSTDIR\uninstall.exe" /S'
    WriteRegDWORD HKLM "${KEY}" NoModify 1
    WriteRegDWORD HKLM "${KEY}" NoRepair 1
    SectionGetSize ${Program} $0
    WriteRegDWORD HKLM "${KEY}" EstimatedSize $0
    ; (the rest as chosen: what was there and isn't now goes)
    nsExec::Exec 'netsh advfirewall firewall delete rule name="${NAME}"'
    Pop $0
    WriteRegDWORD HKLM "${KEY}" Network 0
    Delete "$DESKTOP\${NAME}.lnk"
SectionEnd

Section "Let it through Windows' firewall" Network
    nsExec::Exec 'netsh advfirewall firewall add rule name="${NAME}" dir=in action=allow program="$INSTDIR\hl2trx.exe" profile=private,domain enable=yes'
    Pop $0
    ${If} $0 != 0
        DetailPrint "Windows' firewall wasn't opened: it will ask when the server first needs it."
    ${EndIf}
    WriteRegDWORD HKLM "${KEY}" Network 1
SectionEnd

Section /o "Shortcut on the desktop" Desktop
    CreateShortcut "$DESKTOP\${NAME}.lnk" "$INSTDIR\${TRAY}"
SectionEnd

LangString NProgram 1033 "The server, and its icon by the clock."
LangString NNetwork 1033 "For radios, programs and other computers on private networks to reach it. Other computers get the page only once you let them, in its menu."
LangString NDesktop 1033 "Beside the one in the Start menu."
!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
!insertmacro MUI_DESCRIPTION_TEXT ${Program} $(NProgram)
!insertmacro MUI_DESCRIPTION_TEXT ${Network} $(NNetwork)
!insertmacro MUI_DESCRIPTION_TEXT ${Desktop} $(NDesktop)
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Function .onInit
    ${IfNot} ${RunningX64}
    ${OrIfNot} ${AtLeastWin10}
        MessageBox MB_OK|MB_ICONSTOP "hl2trx server needs 64-bit Windows 10 or later." /SD IDOK
        SetErrorLevel 3
        Abort
    ${EndIf}
    SetRegView 64
    SetShellVarContext all
    ; (an update: as chosen last time)
    ReadRegStr $0 HKLM "${KEY}" InstallLocation
    ${If} $0 != ""
        StrCpy $INSTDIR $0
        ReadRegDWORD $1 HKLM "${KEY}" Network
        ${If} $1 = 0
            !insertmacro UnselectSection ${Network}
        ${EndIf}
        ${If} ${FileExists} "$DESKTOP\${NAME}.lnk"
            !insertmacro SelectSection ${Desktop}
        ${EndIf}
    ${EndIf}
FunctionEnd

Function un.onInit
    SetRegView 64
    SetShellVarContext all
FunctionEnd

Section "Uninstall"
    Call un.Free
    ; (the installer's, and those that Windows made when it asked)
    nsExec::Exec 'netsh advfirewall firewall delete rule name=all program="$INSTDIR\hl2trx.exe"'
    Pop $0
    ; (started at sign-in, from its menu: src/login.rs)
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${NAME}"
    Delete "$SMPROGRAMS\${NAME}.lnk"
    Delete "$DESKTOP\${NAME}.lnk"
    Delete "$INSTDIR\hl2trx.exe"
    Delete "$INSTDIR\${TRAY}"
    Delete "$INSTDIR\README.txt"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKLM "${KEY}"
    DetailPrint "Your settings and logbooks are kept, in the hl2trx folder of your AppData\Roaming."
SectionEnd
