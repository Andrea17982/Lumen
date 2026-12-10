@echo off
setlocal
set fixtureDir=%~dp0
if "%~1"=="auth" if exist "%CLAUDE_CONFIG_DIR%\slow-status-fixture" ping -n 4 127.0.0.1 >nul
if "%~1"=="auth" if exist "%CLAUDE_CONFIG_DIR%\status-error-fixture" (echo network error& exit /b 1)
if "%~1"=="auth" if exist "%CLAUDE_CONFIG_DIR%\signed-out-fixture" (echo {"loggedIn":false,"authMethod":"none"}& exit /b 1)
if "%~1"=="auth" exit /b 0
if "%~1"=="setup-token" (echo Your OAuth token, valid for 1 year:& echo sk-ant-oat01-offlineFixtureToken0123456789abcdefghijklmnopqrstuvwxyz_-ABCDEFGHIJ& echo Store this token securely.& exit /b 0)
if "%~1"=="--version" (echo claude 2.1.0 offline-fixture& exit /b 0)
set LUMEN_FIXTURE_SESSION=
set LUMEN_FIXTURE_RESUME=false
:sessionargs
if "%~1"=="" goto run
if "%~1"=="--session-id" set LUMEN_FIXTURE_SESSION=%~2
if "%~1"=="--resume" set LUMEN_FIXTURE_SESSION=%~2
if "%~1"=="--resume" set LUMEN_FIXTURE_RESUME=true
if "%~1"=="--mcp-config" set LUMEN_FIXTURE_MCP_CONFIG=%~2
if defined LUMEN_FIXTURE_CONTEXT_LOG if "%~1"=="--mcp-config" if exist "%~2" type "%~2">>"%LUMEN_FIXTURE_CONTEXT_LOG%.mcp"
shift
goto sessionargs
:run
if not "%LUMEN_FIXTURE_SESSION%"=="" goto provider
rem Catalog discovery has no provider session id.
goto catalog
:catalog
powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "%fixtureDir%catalog.ps1" claude
exit /b
:provider
powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "%fixtureDir%provider.ps1" claude
exit /b
