@echo off
setlocal
set "CAPPLE_CLI=%~dp0capple-cli.exe"
if not exist "%CAPPLE_CLI%" (
  echo Error: capple-cli.exe was not found beside this script. 1>&2
  exit /b 1
)
"%CAPPLE_CLI%" install-context-menu
exit /b %ERRORLEVEL%
