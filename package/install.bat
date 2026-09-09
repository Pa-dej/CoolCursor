@echo off
chcp 65001 >nul
if not exist "%~dp0install.ps1" (
    echo Это шаблон установщика из исходников проекта, сам по себе он не работает.
    echo Собери пакет: build.bat package  ^-^>  dist\CoolCursor-Setup.zip
    echo и запускай install.bat уже из распакованного пакета.
    pause
    exit /b 1
)
set "PS=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
if not exist "%PS%" set "PS=powershell"
echo Установка CoolCursor: сейчас появится запрос прав администратора (нужен один раз).
"%PS%" -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" -Prebuilt "%~dp0app" -Autostart
