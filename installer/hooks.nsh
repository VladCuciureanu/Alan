; What Alan's installer does besides Tauri's own: the service, the network driver, the certificate, alan:// links
; and files that end in .alan.
; The work with admin rights is in alan-service.exe (service\src\setup.rs).
;
; Both programs here run with admin rights, so they never touch a folder that the user can write to: he, or a program
; of his, could have put a junction there. NSIS's own folder for plugins is closed to him.

!define ALAN_SUMS_SCRIPT "${__FILEDIR__}\sums.ps1"
!ifndef ALAN_SUMS
  !define ALAN_SUMS "${__FILEDIR__}\..\target\installer\sums.txt"
!endif

; Short, but it names everything that stays on the system. A certificate must never come unannounced.
!if /FileExists "${__FILEDIR__}\..\target\installer\files\root.crt"
  !define ALAN_ADDS "a Windows service, a network driver, and a certificate that is valid only for .alan addresses. Uninstalling Alan removes the service and the certificate."
!else
  !define ALAN_ADDS "a Windows service and a network driver. Uninstalling Alan removes the service."
!endif
!define MUI_WELCOMEPAGE_TEXT "This will install Alan, a private network for friends, on your computer.$\r$\n$\r$\nSetup also adds ${ALAN_ADDS}$\r$\n$\r$\nClick Next to continue."

; Always in Program Files: the service runs with full rights, so nobody else may write to its folder.
!macroundef MUI_PAGE_DIRECTORY
!macro MUI_PAGE_DIRECTORY
  !undef MUI_PAGE_CUSTOMFUNCTION_PRE

  ; A newer installer that somebody starts by hand is an update. Tauri would ask whether to uninstall first, and does not
  ; in a passive update, so that is switched on for that page only. It stands here because Tauri's variables exist by now.
  Function AlanAfterWelcome
    ReadRegStr $0 HKLM "${UNINSTKEY}" "DisplayVersion"
    ${If} $0 != ""
      nsis_tauri_utils::SemverCompare "${VERSION}" $0
      Pop $1
      ${If} $1 = 1
        StrCpy $AlanByHand 1
        StrCpy $PassiveMode 1
        StrCpy $UpdateMode 1
      ${EndIf}
    ${EndIf}
  FunctionEnd
!macroend

; The next page that Tauri makes is the first one.
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE AlanAfterWelcome

; 1 while AlanAfterWelcome has switched the passive update on.
Var AlanByHand
; 1 while Alan has ended for an update from his own window and has to come back, also if nothing was installed.
Var AlanComesBack

; 1 while an older version is stopped and its service disabled, before the new files are checked.
Var AlanStopped
; When the window of the older version was made. It is the first file that is replaced.
Var AlanMade
Var AlanMadeHigh

; Tauri makes Alan the program for .alan files, and keeps what was there before in "Alan.Code_backup". It also does so when Alan
; is there already, and then the backup is Alan himself. So what was there is read first, and written back afterwards.
!define ALAN_ENDING "Software\Classes\.alan"
!define ALAN_CLASS "Alan.Code"
; The program that .alan files belong to if that is not Alan, else empty.
Var AlanOther

!macro ALAN_READ_ENDING
  ReadRegStr $AlanOther HKLM "${ALAN_ENDING}" ""
  ${If} $AlanOther == "${ALAN_CLASS}"
    StrCpy $AlanOther ""
  ${EndIf}
!macroend

; Every end of the installation before all files are there comes here.
Function .onInstFailed
  ${If} $AlanStopped = 1
    StrCpy $1 ""
    ClearErrors
    GetFileTime "$INSTDIR\Alan.exe" $3 $4
    ${If} "$3 $4" == "$AlanMadeHigh $AlanMade"
      nsExec::ExecToStack '"$INSTDIR\alan-service.exe" install'
      Pop $0
      Pop $1
    ${Else}
      StrCpy $0 1
    ${EndIf}
    ${If} $0 != 0
      StrCpy $AlanComesBack 0
    ${EndIf}
    ${If} $0 == 0
      MessageBox MB_ICONINFORMATION "Nothing was changed: the Alan that was installed before can be used again." /SD IDOK
    ${Else}
      MessageBox MB_ICONSTOP "Alan is switched off and cannot be used now. Restart Windows and run this installer again.$\r$\n$\r$\n$1" /SD IDOK
    ${EndIf}
  ${EndIf}
  ${If} $AlanComesBack = 1
    nsis_tauri_utils::RunAsUser "$INSTDIR\Alan.exe" ""
  ${EndIf}
  SetErrorLevel 2
FunctionEnd

; Leaves in $2 the name of a file that somebody holds. One that has just ended may take a moment.
!macro ALAN_IS_FREE FILE
  ${If} ${FileExists} "$INSTDIR\${FILE}"
    StrCpy $3 0
    ${Do}
      ClearErrors
      FileOpen $0 "$INSTDIR\${FILE}" a
      ${IfNot} ${Errors}
        FileClose $0
        ${ExitDo}
      ${EndIf}
      IntOp $3 $3 + 1
      ${If} $3 = 10
        StrCpy $2 "${FILE}"
        ${ExitDo}
      ${EndIf}
      Sleep 500
    ${Loop}
    ClearErrors
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro ALAN_READ_ENDING
  StrCpy $INSTDIR "$PROGRAMFILES64\${PRODUCTNAME}"
  ${If} $AlanByHand = 1
    StrCpy $AlanByHand 0
    StrCpy $PassiveMode 0
    StrCpy $UpdateMode 0
  ${ElseIf} $PassiveMode = 1
  ${AndIf} $UpdateMode = 1
    StrCpy $AlanComesBack 1
  ${EndIf}
  ; Tauri would download Microsoft's installer into the user's folder and run it with admin rights.
  ${If} $Webview2Version == ""
    DetailPrint "Microsoft Edge WebView2 is missing: https://go.microsoft.com/fwlink/p/?LinkId=2124703"
    MessageBox MB_ICONEXCLAMATION "Alan needs Microsoft Edge WebView2, which is part of Windows 11 but missing on this PC. Nothing was installed.$\r$\n$\r$\nInstall it from Microsoft, and then run this installer again:$\r$\nhttps://go.microsoft.com/fwlink/p/?LinkId=2124703$\r$\n$\r$\n(Ctrl+C copies this message.)" /SD IDOK
    SetOutPath $PROGRAMFILES64
    RMDir $INSTDIR
    SetErrorLevel 2
    Abort
  ${EndIf}
  SetOutPath $INSTDIR
  ; The window would start the service again, so it closes first.
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  ${If} ${FileExists} "$INSTDIR\alan-service.exe"
    ; Also disables it, so that nobody can start it before the new files are there.
    nsExec::ExecToStack '"$INSTDIR\alan-service.exe" stop'
    Pop $0
    Pop $1
    GetFileTime "$INSTDIR\${MAINBINARYNAME}.exe" $AlanMadeHigh $AlanMade
    StrCpy $AlanStopped 1
    ${If} $0 != 0
      DetailPrint "$1"
      MessageBox MB_ICONSTOP "The older Alan could not be stopped. Restart Windows and try again.$\r$\n$\r$\n$1" /SD IDOK
      SetErrorLevel 2
      Abort
    ${EndIf}
  ${EndIf}
  StrCpy $2 ""
  !insertmacro ALAN_IS_FREE "${MAINBINARYNAME}.exe"
  !insertmacro ALAN_IS_FREE "alan-service.exe"
  !insertmacro ALAN_IS_FREE "wintun.dll"
  !insertmacro ALAN_IS_FREE "old-roots.txt"
  !insertmacro ALAN_IS_FREE "root.crt"
  ${If} $2 != ""
    DetailPrint "$INSTDIR\$2 is in use"
    MessageBox MB_ICONSTOP "Another program uses $INSTDIR\$2, so it cannot be replaced. Close that program or restart Windows, and try again." /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; From here on the older version is not whole any more, and its service stays disabled until the new one is checked.
  StrCpy $AlanStopped 0
  StrCpy $AlanComesBack 0
  !system 'powershell -NoProfile -ExecutionPolicy Bypass -File "${ALAN_SUMS_SCRIPT}" -App "${MAINBINARYSRCPATH}" -Out "${ALAN_SUMS}"' = 0
  !define /file ALAN_SUMS_TEXT "${ALAN_SUMS}"
  DetailPrint "Checking the files"
  nsExec::ExecToStack '"$INSTDIR\alan-service.exe" check ${ALAN_SUMS_TEXT}'
  Pop $0
  Pop $1
  ${If} $0 == 0
    DetailPrint "Setting up the service"
    nsExec::ExecToStack '"$INSTDIR\alan-service.exe" install'
    Pop $0
    Pop $1
  ${EndIf}
  ${If} $0 != 0
    DetailPrint "$1"
    MessageBox MB_ICONSTOP "Alan was not installed completely and cannot be used now. Close other programs or restart Windows, and run this installer again.$\r$\n$\r$\n$1" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
  WriteRegStr HKLM "Software\Classes\alan" "" "URL:Alan"
  WriteRegStr HKLM "Software\Classes\alan" "URL Protocol" ""
  WriteRegStr HKLM "Software\Classes\alan\shell\open\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'
  DeleteRegValue HKLM "${ALAN_ENDING}" "${ALAN_CLASS}_backup"
  ${If} $AlanOther != ""
    ; Another program keeps its files. Windows then offers Alan under "Open with".
    WriteRegStr HKLM "${ALAN_ENDING}" "" "$AlanOther"
  ${EndIf}
  WriteRegStr HKLM "${ALAN_ENDING}\OpenWithProgids" "${ALAN_CLASS}" ""
  ; SHCNE_ASSOCCHANGED: Windows otherwise goes on showing the icon of an older version.
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro ALAN_READ_ENDING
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
  ; Tauri would now empty %LOCALAPPDATA%\${BUNDLEID} with admin rights, and with it whatever a junction there leads to.
  ; Only the window's cache is in that folder, so it stays.
  ${If} $DeleteAppDataCheckboxState = 1
    StrCpy $DeleteAppDataCheckboxState 0
    ${If} $UpdateMode <> 1
      DeleteRegKey HKLM "${MANUPRODUCTKEY}"
      DeleteRegKey /ifempty HKLM "${MANUKEY}"
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; Tauri has written an empty text there, also if the files belong to another program.
  DeleteRegValue HKLM "${ALAN_ENDING}\OpenWithProgids" "${ALAN_CLASS}"
  DeleteRegKey /ifnosubkeys /ifnovalues HKLM "${ALAN_ENDING}\OpenWithProgids"
  ${If} $AlanOther != ""
    WriteRegStr HKLM "${ALAN_ENDING}" "" "$AlanOther"
  ${Else}
    DeleteRegValue HKLM "${ALAN_ENDING}" ""
    DeleteRegKey /ifnosubkeys /ifnovalues HKLM "${ALAN_ENDING}"
  ${EndIf}
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  DeleteRegKey HKLM "Software\Classes\alan"
  ; Also what only an older version brought.
  Delete "$INSTDIR\alan-service.exe"
  Delete "$INSTDIR\wintun.dll"
  Delete "$INSTDIR\root.crt"
  Delete "$INSTDIR\old-roots.txt"
  ; The installer of the last update, in a folder that only administrators can write to.
  RMDir /r "$INSTDIR\update"
  RMDir "$INSTDIR"
!macroend
