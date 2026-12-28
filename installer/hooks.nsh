; What Alan's installer does besides Tauri's own: the service, the network driver, the certificate and alan:// links.
; The work with admin rights is in alan-service.exe (service\src\setup.rs).

!define MUI_WELCOMEPAGE_TEXT "This installs Alan, a private network for friends.$\r$\n$\r$\nIt adds a Windows service that runs only while Alan is open, the WireGuard project's network driver (wintun.dll), and, if this version has one, a certificate that Windows accepts for addresses ending in .alan and for nothing else.$\r$\n$\r$\nUninstalling Alan removes the service and the certificate."

; Always in Program Files: the service runs with full rights, so nobody else may write to its folder.
!macroundef MUI_PAGE_DIRECTORY
!macro MUI_PAGE_DIRECTORY
  !undef MUI_PAGE_CUSTOMFUNCTION_PRE
!macroend

!macro NSIS_HOOK_PREINSTALL
  StrCpy $INSTDIR "$PROGRAMFILES64\${PRODUCTNAME}"
  SetOutPath $INSTDIR
  ; The window would start the service again, so it closes first.
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  ${If} ${FileExists} "$INSTDIR\alan-service.exe"
    nsExec::ExecToStack '"$INSTDIR\alan-service.exe" stop'
    Pop $0
    Pop $1
    ${If} $0 != 0
      DetailPrint "$1"
      MessageBox MB_ICONSTOP "The older Alan could not be stopped. Restart Windows and try again.$\r$\n$\r$\n$1" /SD IDOK
      SetErrorLevel 2
      Abort
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "Setting up the service"
  nsExec::ExecToStack '"$INSTDIR\alan-service.exe" install'
  Pop $0
  Pop $1
  ${If} $0 != 0
    DetailPrint "$1"
    MessageBox MB_ICONSTOP "Alan could not be set up.$\r$\n$\r$\n$1" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
  WriteRegStr HKLM "Software\Classes\alan" "" "URL:Alan"
  WriteRegStr HKLM "Software\Classes\alan" "URL Protocol" ""
  WriteRegStr HKLM "Software\Classes\alan\shell\open\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  ; The box "Delete the application data" on the first page, or /DELETEAPPDATA
  StrCpy $2 ""
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    MessageBox MB_YESNO|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "Also delete your identity and your rooms on this PC? This cannot be undone: friends would have to invite you again, and rooms that you created could no longer be managed.$\r$\n$\r$\nChoose No to keep them for a later installation." /SD IDYES IDNO alan_keep
    StrCpy $2 " --forget"
    alan_keep:
  ${EndIf}
  ${If} ${FileExists} "$INSTDIR\alan-service.exe"
    nsExec::ExecToStack '"$INSTDIR\alan-service.exe" uninstall$2'
    Pop $0
    Pop $1
    ${If} $0 != 0
      DetailPrint "$1"
      MessageBox MB_YESNO|MB_ICONSTOP "Not everything could be removed. Delete the program anyway?$\r$\n$\r$\n$1" /SD IDNO IDYES alan_go_on
      SetErrorLevel 2
      Abort
      alan_go_on:
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  DeleteRegKey HKLM "Software\Classes\alan"
  ; Also what only an older version brought.
  Delete "$INSTDIR\alan-service.exe"
  Delete "$INSTDIR\wintun.dll"
  Delete "$INSTDIR\root.crt"
  Delete "$INSTDIR\old-roots.txt"
  RMDir "$INSTDIR"
!macroend
