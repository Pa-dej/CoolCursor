#Requires -RunAsAdministrator
<#
  Собирает CoolCursor с манифестом uiAccess=true, подписывает самоподписанным сертификатом,
  добавляет сертификат в доверенные (только на этой машине) и ставит программу в Program Files.

  Зачем: меню Пуск, Центр уведомлений и прочие «иммерсивные» панели Windows живут в z-полосе
  выше любых обычных topmost-окон. Единственный документированный способ оказаться над ними —
  uiAccess=true, а такие exe Windows запускает только подписанными и из защищённой папки.

  Запуск (PowerShell от администратора):
      Set-ExecutionPolicy -Scope Process Bypass
      .\install-uiaccess.ps1

  Удаление:
      .\install-uiaccess.ps1 -Uninstall
#>
param([switch]$Uninstall)

$ErrorActionPreference = 'Stop'
$root    = Split-Path -Parent $MyInvocation.MyCommand.Path
$dest    = Join-Path $env:ProgramFiles 'CoolCursor'
$subject = 'CN=CoolCursor Dev'

Get-Process CoolCursor -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 300

if ($Uninstall) {
    Remove-Item -Recurse -Force $dest -ErrorAction SilentlyContinue
    Remove-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'CoolCursor' -ErrorAction SilentlyContinue
    foreach ($store in 'Cert:\LocalMachine\Root', 'Cert:\LocalMachine\TrustedPublisher', 'Cert:\CurrentUser\My') {
        Get-ChildItem $store | Where-Object Subject -eq $subject | Remove-Item -Force
    }
    Write-Host 'CoolCursor удалён.' -ForegroundColor Green
    return
}

# 1. Сборка с uiAccess
$out = Join-Path $root 'bin\uiaccess'
Write-Host '>> dotnet publish (UiAccess=true)...' -ForegroundColor Cyan
dotnet publish (Join-Path $root 'CoolCursor.csproj') -c Release -r win-x64 --self-contained false -p:UiAccess=true -o $out
if ($LASTEXITCODE -ne 0) { throw 'Сборка не удалась.' }

# 2. Сертификат для подписи кода (создаём один раз)
$cert = Get-ChildItem Cert:\CurrentUser\My | Where-Object Subject -eq $subject | Select-Object -First 1
if (-not $cert) {
    Write-Host '>> Создаю самоподписанный сертификат...' -ForegroundColor Cyan
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $subject `
        -CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddYears(10) `
        -KeyUsage DigitalSignature -KeyAlgorithm RSA -KeyLength 2048
}

# 3. Доверяем ему на этой машине (нужно и Root, и TrustedPublisher)
$cer = Join-Path $env:TEMP 'CoolCursorDev.cer'
Export-Certificate -Cert $cert -FilePath $cer | Out-Null
foreach ($store in 'Cert:\LocalMachine\Root', 'Cert:\LocalMachine\TrustedPublisher') {
    if (-not (Get-ChildItem $store | Where-Object Thumbprint -eq $cert.Thumbprint)) {
        Import-Certificate -FilePath $cer -CertStoreLocation $store | Out-Null
    }
}
Remove-Item $cer -ErrorAction SilentlyContinue

# 4. Подпись exe и dll
Write-Host '>> Подписываю...' -ForegroundColor Cyan
foreach ($f in Get-ChildItem $out -Include *.exe, *.dll -Recurse) {
    $sig = Set-AuthenticodeSignature -FilePath $f.FullName -Certificate $cert -HashAlgorithm SHA256
    if ($sig.Status -ne 'Valid') { throw "Не удалось подписать $($f.Name): $($sig.StatusMessage)" }
}

# 5. Установка в Program Files
Write-Host ">> Копирую в $dest..." -ForegroundColor Cyan
New-Item -ItemType Directory -Force $dest | Out-Null
Copy-Item (Join-Path $out '*') $dest -Recurse -Force

# Автозапуск, если он уже был включён, перенацеливаем на новый exe
$run = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name CoolCursor -ErrorAction SilentlyContinue
if ($run) { Set-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name CoolCursor -Value "`"$dest\CoolCursor.exe`"" }

# запускаем через explorer, чтобы процесс не унаследовал права администратора
Start-Process explorer.exe -ArgumentList ('"' + (Join-Path $dest 'CoolCursor.exe') + '"')
Write-Host "Готово. CoolCursor запущен из $dest и теперь рисуется поверх меню Пуск." -ForegroundColor Green
