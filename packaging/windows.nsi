Unicode true
!include "MUI2.nsh"

Name "TuneBench ${VERSION}"
OutFile "${OUT}"
InstallDir "$PROGRAMFILES64\TuneBench"
RequestExecutionLevel admin
SetCompressor /SOLID lzma

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\TuneBench"
!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\tunebench.exe"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Polish"
!insertmacro MUI_LANGUAGE "English"

Section
    SetShellVarContext all
    SetRegView 64
    SetOutPath "$INSTDIR"
    File "/oname=tunebench.exe" "${EXE}"
    File "/oname=tunebench.ico" "${ICON}"
    WriteUninstaller "$INSTDIR\uninstall.exe"
    CreateShortcut "$SMPROGRAMS\TuneBench.lnk" "$INSTDIR\tunebench.exe" "" "$INSTDIR\tunebench.ico"
    CreateShortcut "$DESKTOP\TuneBench.lnk" "$INSTDIR\tunebench.exe" "" "$INSTDIR\tunebench.ico"
    WriteRegStr HKLM "${UNINSTALL}" "DisplayName" "TuneBench"
    WriteRegStr HKLM "${UNINSTALL}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKLM "${UNINSTALL}" "DisplayIcon" "$INSTDIR\tunebench.ico"
    WriteRegStr HKLM "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegDWORD HKLM "${UNINSTALL}" "NoModify" 1
    WriteRegDWORD HKLM "${UNINSTALL}" "NoRepair" 1
SectionEnd

Section "Uninstall"
    SetShellVarContext all
    SetRegView 64
    Delete "$SMPROGRAMS\TuneBench.lnk"
    Delete "$DESKTOP\TuneBench.lnk"
    Delete "$INSTDIR\tunebench.exe"
    Delete "$INSTDIR\tunebench.ico"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKLM "${UNINSTALL}"
SectionEnd
