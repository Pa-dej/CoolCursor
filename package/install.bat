@echo off
chcp 65001 >nul
set "PS=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
if not exist "%PS%" set "PS=powershell"
echo Установка CoolCursor: сейчас появится запрос прав администратора (нужен один раз).
"%PS%" -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" -Prebuilt "%~dp0app" -Autostart
