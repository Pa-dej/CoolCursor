@echo off
chcp 65001 >nul
setlocal
rem ============================================================================
rem  CoolCursor — установщик. Это самодостаточный батник: PowerShell-скрипт
rem  установки лежит в хвосте этого же файла (после метки PS-BEGIN) и
rem  вытаскивается во временный файл при запуске. Никаких других файлов не нужно,
rem  кроме папки app\ с программой рядом.
rem
rem    install.bat              установить (один UAC-запрос)
rem    install.bat /uninstall   удалить программу, автозапуск и сертификат
rem ============================================================================

set "PS=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
if not exist "%PS%" set "PS=powershell"
set "TMPPS=%TEMP%\CoolCursor-install.ps1"

rem вытаскиваем PowerShell-часть из хвоста этого файла
"%PS%" -NoProfile -ExecutionPolicy Bypass -Command "$t=[IO.File]::ReadAllText('%~f0'); $t=$t -replace [char]0xFEFF,''; $m='#'+'#PS-BEGIN'; $i=$t.IndexOf($m); if($i -lt 0){exit 2}; [IO.File]::WriteAllText('%TMPPS%', $t.Substring($i+$m.Length).TrimStart(), [Text.Encoding]::UTF8)"
if errorlevel 1 goto :broken
for %%A in ("%TMPPS%") do if %%~zA LSS 200 goto :template

if /i "%~1"=="/uninstall" goto :uninstall

if not exist "%~dp0app\CoolCursor.exe" goto :noapp
echo Установка CoolCursor: сейчас появится запрос прав администратора, он нужен один раз.
"%PS%" -NoProfile -ExecutionPolicy Bypass -File "%TMPPS%" -Prebuilt "%~dp0app" -Autostart
goto :done

:uninstall
"%PS%" -NoProfile -ExecutionPolicy Bypass -File "%TMPPS%" -Uninstall
goto :done

:noapp
echo Рядом с install.bat нет папки app\ с CoolCursor.exe. Распакуй архив целиком и запусти снова.
pause
exit /b 1

:template
echo Это шаблон установщика из исходников проекта, сам по себе он не работает.
echo Собери пакет: build.bat package  ^-^>  dist\CoolCursor-Setup.zip
echo и запускай install.bat уже из распакованного пакета.
pause
exit /b 1

:broken
echo Не удалось подготовить установщик: PowerShell недоступен или файл повреждён.
pause
exit /b 1

:done
del /q "%TMPPS%" >nul 2>nul
exit /b

rem ---- ниже PowerShell-скрипт, cmd сюда не доходит ----
##PS-BEGIN
