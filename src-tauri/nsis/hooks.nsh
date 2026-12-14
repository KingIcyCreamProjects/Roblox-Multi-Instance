; NSIS installer hooks (bundle.windows.nsis.installerHooks). Tauri includes this file near the
; top of its installer.nsi, before the pages, so the SHOW/LEAVE defines below attach to the
; welcome page, the same way Tauri adds its uninstaller's "Delete app data" box.
;
; The welcome page gets a ticked box. Ticked, the install adds RMI's folder to Windows
; Security's exclusions (one UAC prompt) before any file is copied, so Defender's false
; Bearfoos.A!ml flag can't delete RMI. Updates run passive (/P), skip the welcome page and
; leave $RmiDefender empty, so they never ask.

Var RmiDefenderBox
Var RmiDefender
Var RmiDir
Var RmiPs

!define MUI_WELCOMEPAGE_TEXT "Setup will install $(^NameDA) on this computer.$\r$\n$\r$\nWindows Security sometimes flags RMI as a virus and deletes it. It's a false alarm: RMI isn't code-signed, so Windows guesses.$\r$\n$\r$\nKeep the box below ticked (recommended) to add RMI's folder to Windows Security's exclusions so that stops. Windows asks for permission once.$\r$\n$\r$\nClick Next to continue."
!define MUI_PAGE_CUSTOMFUNCTION_SHOW RmiWelcomeShow
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE RmiWelcomeLeave

Function RmiWelcomeShow
  ; Below the welcome text label (45u to 175u); the page is 193u tall.
  ${NSD_CreateCheckbox} 120u 177u 195u 12u "Add RMI to Windows Security exclusions"
  Pop $RmiDefenderBox
  ; MUI's colors aren't defined yet at this point in the script: its white page, black text.
  SetCtlColors $RmiDefenderBox "000000" "FFFFFF"
  ${If} $RmiDefender == ""
    StrCpy $RmiDefender ${BST_CHECKED}
  ${EndIf}
  ${NSD_SetState} $RmiDefenderBox $RmiDefender
FunctionEnd

Function RmiWelcomeLeave
  ${NSD_GetState} $RmiDefenderBox $RmiDefender
FunctionEnd

!macro NSIS_HOOK_PREINSTALL
  ${If} $RmiDefender == ${BST_CHECKED}
    ; Double every char PowerShell reads as a single quote, like ps_quote in commands.rs.
    ${WordReplace} "$INSTDIR" "'" "''" "+" $RmiDir
    ${WordReplace} "$RmiDir" "${U+2018}" "${U+2018}${U+2018}" "+" $RmiDir
    ${WordReplace} "$RmiDir" "${U+2019}" "${U+2019}${U+2019}" "+" $RmiDir
    ${WordReplace} "$RmiDir" "${U+201A}" "${U+201A}${U+201A}" "+" $RmiDir
    ${WordReplace} "$RmiDir" "${U+201B}" "${U+201B}${U+201B}" "+" $RmiDir
    DetailPrint "Adding RMI to Windows Security exclusions..."
    ClearErrors
    IfFileExists "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" 0 +3
      StrCpy $RmiPs "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
      Goto +2
      StrCpy $RmiPs "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"
    ExecShellWait "runas" "$RmiPs" `-NoProfile -NonInteractive -WindowStyle Hidden -Command "Add-MpPreference -ExclusionPath '$RmiDir'"` SW_HIDE
    ${If} ${Errors}
      DetailPrint "Skipped: the permission prompt was declined."
    ${EndIf}
  ${EndIf}
!macroend
