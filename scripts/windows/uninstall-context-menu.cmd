@echo off
setlocal
set "CAPPLE_CLI=%~dp0capple-cli.exe"
if not exist "%CAPPLE_CLI%" (
  echo Warning: capple-cli.exe is missing; removing the per-user Capple context-menu keys directly. 1>&2
  reg delete "HKCU\Software\Classes\Directory\shell\Capple" /f >nul 2>&1
  reg delete "HKCU\Software\Classes\SystemFileAssociations\.zip\shell\Capple" /f >nul 2>&1
  reg delete "HKCU\Software\Classes\SystemFileAssociations\.rar\shell\Capple" /f >nul 2>&1
  exit /b 0
)
"%CAPPLE_CLI%" uninstall-context-menu
exit /b %ERRORLEVEL%
