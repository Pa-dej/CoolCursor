@echo off
chcp 65001 >nul
setlocal
cd /d "%~dp0"

rem ------------------------------------------------------------------
rem  build.bat            - ОСНОВНАЯ сборка: uiAccess + подпись + установка в
rem                         C:\Program Files\CoolCursor и запуск (рисует поверх меню
rem                         Пуск; один UAC-запрос на установку, сама программа без прав)
rem  build.bat portable   - обычная сборка без uiAccess (bin\Release, запуск откуда угодно)
rem  build.bat run        - portable-сборка и запуск
rem  build.bat publish    - однофайловый portable exe в bin\publish (без слоя над Пуском)
rem  build.bat package    - ПАКЕТ ДЛЯ ДРУГА: dist\CoolCursor-Setup.zip — self-contained
rem                         сборка (.NET внутри) + install.bat, который у него создаст свой
rem                         сертификат, подпишет, поставит в Program Files и в автозапуск
rem  build.bat uninstall  - убрать uiAccess-установку и сертификат
rem  build.bat clean      - удалить bin и obj
rem ------------------------------------------------------------------

set MODE=%~1
if "%MODE%"=="" set MODE=uiaccess

rem PowerShell по полному пути — у некоторых PATH подрезан и 'powershell' не находится
set "PS=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
if not exist "%PS%" (
    where pwsh >nul 2>nul && set "PS=pwsh" || (
        echo [!] PowerShell не найден: %PS%
        exit /b 1
    )
)

where dotnet >nul 2>nul || (
    echo [!] dotnet не найден. Установи .NET SDK: https://dotnet.microsoft.com/download
    exit /b 1
)

if /i "%MODE%"=="build"     goto :uiaccess
if /i "%MODE%"=="portable"  goto :build
if /i "%MODE%"=="run"       goto :run
if /i "%MODE%"=="publish"   goto :publish
if /i "%MODE%"=="package"   goto :package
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

:package
set "DIST=dist\CoolCursor-Setup"
if exist dist rmdir /s /q dist
echo == dotnet publish (self-contained, single file, uiAccess manifest)
dotnet publish -c Release -r win-x64 --self-contained true -p:PublishSingleFile=true -p:EnableCompressionInSingleFile=true -p:UiAccess=true -o "%DIST%\app" --nologo
if errorlevel 1 exit /b 1
del /q "%DIST%\app\*.pdb" >nul 2>nul
rem install.bat = шаблон-заголовок + PowerShell-скрипт установки в хвосте (один файл, без .ps1)
copy /b package\install.bat + install-uiaccess.ps1 "%DIST%\install.bat" >nul
copy /y package\uninstall.bat "%DIST%\" >nul
copy /y package\README.txt "%DIST%\" >nul
"%PS%" -NoProfile -Command "Compress-Archive -Path '%DIST%\*' -DestinationPath 'dist\CoolCursor-Setup.zip' -Force"
if errorlevel 1 exit /b 1
echo.
echo OK: dist\CoolCursor-Setup.zip  ^(внутри: app\, install.bat, uninstall.bat, README.txt^)
exit /b 0

:uiaccess
echo == uiAccess-сборка, подпись и установка в Program Files
"%PS%" -NoProfile -ExecutionPolicy Bypass -File "%~dp0install-uiaccess.ps1"
exit /b %errorlevel%

:uninstall
"%PS%" -NoProfile -ExecutionPolicy Bypass -File "%~dp0install-uiaccess.ps1" -Uninstall
exit /b %errorlevel%

:clean
if exist bin rmdir /s /q bin
if exist obj rmdir /s /q obj
echo OK: bin и obj удалены
exit /b 0

:help
echo.
echo   build.bat            uiAccess-сборка + подпись + установка в Program Files + запуск
echo   build.bat portable   обычная сборка без uiAccess (bin\Release\net10.0-windows)
echo   build.bat run        portable-сборка и запуск
echo   build.bat publish    однофайловый portable exe в bin\publish
echo   build.bat package    пакет для друга: dist\CoolCursor-Setup.zip
echo   build.bat uninstall  удалить uiAccess-установку и сертификат
echo   build.bat clean      удалить bin и obj
echo.
exit /b 0
