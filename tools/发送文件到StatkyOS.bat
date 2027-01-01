@echo off
setlocal
chcp 65001 >nul
set "EXE=%~dp0StatkyTransfer.exe"
if not exist "%EXE%" (
  echo 未找到 StatkyTransfer.exe，请先运行 tools\build-transfer.ps1 构建。
  pause
  exit /b 1
)
if "%~1"=="" (
  start "" "%EXE%"
) else (
  start "" "%EXE%" "%~1"
)
