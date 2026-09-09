<#
  Установка CoolCursor с uiAccess: подписывает exe самоподписанным сертификатом,
  добавляет сертификат в доверенные (только на этой машине) и ставит программу в Program Files.

  Зачем: меню Пуск, Центр уведомлений и прочие «иммерсивные» панели Windows живут в z-полосе
  выше любых обычных topmost-окон. Единственный документированный способ оказаться над ними —
  uiAccess=true, а такие exe Windows запускает только подписанными и из защищённой папки.

  Режимы:
    .\install-uiaccess.ps1                      собрать проект (dotnet publish -p:UiAccess=true) и установить
    .\install-uiaccess.ps1 -Prebuilt <папка>    установить уже собранные файлы (пакет для друга, SDK не нужен)
    .\install-uiaccess.ps1 -Autostart           дополнительно включить запуск вместе с Windows
    .\install-uiaccess.ps1 -Uninstall           удалить программу, автозапуск и сертификат

  Скрипт сам запрашивает права администратора (один UAC-запрос). Сама программа после
  установки работает БЕЗ прав администратора и без UAC-запросов.
#>
param(
    [switch]$Uninstall,
    [switch]$Elevated,
    [switch]$Autostart,
    [string]$Prebuilt
)

$ErrorActionPreference = 'Stop'

# Самоподнятие: если запущены не от администратора — перезапускаем себя с UAC-запросом
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    $psArgs = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', ('"' + $MyInvocation.MyCommand.Path + '"'), '-Elevated')
    if ($Uninstall) { $psArgs += '-Uninstall' }
    if ($Autostart) { $psArgs += '-Autostart' }
    if ($Prebuilt)  { $psArgs += @('-Prebuilt', ('"' + (Resolve-Path $Prebuilt).Path + '"')) }
    Start-Process powershell.exe -Verb RunAs -ArgumentList $psArgs -Wait
    return
}

function Pause-IfElevated {
    if ($Elevated) { Write-Host ''; Read-Host 'Нажми Enter, чтобы закрыть окно' | Out-Null }
}
trap { Write-Host "ОШИБКА: $_" -ForegroundColor Red; Pause-IfElevated; exit 1 }

$root    = Split-Path -Parent $MyInvocation.MyCommand.Path
$dest    = Join-Path $env:ProgramFiles 'CoolCursor'
$subject = 'CN=CoolCursor Local'
$runKey  = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

# Останавливаем запущенный экземпляр и ЖДЁМ, пока он отпустит файлы
$running = @(Get-Process CoolCursor -ErrorAction SilentlyContinue)
if ($running) {
    Write-Host '>> Останавливаю запущенный CoolCursor...' -ForegroundColor Cyan
    $running | Stop-Process -Force -ErrorAction SilentlyContinue
    foreach ($p in $running) { try { $p.WaitForExit(5000) | Out-Null } catch { } }
    Start-Sleep -Milliseconds 500
}

if ($Uninstall) {
    $ok = $true
    if (Test-Path $dest) {
        Write-Host ">> Удаляю $dest..." -ForegroundColor Cyan
        for ($i = 0; $i -lt 5; $i++) {
            try { Remove-Item -Recurse -Force $dest -ErrorAction Stop; break } catch { Start-Sleep -Milliseconds 500 }
        }
        if (Test-Path $dest) {
            $ok = $false
            Write-Host "   НЕ удалось удалить $dest — папка или файлы заняты (закрой проводник/консоль, открытые в этой папке, и запусти удаление ещё раз)." -ForegroundColor Yellow
        }
    }
    Remove-ItemProperty -Path $runKey -Name 'CoolCursor' -ErrorAction SilentlyContinue
    Write-Host '   автозапуск: убран' -ForegroundColor DarkGray
    foreach ($store in 'Cert:\LocalMachine\Root', 'Cert:\LocalMachine\TrustedPublisher', 'Cert:\CurrentUser\My') {
        Get-ChildItem $store | Where-Object { $_.Subject -eq $subject -or $_.Subject -eq 'CN=CoolCursor Dev' } | Remove-Item -Force -ErrorAction SilentlyContinue
    }
    Write-Host '   сертификаты: убраны' -ForegroundColor DarkGray
    if ($ok) { Write-Host 'CoolCursor удалён.' -ForegroundColor Green } else { Write-Host 'Удаление завершено с предупреждениями (см. выше).' -ForegroundColor Yellow }
    Pause-IfElevated
    return
}

# 1. Откуда берём файлы: готовая папка или сборка из исходников
if ($Prebuilt) {
    $out = (Resolve-Path $Prebuilt).Path
    if (-not (Test-Path (Join-Path $out 'CoolCursor.exe'))) { throw "В папке $out нет CoolCursor.exe" }
    Write-Host ">> Устанавливаю готовую сборку из $out" -ForegroundColor Cyan
} else {
    $out = Join-Path $root 'bin\uiaccess'
    Write-Host '>> dotnet publish (UiAccess=true)...' -ForegroundColor Cyan
    dotnet publish (Join-Path $root 'CoolCursor.csproj') -c Release -r win-x64 --self-contained false -p:UiAccess=true -o $out
    if ($LASTEXITCODE -ne 0) { throw 'Сборка не удалась.' }
}

# 1b. Проверяем, что в exe действительно есть манифест с uiAccess="true"
$exeText = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes((Join-Path $out 'CoolCursor.exe')))
if ($exeText -notmatch 'uiAccess="true"') {
    throw 'В exe нет манифеста с uiAccess="true" (сборка не подхватила -p:UiAccess=true). Попробуй build.bat clean и снова build.bat.'
}
Write-Host '   манифест uiAccess=true: OK' -ForegroundColor DarkGray

# 2. Сертификат для подписи кода (создаём один раз на машине)
$cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object Subject -eq $subject | Select-Object -First 1
if (-not $cert) {
    Write-Host '>> Создаю локальный сертификат для подписи...' -ForegroundColor Cyan
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subject `
        -CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddYears(10) `
        -KeyUsage DigitalSignature -KeyAlgorithm RSA -KeyLength 2048
}

# 3. Доверяем ему на этой машине (нужно и Root, и TrustedPublisher)
$cer = Join-Path $env:TEMP 'CoolCursorLocal.cer'
Export-Certificate -Cert $cert -FilePath $cer | Out-Null
foreach ($store in 'Cert:\LocalMachine\Root', 'Cert:\LocalMachine\TrustedPublisher') {
    if (-not (Get-ChildItem $store | Where-Object Thumbprint -eq $cert.Thumbprint)) {
        Import-Certificate -FilePath $cer -CertStoreLocation $store | Out-Null
    }
}
Remove-Item $cer -ErrorAction SilentlyContinue

# 4. Установка в Program Files и подпись уже на месте
Write-Host ">> Копирую в $dest..." -ForegroundColor Cyan
New-Item -ItemType Directory -Force $dest | Out-Null
Copy-Item (Join-Path $out '*') $dest -Recurse -Force

Write-Host '>> Подписываю...' -ForegroundColor Cyan
foreach ($f in Get-ChildItem $dest -Include *.exe, *.dll -Recurse) {
    $sig = Set-AuthenticodeSignature -FilePath $f.FullName -Certificate $cert -HashAlgorithm SHA256
    if ($sig.Status -ne 'Valid') { throw "Не удалось подписать $($f.Name): $($sig.StatusMessage)" }
}

# 5. Автозапуск: включаем по просьбе, а если уже был — перенацеливаем на новый exe
$exe = Join-Path $dest 'CoolCursor.exe'
$run = Get-ItemProperty $runKey -Name CoolCursor -ErrorAction SilentlyContinue
if ($Autostart -or $run) {
    if (-not (Test-Path $runKey)) { New-Item $runKey -Force | Out-Null }
    Set-ItemProperty $runKey -Name CoolCursor -Value "`"$exe`""
    Write-Host '   автозапуск: включён' -ForegroundColor DarkGray
}

# 6. Запуск через explorer, чтобы процесс не унаследовал права администратора
Start-Process explorer.exe -ArgumentList ('"' + $exe + '"')
Start-Sleep -Seconds 2
$proc = Get-Process CoolCursor -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $proc) {
    Write-Host 'ВНИМАНИЕ: процесс CoolCursor не запустился. Windows отказывает uiAccess-приложению, если подпись не доверена или exe не в Program Files.' -ForegroundColor Yellow
} else {
    Write-Host "Готово. CoolCursor запущен из $($proc.Path)." -ForegroundColor Green
    Write-Host 'В меню трея должна быть строка «Поверх меню Пуск: да (uiAccess)».' -ForegroundColor Green
}
Pause-IfElevated
