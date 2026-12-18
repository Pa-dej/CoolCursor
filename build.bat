@echo off
setlocal
cd /d "%~dp0"
set "PS=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
if "%~1"=="" goto uiaccess
if /i "%~1"=="build" goto uiaccess
if /i "%~1"=="uiaccess" goto uiaccess
if /i "%~1"=="uninstall" goto uninstall
if /i "%~1"=="clean" goto clean
if /i "%~1"=="package" goto package
if /i "%~1"=="run" goto run
if /i "%~1"=="portable" goto portable
if /i "%~1"=="publish" goto publish
echo build.bat [portable^|run^|publish^|package^|uiaccess^|uninstall^|clean]
if /i "%~1"=="help" exit /b 0
exit /b 1

:portable
cargo build --locked --release --target-dir target
exit /b %errorlevel%

:run
call :portable || exit /b 1
start "" "target\release\CoolCursor.exe"
exit /b 0

:publish
call :portable || exit /b 1
if not exist dist\publish mkdir dist\publish
copy /y target\release\CoolCursor.exe dist\publish\CoolCursor.exe
exit /b %errorlevel%

:package
cargo build --locked --release --features uiaccess --target-dir target\uiaccess || exit /b 1
set "DIST=target\bundle"
if not exist "%DIST%\app" mkdir "%DIST%\app"
copy /y target\uiaccess\release\CoolCursor.exe "%DIST%\app\CoolCursor.exe" || exit /b 1
copy /y /b package\install.bat+install-uiaccess.ps1 "%DIST%\install.bat" || exit /b 1
if not exist dist mkdir dist
"%PS%" -NoProfile -Command "Compress-Archive -Path '%DIST%\app','%DIST%\install.bat','package\uninstall.bat','package\README.txt' -DestinationPath 'dist\CoolCursor-Setup.zip' -Force"
exit /b %errorlevel%

:uiaccess
"%PS%" -NoProfile -ExecutionPolicy Bypass -File "%~dp0install-uiaccess.ps1"
exit /b %errorlevel%

:uninstall
"%PS%" -NoProfile -ExecutionPolicy Bypass -File "%~dp0install-uiaccess.ps1" -Uninstall
exit /b %errorlevel%

:clean
cargo clean --target-dir target
exit /b %errorlevel%
