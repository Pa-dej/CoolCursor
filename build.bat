@echo off
chcp 65001 >nul
setlocal
cd /d "%~dp0"

rem ------------------------------------------------------------------
rem  build.bat            - обычная сборка (портативный exe, без uiAccess)
rem  build.bat run        - собрать и запустить
rem  build.bat publish    - однофайловый exe в bin\publish (чтобы кинуть другу)
rem  build.bat uiaccess   - сборка с uiAccess + подпись + установка в Program Files
rem                         (поверх меню Пуск; один UAC-запрос)
rem  build.bat uninstall  - убрать uiAccess-установку и сертификат
rem  build.bat clean      - удалить bin и obj
rem ------------------------------------------------------------------

set MODE=%~1
if "%MODE%"=="" set MODE=build

where dotnet >nul 2>nul || (
    echo [!] dotnet не найден. Установи .NET SDK: https://dotnet.microsoft.com/download
    exit /b 1
)

if /i "%MODE%"=="build"     goto :build
if /i "%MODE%"=="run"       goto :run
if /i "%MODE%"=="publish"   goto :publish
if /i "%MODE%"=="uiaccess"  goto :uiaccess
if /i "%MODE%"=="uninstall" goto :uninstall
if /i "%MODE%"=="clean"     goto :clean
if /i "%MODE%"=="help"      goto :help
echo [!] Неизвестная команда: %MODE%
goto :help

:build
echo == dotnet build -c Release
dotnet build -c Release --nologo
if errorlevel 1 exit /b 1
echo.
echo OK: bin\Release\net10.0-windows\CoolCursor.exe
exit /b 0

:run
call :build || exit /b 1
taskkill /im CoolCursor.exe /f >nul 2>nul
start "" "bin\Release\net10.0-windows\CoolCursor.exe"
exit /b 0

:publish
echo == dotnet publish (single file, win-x64, framework-dependent)
dotnet publish -c Release -r win-x64 --self-contained false -p:PublishSingleFile=true -o bin\publish --nologo
if errorlevel 1 exit /b 1
echo.
echo OK: bin\publish\CoolCursor.exe
exit /b 0

:uiaccess
echo == uiAccess-сборка, подпись и установка в Program Files
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install-uiaccess.ps1"
exit /b %errorlevel%

:uninstall
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install-uiaccess.ps1" -Uninstall
exit /b %errorlevel%

:clean
if exist bin rmdir /s /q bin
if exist obj rmdir /s /q obj
echo OK: bin и obj удалены
exit /b 0

:help
echo.
echo   build.bat            обычная сборка (bin\Release\net10.0-windows\CoolCursor.exe)
echo   build.bat run        собрать и запустить
echo   build.bat publish    однофайловый exe в bin\publish
echo   build.bat uiaccess   uiAccess-сборка + подпись + установка в Program Files
echo   build.bat uninstall  удалить uiAccess-установку и сертификат
echo   build.bat clean      удалить bin и obj
echo.
exit /b 0
