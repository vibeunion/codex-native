; Codex Native Windows NSIS Installer Script
; Build with: makensis scripts/installer.nsi

!define PRODUCT_NAME "Codex Native"
!define PRODUCT_VERSION "0.2.0"
!define PRODUCT_PUBLISHER "Codex Native Team"
!define PRODUCT_EXE "codex-native.exe"
!define REG_UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Codex Native"

SetCompressor /SOLID lzma
Unicode True
RequestExecutionLevel user ; Install to User directory without requiring UAC admin elevation

Name "${PRODUCT_NAME} ${PRODUCT_VERSION}"
OutFile "..\target\Codex-Native-Setup-${PRODUCT_VERSION}-x64.exe"
InstallDir "$LOCALAPPDATA\Programs\Codex Native"

Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Section "MainSection" SEC01
    SetOutPath "$INSTDIR"
    File "..\target\release\codex-native.exe"
    
    ; Create Start Menu Shortcuts
    CreateDirectory "$SMPROGRAMS\Codex Native"
    CreateShortCut "$SMPROGRAMS\Codex Native\Codex Native.lnk" "$INSTDIR\${PRODUCT_EXE}" "" "$INSTDIR\${PRODUCT_EXE}" 0
    CreateShortCut "$DESKTOP\Codex Native.lnk" "$INSTDIR\${PRODUCT_EXE}" "" "$INSTDIR\${PRODUCT_EXE}" 0
    
    ; Create Uninstaller
    WriteUninstaller "$INSTDIR\uninstall.exe"
    
    ; Write Uninstall Registry Keys (HKCU)
    WriteRegStr HKCU "${REG_UNINSTALL}" "DisplayName" "${PRODUCT_NAME}"
    WriteRegStr HKCU "${REG_UNINSTALL}" "DisplayVersion" "${PRODUCT_VERSION}"
    WriteRegStr HKCU "${REG_UNINSTALL}" "Publisher" "${PRODUCT_PUBLISHER}"
    WriteRegStr HKCU "${REG_UNINSTALL}" "DisplayIcon" "$INSTDIR\${PRODUCT_EXE},0"
    WriteRegStr HKCU "${REG_UNINSTALL}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${REG_UNINSTALL}" "UninstallString" "$INSTDIR\uninstall.exe"
    WriteRegDWORD HKCU "${REG_UNINSTALL}" "NoModify" 1
    WriteRegDWORD HKCU "${REG_UNINSTALL}" "NoRepair" 1
SectionEnd

Section "Uninstall"
    ; Remove Shortcuts
    Delete "$DESKTOP\Codex Native.lnk"
    Delete "$SMPROGRAMS\Codex Native\Codex Native.lnk"
    RMDir "$SMPROGRAMS\Codex Native"
    
    ; Remove Installed Files
    Delete "$INSTDIR\${PRODUCT_EXE}"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
    
    ; Remove Registry Entry
    DeleteRegKey HKCU "${REG_UNINSTALL}"
SectionEnd
