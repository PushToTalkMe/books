@echo off
rem Folio: installs every tool the app and its build need, each in its latest version, and writes .env.
rem   install.cmd                  everything: build, android, kindle
rem   install.cmd kindle           only calibre, the KFX plugins and Kindle Previewer
rem   install.cmd --check          only report what is there
rem Installs Node.js LTS first (winget) when it is missing. Arguments go to scripts\install.mjs.
setlocal
cd /d "%~dp0"

where node >nul 2>nul
if not errorlevel 1 goto :node_ready
echo Node.js is not installed - installing Node.js LTS with winget...
where winget >nul 2>nul
if errorlevel 1 goto :no_node
winget install --id OpenJS.NodeJS.LTS -e --accept-package-agreements --accept-source-agreements
if errorlevel 1 goto :no_node
set "PATH=%ProgramFiles%\nodejs;%PATH%"
where node >nul 2>nul
if errorlevel 1 goto :no_node

:node_ready
node scripts\install.mjs %*
set RESULT=%errorlevel%
rem Opened by double-click: keep the window open to read the result.
echo %cmdcmdline% | find /i "%~0" >nul
if not errorlevel 1 pause
exit /b %RESULT%

:no_node
echo.
echo Install Node.js LTS from https://nodejs.org and run install.cmd again.
pause
exit /b 1
