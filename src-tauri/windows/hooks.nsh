; Capple's headless Explorer integration. Hooks are best-effort: failures are
; recorded for diagnostics and never prevent install or uninstall completion.

!macro NSIS_HOOK_POSTINSTALL
  IfFileExists "$INSTDIR\capple-cli.exe" capple_cli_install_present capple_cli_install_missing

  capple_cli_install_present:
    ExecWait '"$INSTDIR\capple-cli.exe" install-context-menu' $0
    ${If} $0 != 0
      CreateDirectory "$LOCALAPPDATA\Capple"
      ClearErrors
      FileOpen $1 "$LOCALAPPDATA\Capple\installer.log" a
      IfErrors capple_cli_install_log_done
      FileWrite $1 "WARNING: capple-cli.exe install-context-menu exited with code $0.$\r$\n"
      FileClose $1
      capple_cli_install_log_done:
        DetailPrint "Warning: Explorer context-menu registration failed; see $LOCALAPPDATA\Capple\installer.log"
    ${EndIf}
    Goto capple_cli_install_done

  capple_cli_install_missing:
    CreateDirectory "$LOCALAPPDATA\Capple"
    ClearErrors
    FileOpen $1 "$LOCALAPPDATA\Capple\installer.log" a
    IfErrors capple_cli_install_missing_log_done
    FileWrite $1 "WARNING: capple-cli.exe is missing; Explorer context-menu registration was skipped.$\r$\n"
    FileClose $1
    capple_cli_install_missing_log_done:
      DetailPrint "Warning: capple-cli.exe is missing; Explorer context-menu registration was skipped."

  capple_cli_install_done:
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  IfFileExists "$INSTDIR\capple-cli.exe" capple_cli_uninstall_present capple_cli_uninstall_missing

  capple_cli_uninstall_present:
    ExecWait '"$INSTDIR\capple-cli.exe" uninstall-context-menu' $0
    ${If} $0 != 0
      CreateDirectory "$LOCALAPPDATA\Capple"
      ClearErrors
      FileOpen $1 "$LOCALAPPDATA\Capple\installer.log" a
      IfErrors capple_cli_uninstall_log_done
      FileWrite $1 "WARNING: capple-cli.exe uninstall-context-menu exited with code $0; removing context-menu keys directly.$\r$\n"
      FileClose $1
      capple_cli_uninstall_log_done:
        DetailPrint "Warning: CLI context-menu cleanup failed; removing the Capple registry keys directly."
    ${EndIf}
    Goto capple_cli_uninstall_cleanup

  capple_cli_uninstall_missing:
    CreateDirectory "$LOCALAPPDATA\Capple"
    ClearErrors
    FileOpen $1 "$LOCALAPPDATA\Capple\installer.log" a
    IfErrors capple_cli_uninstall_missing_log_done
    FileWrite $1 "WARNING: capple-cli.exe is missing; removing context-menu keys directly.$\r$\n"
    FileClose $1
    capple_cli_uninstall_missing_log_done:
      DetailPrint "Warning: capple-cli.exe is missing; removing the Capple registry keys directly."

  capple_cli_uninstall_cleanup:
    DeleteRegKey HKCU "Software\Classes\Directory\shell\Capple"
    DeleteRegKey HKCU "Software\Classes\SystemFileAssociations\.zip\shell\Capple"
    DeleteRegKey HKCU "Software\Classes\SystemFileAssociations\.rar\shell\Capple"
!macroend
