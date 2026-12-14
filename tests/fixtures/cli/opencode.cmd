@echo off
if "%~1"=="--version" (echo opencode v2.2.7 offline-fixture& exit /b 0)
if "%~1"=="models" (echo openai/gpt-6.1-sol& exit /b 0)
if "%~1"=="auth" if "%~2"=="login" goto signin
if "%~1"=="auth" (echo [{"id":"opencode-go","name":"OpenCode Go","connections":[{"type":"credential","method":"key"}]}]& exit /b 0)
if "%~1"=="api" (node "%~dp0opencode-acp.mjs" %*& exit /b %errorlevel%)
if "%~1"=="acp" (node "%~dp0opencode-acp.mjs" %*& exit /b %errorlevel%)
exit /b 10
:signin
if not "%~3"=="opencode-go" exit /b 2
if not "%~4"=="--method" exit /b 2
if not "%~5"=="key" exit /b 2
echo Enter API key
set "GO_FIXTURE="
set /p GO_FIXTURE=
if not defined GO_FIXTURE exit /b 2
exit /b 0
