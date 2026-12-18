param(
    [string]$Repository = 'ademboo5153H/minibrowser-updates',
    [switch]$BundleOnly
)

$ErrorActionPreference = 'Stop'
$projectDir = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$tauriDir = Join-Path $projectDir 'src-tauri'
$config = Get-Content -LiteralPath (Join-Path $tauriDir 'tauri.conf.json') -Raw | ConvertFrom-Json
$version = $config.version
$keyPath = Join-Path $env:USERPROFILE '.tauri\minibrowser-updater.key'

if (!(Test-Path -LiteralPath $keyPath)) {
    throw "Missing updater signing key at $keyPath"
}

$previousKey = $env:TAURI_SIGNING_PRIVATE_KEY
$previousPassword = $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD
try {
    $env:TAURI_SIGNING_PRIVATE_KEY = $keyPath
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ''
    Push-Location $tauriDir
    try {
        if ($BundleOnly) {
            cargo tauri bundle --bundles nsis
        } else {
            cargo tauri build --bundles nsis
        }
        if ($LASTEXITCODE -ne 0) { throw 'Tauri release packaging failed' }
    } finally {
        Pop-Location
    }
} finally {
    $env:TAURI_SIGNING_PRIVATE_KEY = $previousKey
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $previousPassword
}

$productName = $config.productName
$name = "${productName}_${version}_x64-setup.exe"
$bundleDir = Join-Path $tauriDir 'target\release\bundle\nsis'
$installer = Join-Path $bundleDir $name
$signatureFile = "$installer.sig"
if (!(Test-Path -LiteralPath $installer) -or !(Test-Path -LiteralPath $signatureFile)) {
    throw 'The signed installer or its updater signature was not produced.'
}

$releaseDir = Join-Path $projectDir "releases\v$version"
New-Item -ItemType Directory -Force -Path $releaseDir | Out-Null
Copy-Item -LiteralPath $installer -Destination (Join-Path $releaseDir $name)
Copy-Item -LiteralPath $signatureFile -Destination (Join-Path $releaseDir "$name.sig")

$manifest = [ordered]@{
    version = $version
    notes = "$productName $version"
    platforms = [ordered]@{
        'windows-x86_64' = [ordered]@{
            signature = (Get-Content -LiteralPath $signatureFile -Raw).Trim()
            url = "https://github.com/$Repository/releases/download/v$version/$name"
        }
    }
}
$manifest | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $releaseDir 'latest.json') -Encoding utf8
Write-Output "Release assets ready in $releaseDir"
