@echo off
if "%~1"=="login" exit /b 0
powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "%~dp0agy.ps1" %*
