#requires -Version 5.1
param([switch]$Uninstall)
$ErrorActionPreference = 'Stop'
$name = 'basekeepass.firefox'
$folder = 'HKCU:\Software\Mozilla\NativeMessagingHosts'
$key = Join-Path $folder $name
$manifest = Join-Path $PSScriptRoot "$name.json"
$exe = Join-Path $PSScriptRoot 'basekeepass-firefox.exe'

if (Test-Path -LiteralPath $key) {
    $registered = Get-Item -LiteralPath $key
    if ($registered.GetValue('') -ne $manifest -or $registered.ValueCount -ne 1 -or $registered.SubKeyCount -ne 0) {
        throw '已有其他版本的連線設定，請先在舊版資料夾執行 Register.ps1 -Uninstall。'
    }
}
if (Test-Path -LiteralPath $manifest) {
    $file = Get-Item -LiteralPath $manifest
    if ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw '設定檔不可使用連結。' }
    $old = Get-Content -LiteralPath $manifest -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($old.name -ne $name -or $old.path -ne $exe) { throw '資料夾已有其他設定檔，請檢查安裝位置。' }
}
if ($Uninstall) {
    if (Test-Path -LiteralPath $key) { Remove-Item -LiteralPath $key }
    if (Test-Path -LiteralPath $manifest) { Remove-Item -LiteralPath $manifest }
    Write-Output '已移除此 Windows 使用者的 BaseFirefox 連線設定。'
    return
}
if (!(Test-Path -LiteralPath $exe -PathType Leaf)) { throw '找不到本機通訊程式。請完整解壓縮再試。' }
$data = [ordered]@{
    name = $name
    description = 'baseKeepass Firefox'
    path = $exe
    type = 'stdio'
    allowed_extensions = @('basefirefox@basekeepass.local')
}
[IO.File]::WriteAllText($manifest, ($data | ConvertTo-Json), [Text.UTF8Encoding]::new($false))
if (!(Test-Path -LiteralPath $key)) { $null = New-Item -Path $key -Force }
Set-Item -LiteralPath $key -Value $manifest
Write-Output '已完成目前使用者的 BaseFirefox 本機連線設定。'
