#requires -Version 7.0
param([Parameter(Mandatory)][string]$OutputDir)

$ErrorActionPreference = 'Stop'
$project = (Resolve-Path "$PSScriptRoot/../baseKeepass").Path
$target = Join-Path $project 'target'
$packages = Join-Path $OutputDir 'PluginPackages'
$optionalPackages = Join-Path $OutputDir 'OptionalPlugins'

function Get-CrateMetadata([string]$Manifest) {
    $data = cargo metadata --manifest-path $Manifest --no-deps --format-version 1 --locked
    if ($LASTEXITCODE) { throw "無法讀取 $Manifest" }
    return ($data | ConvertFrom-Json).packages[0]
}

$sources = Get-ChildItem -Path "$PSScriptRoot/*/plugin.json" -File
if (!$sources) { throw '找不到外掛說明檔。' }
$plugins = foreach ($source in $sources) {
    $info = Get-Content -LiteralPath $source.FullName -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable
    if ($info.name -cne $source.Directory.Name) { throw "外掛名稱與目錄不符：$source" }
    if ($info.Contains('optional') -and $info.optional -isnot [bool]) {
        throw "$source 的 optional 必須是布林值。"
    }
    if ($info.optional -and (!$info.Contains('bundled') -or $info.bundled)) {
        throw "$source 的選用外掛必須設定 bundled 為 false。"
    }
    if ($info.Contains('bundled')) {
        if ($info.bundled -isnot [bool]) { throw "$source 的 bundled 必須是布林值。" }
        if (!$info.bundled) {
            $excluded = Join-Path $packages $info.name
            if (Test-Path -LiteralPath $excluded) {
                throw "輸出目錄已有不隨附的外掛 $excluded，請改用乾淨的輸出目錄。"
            }
            if (!$info.optional) {
                if (Test-Path -LiteralPath (Join-Path $optionalPackages $info.name)) {
                    throw "選用目錄已有不隨附的外掛 $($info.name)，請改用乾淨的輸出目錄。"
                }
                continue
            }
        }
        $info.Remove('bundled')
    }
    foreach ($field in 'description', 'usage', 'permissions') {
        if ($info[$field] -isnot [string] -or !$info[$field].Trim()) { throw "$source 缺少 $field" }
    }
    $info
}

$hostVersion = (Get-CrateMetadata "$project/Cargo.toml").version
foreach ($info in $plugins) {
    $manifest = Join-Path $PSScriptRoot $info.name 'Cargo.toml'
    $crate = Get-CrateMetadata $manifest
    $lib = $crate.targets | Where-Object { 'cdylib' -in $_.crate_types }
    if (!$lib) { throw "$manifest 未設定 cdylib" }
    cargo build --manifest-path $manifest --lib --release --locked --target-dir $target
    if ($LASTEXITCODE) { throw "建置失敗：$manifest" }

    $destination = if ($info.optional) { $optionalPackages } else { $packages }
    $folder = New-Item -ItemType Directory -Path (Join-Path $destination $info.name) -Force
    if ($info.optional) {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot $info.name 'README.md') -Destination $folder.FullName
    }
    $info.Remove('optional')
    $dll = Join-Path $folder.FullName 'plugin.dll'
    Copy-Item -LiteralPath "$target/release/$($lib.name).dll" -Destination $dll
    $info.version = $crate.version
    $info.host_version = $hostVersion
    $info.sha256 = (Get-FileHash -LiteralPath $dll -Algorithm SHA256).Hash.ToLowerInvariant()
    $info | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$folder/plugin.json" -Encoding utf8NoBOM
}
