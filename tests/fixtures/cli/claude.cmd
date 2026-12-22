@echo off
setlocal
set fixtureDir=%~dp0
if "%~1"=="auth" if exist "%CLAUDE_CONFIG_DIR%\slow-status-fixture" ping -n 4 127.0.0.1 >nul
if "%~1"=="auth" if exist "%CLAUDE_CONFIG_DIR%\status-error-fixture" (echo network error& exit /b 1)
if "%~1"=="auth" if exist "%CLAUDE_CONFIG_DIR%\signed-out-fixture" (echo {"loggedIn":false,"authMethod":"none"}& exit /b 1)
if "%~1"=="auth" exit /b 0
if "%~1"=="setup-token" goto setuptoken
if "%~1"=="--version" (echo claude 2.1.0 offline-fixture& exit /b 0)
set LUMEN_FIXTURE_SESSION=
set LUMEN_FIXTURE_RESUME=false
:sessionargs
if "%~1"=="" goto run
if "%~1"=="--model" set LUMEN_FIXTURE_MODEL=%~2
if "%~1"=="--effort" set LUMEN_FIXTURE_EFFORT=%~2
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
:setuptoken
rem Like the real command: a sign-in link, then the code the page shows, then the token.
echo Browser didn't open? Use the URL below to sign in
echo https://claude.com/cai/oauth/authorize?code=true^&client_id=offline-fixture
echo Paste code here if prompted
set LUMEN_FIXTURE_CODE=
set /p LUMEN_FIXTURE_CODE=
if not defined LUMEN_FIXTURE_CODE exit /b 1
echo Your OAuth token (valid for 1 year):
echo sk-ant-oat01-offlineFixtureToken0123456789abcdefghijklmnopqrstuvwxyz_-ABCDEFGHIJ
echo Store this token securely.
exit /b 0
