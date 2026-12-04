Target amd64-unicode
Unicode true
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "LogicLib.nsh"

!define APP "ExtraIcon"
!define VERSION "0.5.0"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\ExtraIconFolder"
!define MENU_KEY "Software\Classes\Directory\shell\ExtraIconFolder"
!ifndef APP_EXE
    !define APP_EXE "..\target\x86_64-pc-windows-gnu\release\ExtraIconFolder.exe"
!endif

Name "${APP}"
OutFile "..\dist\ExtraIcon.exe"
InstallDir "$LOCALAPPDATA\Programs\ExtraIconFolder"
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"
RequestExecutionLevel user

!define MUI_ICON "..\assets\app.ico"
!define MUI_UNICON "..\assets\app.ico"
!define MUI_WELCOMEPAGE_TITLE "Cài đặt ExtraIcon"
!define MUI_WELCOMEPAGE_TEXT "Thay đổi biểu tượng thư mục Windows từ menu chuột phải hoặc chọn icon trong ExtraIcon.$\r$\n$\r$\nỨng dụng được cài cho tài khoản hiện tại."
!define MUI_FINISHPAGE_RUN "$INSTDIR\ExtraIconFolder.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Mở ExtraIcon"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Vietnamese"

VIProductVersion "0.5.0.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "FileDescription" "Bộ cài ExtraIcon"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!macro CheckClosed
    FindWindow $0 "ExtraIconFolder.Window" ""
    ${If} $0 != 0
        MessageBox MB_OK|MB_ICONEXCLAMATION "Hãy đóng ExtraIcon trước khi tiếp tục." /SD IDOK
        SetErrorLevel 2
        Abort
    ${EndIf}
!macroend

Function .onInit
    SetShellVarContext current
    SetRegView 64
    !insertmacro CheckClosed
FunctionEnd

Function un.onInit
    SetShellVarContext current
    SetRegView 64
    !insertmacro CheckClosed
FunctionEnd

Section "${APP}" Main
    SetOutPath "$INSTDIR"

    ; Install the Explorer menu by default. On upgrade, respect a previous choice to turn it off.
    ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "InstallLocation"
    StrCpy $1 1
    ${If} $0 != ""
        ReadRegStr $0 HKCU "${MENU_KEY}\shell\01Open\command" ""
        ${If} $0 == ""
            ReadRegStr $0 HKCU "${MENU_KEY}\command" ""
        ${EndIf}
        ${If} $0 == ""
            StrCpy $1 0
        ${EndIf}
    ${EndIf}

    File /oname=ExtraIconFolder.exe "${APP_EXE}"
    File "..\dist\ExtraIconFolder.Menu.msix"
    File "..\dist\ExtraIconFolder.Menu.cer"
    File "..\assets\OFL-Inter.txt"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\ExtraIconFolder.exe,0"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1

    ${If} $1 == 1
        ClearErrors
        ExecWait '"$INSTDIR\ExtraIconFolder.exe" --register-menu' $0
        ${If} ${Errors}
        ${OrIf} $0 != 0
            MessageBox MB_OK|MB_ICONEXCLAMATION "Đã cài ứng dụng. Bạn có thể bật menu chuột phải trong tab Cài đặt." /SD IDOK
        ${EndIf}
    ${EndIf}
    ClearErrors
    ExecWait '"$INSTDIR\ExtraIconFolder.exe" --update-modern-menu' $0
    ${If} ${Errors}
    ${OrIf} $0 != 0
        MessageBox MB_OK|MB_ICONEXCLAMATION "Đã cài ứng dụng. Nếu dùng menu chính, hãy mở Cài đặt → Chứng chỉ… để cài chứng chỉ mới rồi bật lại menu." /SD IDOK
    ${Else}
        Delete "$INSTDIR\ExtraIconFolderMenu.dll"
    ${EndIf}
    Delete "$INSTDIR\NotoSans-license.txt"
    Delete "$SMPROGRAMS\ExtraIconFolder.lnk"
    CreateShortcut "$SMPROGRAMS\ExtraIcon.lnk" "$INSTDIR\ExtraIconFolder.exe"
SectionEnd

Section "Uninstall"
    IfFileExists "$INSTDIR\ExtraIconFolder.exe" 0 skipModern
        ClearErrors
        ExecWait '"$INSTDIR\ExtraIconFolder.exe" --remove-modern-menu' $0
        ${If} ${Errors}
        ${OrIf} $0 != 0
            MessageBox MB_OK|MB_ICONEXCLAMATION "Windows chưa gỡ được menu chính. Hãy tắt menu trong ExtraIcon trước khi gỡ ứng dụng." /SD IDOK
            SetErrorLevel 3
            Abort
        ${EndIf}
    skipModern:
    IfFileExists "$INSTDIR\ExtraIconFolder.exe" 0 +2
        ExecWait '"$INSTDIR\ExtraIconFolder.exe" --unregister-menu'
    DeleteRegKey HKCU "${MENU_KEY}"
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
    Delete "$SMPROGRAMS\ExtraIconFolder.lnk"
    Delete "$SMPROGRAMS\ExtraIcon.lnk"
    Delete "$INSTDIR\ExtraIconFolder.exe"
    Delete /REBOOTOK "$INSTDIR\ExtraIconFolderMenu.dll"
    Delete "$INSTDIR\ExtraIconFolder.Menu.msix"
    Delete "$INSTDIR\ExtraIconFolder.Menu.cer"
    Delete "$INSTDIR\OFL-Inter.txt"
    Delete "$INSTDIR\NotoSans-license.txt"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"
SectionEnd
