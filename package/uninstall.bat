@echo off
chcp 65001 >nul
if not exist "%~dp0install.ps1" (
    echo Это шаблон из исходников проекта. Для удаления из репозитория используй: build.bat uninstall
    pause
    exit /b 1
)
set "PS=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
if not exist "%PS%" set "PS=powershell"
"%PS%" -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" -Uninstall
