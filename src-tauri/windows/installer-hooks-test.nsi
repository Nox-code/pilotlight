; Tests installer-hooks.nsh against scratch folders in %TEMP%, without installing anything:
;   & "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe" /V2 src-tauri\windows\installer-hooks-test.nsi
;   Start-Process "$env:TEMP\pilotlight-hooktest.exe" -ArgumentList /S -Wait
;   Get-Content "$env:TEMP\pilotlight-hooktest\results.txt"
; Every line should start with PASS. (Silent mode answers Yes to the upgrade question, so the
; "No" answer isn't covered here.)
Unicode true
!include LogicLib.nsh
!include FileFunc.nsh
!define PRODUCTNAME "PilotlightHookTest"
!define MANUPRODUCTKEY "Software\PilotlightHookTest"
Var DeleteAppDataCheckboxState
Var UpdateMode
Var Log
!include "installer-hooks.nsh"

OutFile "$%TEMP%\pilotlight-hooktest.exe"
RequestExecutionLevel user
SilentInstall silent
!define T "$TEMP\pilotlight-hooktest\run"

!macro MK F
  CreateDirectory "${T}"
  FileOpen $9 "${F}" w
  FileWrite $9 "x"
  FileClose $9
!macroend
!macro HOME D
  CreateDirectory "${D}\services"
  CreateDirectory "${D}\logs"
  CreateDirectory "${D}\webview\EBWebView"
  CreateDirectory "${D}\certs"
  CreateDirectory "${D}\themes"
  !insertmacro MK "${D}\pilotlight.json"
  !insertmacro MK "${D}\pilotlight.json.corrupt-123"
  !insertmacro MK "${D}\cacert-checked"
  !insertmacro MK "${D}\pilotlight.log"
  !insertmacro MK "${D}\pilotlight.log.1"
  !insertmacro MK "${D}\agent.json"
  !insertmacro MK "${D}\agent.json.tmp"
  !insertmacro MK "${D}\mysql-reset.sql"
  !insertmacro MK "${D}\hosts.pilotlight-new"
  !insertmacro MK "${D}\.pilotlight.json.123-0.pilotlight-tmp"
  !insertmacro MK "${D}\.pilotlight-write-probe-123"
  !insertmacro MK "${D}\services\php.toml"
  !insertmacro MK "${D}\logs\pilotlight.log"
  !insertmacro MK "${D}\webview\EBWebView\x"
  !insertmacro MK "${D}\certs\ca.key"
!macroend
!macro EXPECT_EXISTS PATH NAME
  IfFileExists "${PATH}" 0 +3
    FileWrite $Log "PASS ${NAME}$\r$\n"
    Goto +2
  FileWrite $Log "FAIL ${NAME}$\r$\n"
!macroend
!macro EXPECT_GONE PATH NAME
  IfFileExists "${PATH}" 0 +3
    FileWrite $Log "FAIL ${NAME}$\r$\n"
    Goto +2
  FileWrite $Log "PASS ${NAME}$\r$\n"
!macroend

Section
  RMDir /r "${T}"
  CreateDirectory "${T}"
  FileOpen $Log "$TEMP\pilotlight-hooktest\results.txt" w

  ; A: delete ticked; backups and the user's own folders are kept, so the home stays
  !insertmacro HOME "${T}\a"
  CreateDirectory "${T}\a\backups"
  !insertmacro MK "${T}\a\backups\shop.sql.gz"
  CreateDirectory "${T}\a\www\site"
  !insertmacro MK "${T}\a\notes.txt"
  StrCpy $INSTDIR "${T}\a"
  StrCpy $DeleteAppDataCheckboxState 1
  StrCpy $UpdateMode 0
  !insertmacro NSIS_HOOK_POSTUNINSTALL
  !insertmacro EXPECT_GONE "${T}\a\pilotlight.json" "A pilotlight.json deleted"
  !insertmacro EXPECT_GONE "${T}\a\pilotlight.json.corrupt-123" "A corrupt copy deleted"
  !insertmacro EXPECT_GONE "${T}\a\cacert-checked" "A cacert-checked deleted"
  !insertmacro EXPECT_GONE "${T}\a\pilotlight.log" "A pilotlight.log deleted"
  !insertmacro EXPECT_GONE "${T}\a\pilotlight.log.1" "A pilotlight.log.1 deleted"
  !insertmacro EXPECT_GONE "${T}\a\agent.json" "A agent.json deleted"
  !insertmacro EXPECT_GONE "${T}\a\agent.json.tmp" "A agent.json.tmp deleted"
  !insertmacro EXPECT_GONE "${T}\a\mysql-reset.sql" "A mysql-reset.sql deleted"
  !insertmacro EXPECT_GONE "${T}\a\hosts.pilotlight-new" "A hosts.pilotlight-new deleted"
  !insertmacro EXPECT_GONE "${T}\a\.pilotlight.json.123-0.pilotlight-tmp" "A .pilotlight.json.123-0.pilotlight-tmp deleted"
  !insertmacro EXPECT_GONE "${T}\a\.pilotlight-write-probe-123" "A .pilotlight-write-probe-123 deleted"
  !insertmacro EXPECT_GONE "${T}\a\services\*.*" "A services deleted"
  !insertmacro EXPECT_GONE "${T}\a\logs\*.*" "A logs deleted"
  !insertmacro EXPECT_GONE "${T}\a\webview\*.*" "A webview deleted"
  !insertmacro EXPECT_GONE "${T}\a\certs\*.*" "A certs deleted"
  !insertmacro EXPECT_GONE "${T}\a\themes\*.*" "A themes deleted"
  !insertmacro EXPECT_EXISTS "${T}\a\backups\shop.sql.gz" "A backups kept"
  !insertmacro EXPECT_EXISTS "${T}\a\www\site\*.*" "A unknown folder www kept"
  !insertmacro EXPECT_EXISTS "${T}\a\notes.txt" "A unknown file kept"

  ; B: delete ticked, empty backups folder and nothing else: the whole home goes
  !insertmacro HOME "${T}\b"
  CreateDirectory "${T}\b\backups"
  StrCpy $INSTDIR "${T}\b"
  !insertmacro NSIS_HOOK_POSTUNINSTALL
  !insertmacro EXPECT_GONE "${T}\b\*.*" "B empty home removed"

  ; C: update mode: nothing deleted
  !insertmacro HOME "${T}\c"
  StrCpy $INSTDIR "${T}\c"
  StrCpy $UpdateMode 1
  !insertmacro NSIS_HOOK_POSTUNINSTALL
  !insertmacro EXPECT_EXISTS "${T}\c\pilotlight.json" "C update keeps data"
  StrCpy $UpdateMode 0

  ; D: checkbox not ticked: nothing deleted
  !insertmacro HOME "${T}\d"
  StrCpy $INSTDIR "${T}\d"
  StrCpy $DeleteAppDataCheckboxState 0
  !insertmacro NSIS_HOOK_POSTUNINSTALL
  !insertmacro EXPECT_EXISTS "${T}\d\pilotlight.json" "D unticked keeps data"

  ; E: upgrade into a different folder: silent answer moves the install back to the data's folder
  !insertmacro HOME "${T}\old"
  WriteRegStr HKCU "${MANUPRODUCTKEY}" "" "${T}\old"
  StrCpy $INSTDIR "${T}\new"
  SetOutPath $INSTDIR
  !insertmacro NSIS_HOOK_PREINSTALL
  ${If} $INSTDIR == "${T}\old"
    FileWrite $Log "PASS E install folder switched to the old one$\r$\n"
  ${Else}
    FileWrite $Log "FAIL E install folder is $INSTDIR$\r$\n"
  ${EndIf}
  SetOutPath "${T}"
  !insertmacro EXPECT_GONE "${T}\new\*.*" "E empty new folder removed"

  ; F: same folder spelled differently (case, trailing slash): no change
  StrCpy $INSTDIR "${T}\OLD\"
  SetOutPath $INSTDIR
  !insertmacro NSIS_HOOK_PREINSTALL
  ${If} $INSTDIR S== "${T}\OLD"
    FileWrite $Log "PASS F same folder, no prompt$\r$\n"
  ${Else}
    FileWrite $Log "FAIL F install folder is $INSTDIR$\r$\n"
  ${EndIf}

  ; G: previous folder holds no data: keep the chosen folder
  CreateDirectory "${T}\empty-old"
  WriteRegStr HKCU "${MANUPRODUCTKEY}" "" "${T}\empty-old"
  StrCpy $INSTDIR "${T}\new2"
  SetOutPath $INSTDIR
  !insertmacro NSIS_HOOK_PREINSTALL
  ${If} $INSTDIR == "${T}\new2"
    FileWrite $Log "PASS G no data in old folder, chosen folder kept$\r$\n"
  ${Else}
    FileWrite $Log "FAIL G install folder is $INSTDIR$\r$\n"
  ${EndIf}

  DeleteRegKey HKCU "${MANUPRODUCTKEY}"
  SetOutPath "$TEMP"
  FileClose $Log
SectionEnd
