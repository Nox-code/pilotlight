; Pilotlight's hooks into Tauri's NSIS installer (bundle.windows.nsis.installerHooks).
;
; Pilotlight keeps its settings and data in its "home": the folder holding pilotlight.exe, so normally
; the install folder (see src-tauri/src/config.rs). Tauri's installer doesn't know that, so:
; - an upgrade into a different folder would start with empty settings and leave the data behind;
; - "Delete the application data" on uninstall would clear folders Pilotlight never uses.

; The files and folders Pilotlight creates in its home. Anything else in the folder is left alone: the
; user's own files, or a stack root they put there. backups\ (database dumps) is kept on purpose.
!macro PILOTLIGHT_DELETE_HOME DIR
  Delete "${DIR}\pilotlight.json"
  Delete "${DIR}\pilotlight.json.corrupt-*"
  Delete "${DIR}\cacert-checked"
  Delete "${DIR}\mysql-reset.sql"
  Delete "${DIR}\pilotlight.log"
  Delete "${DIR}\pilotlight.log.1"
  Delete "${DIR}\agent.json"
  ; normally gone already: left only when Pilotlight was stopped halfway through a write
  Delete "${DIR}\agent.json.tmp"
  Delete "${DIR}\hosts.pilotlight-new"
  Delete "${DIR}\.*.pilotlight-tmp"
  Delete "${DIR}\.pilotlight-write-probe-*"
  RMDir /r "${DIR}\actions"
  RMDir /r "${DIR}\certs"
  RMDir /r "${DIR}\downloads"
  RMDir /r "${DIR}\logs"
  RMDir /r "${DIR}\scripts"
  RMDir /r "${DIR}\services"
  RMDir /r "${DIR}\templates"
  RMDir /r "${DIR}\themes"
  RMDir /r "${DIR}\webview"
!macroend

; Install: when Pilotlight's data is in the previous install folder and a different folder was chosen,
; offer to install into the old one (the default, and the answer in silent mode).
!macro NSIS_HOOK_PREINSTALL
  ReadRegStr $R0 SHCTX "${MANUPRODUCTKEY}" ""
  ${If} $R0 != ""
  ${AndIf} ${FileExists} "$R0\pilotlight.json"
    GetFullPathName $R1 "$R0"
    GetFullPathName $R2 "$INSTDIR"
    ${If} $R1 != $R2
      MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON1 \
        "Your Pilotlight settings, services and backups are in:$\r$\n$R1$\r$\n$\r$\nYou chose a different folder:$\r$\n$R2$\r$\n$\r$\nInstall into the existing folder instead? (Recommended)$\r$\n$\r$\nIf you choose No, Pilotlight starts with empty settings in the new folder, and your old data stays where it is." \
        /SD IDYES IDNO +2
      StrCpy $R2 "" ; Yes: forget the chosen folder
      ${If} $R2 == ""
        StrCpy $R2 $INSTDIR
        StrCpy $INSTDIR $R1
        SetOutPath $INSTDIR
        RMDir "$R2" ; the chosen folder, empty: the installer only just created it
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

; Uninstall with "Delete the application data" ticked: remove Pilotlight's home too, except backups\.
; The home is the install folder, or %LOCALAPPDATA%\Pilotlight when that folder wasn't writable.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    StrCpy $R0 ""
    ${If} ${FileExists} "$INSTDIR\pilotlight.json"
      StrCpy $R0 "$INSTDIR"
    ${ElseIf} ${FileExists} "$LOCALAPPDATA\${PRODUCTNAME}\pilotlight.json"
      StrCpy $R0 "$LOCALAPPDATA\${PRODUCTNAME}"
    ${EndIf}
    ${If} $R0 != ""
      !insertmacro PILOTLIGHT_DELETE_HOME "$R0"
      ; Is anything left in backups\? (A FileExists test on "dir\*.*" is true for an empty folder too.)
      StrCpy $R3 0
      FindFirst $R1 $R2 "$R0\backups\*"
      ${DoWhile} $R2 != ""
        ${If} $R2 != "."
        ${AndIf} $R2 != ".."
          StrCpy $R3 1
          ${Break}
        ${EndIf}
        FindNext $R1 $R2
      ${Loop}
      FindClose $R1
      ${If} $R3 = 1
        MessageBox MB_OK|MB_ICONINFORMATION \
          "Pilotlight's settings were removed. Your database backups were kept in:$\r$\n$R0\backups$\r$\n$\r$\nDelete that folder yourself when you no longer need them." \
          /SD IDOK
      ${Else}
        RMDir "$R0\backups"
        RMDir "$R0"
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend
