#requires -Version 7.0
param([Parameter(Mandatory)][string]$OutputDir)
$ErrorActionPreference = 'Stop'
$target = Join-Path (Resolve-Path "$PSScriptRoot/../../baseKeepass") 'target'
$source = Join-Path $PSScriptRoot 'firefox-extension'
$version = (Get-Content -LiteralPath "$source/manifest.json" -Raw | ConvertFrom-Json).version
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw '請檢查 Firefox 擴充套件的版號。' }
$zip = Join-Path $OutputDir "BaseFirefox-$version.zip"
if (Test-Path -LiteralPath $zip) { throw '指定目錄已有同版 ZIP，請改用新的輸出目錄。' }
cargo build --locked --release --manifest-path "$PSScriptRoot/Cargo.toml" --bin basekeepass-firefox --target-dir $target
if ($LASTEXITCODE) { throw '本機通訊程式建置失敗。' }
$bridge = New-Item -ItemType Directory -Force -Path "$OutputDir/FirefoxBridge"
Copy-Item -LiteralPath "$target/release/basekeepass-firefox.exe", "$PSScriptRoot/FirefoxBridge/Register.ps1" -Destination $bridge
$files = 'manifest.json','icon.png','background.js','panel.html','panel.js','panel.css' | ForEach-Object { Join-Path $source $_ }
$files += (Resolve-Path "$PSScriptRoot/../../baseKeepass/LICENSE").Path
Compress-Archive -LiteralPath $files -DestinationPath $zip
$archive = [IO.Compression.ZipFile]::OpenRead((Resolve-Path $zip))
try {
    if ($archive.Entries.Count -ne $files.Count) { throw '檔案數量不符。' }
    foreach ($file in $files) {
        $stream = $archive.GetEntry((Split-Path $file -Leaf)).Open()
        try {
            if ((Get-FileHash -InputStream $stream).Hash -ne (Get-FileHash -LiteralPath $file).Hash) {
                throw "檔案不符 $file"
            }
        } finally { $stream.Dispose() }
    }
} finally { $archive.Dispose() }
Get-FileHash -LiteralPath $zip
