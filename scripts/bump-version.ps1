<#
.SYNOPSIS
    Updates the Schwartz Quartet application version across all Tauri, npm, and Cargo manifests.
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\bump-version.ps1 0.1.2
    powershell -ExecutionPolicy Bypass -File scripts\bump-version.ps1 0.2.0 -Build
#>
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string]$Version,

    [switch]$Build
)

$ErrorActionPreference = 'Stop'

if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    throw "Invalid version '$Version'. Expected Semantic Version with 3 numbers, e.g. 0.1.2 or 0.2.0 (required by Windows MSI)."
}

$parts = $Version.Split('.') | ForEach-Object { [int]$_ }
if ($parts[0] -gt 255 -or $parts[1] -gt 255 -or $parts[2] -gt 65534) {
    throw "Windows MSI requires MAJOR <= 255, MINOR <= 255, PATCH <= 65534."
}

$root = Split-Path -Parent $PSScriptRoot
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)

# 1. src-tauri/tauri.conf.json
$tauriPath = Join-Path $root 'src-tauri\tauri.conf.json'
$tauriRaw = [System.IO.File]::ReadAllText($tauriPath, $utf8NoBom)
$tauriUpdated = [regex]::Replace($tauriRaw, '("version"\s*:\s*")\d+\.\d+\.\d+(")', "`${1}$Version`${2}", 1)
[System.IO.File]::WriteAllText($tauriPath, $tauriUpdated, $utf8NoBom)

# 2. package.json
$pkgPath = Join-Path $root 'package.json'
$pkgRaw = [System.IO.File]::ReadAllText($pkgPath, $utf8NoBom)
$pkgUpdated = [regex]::Replace($pkgRaw, '("version"\s*:\s*")\d+\.\d+\.\d+(")', "`${1}$Version`${2}", 1)
[System.IO.File]::WriteAllText($pkgPath, $pkgUpdated, $utf8NoBom)

# 2b. package-lock.json (root and packages[""] version)
$pkgLockPath = Join-Path $root 'package-lock.json'
if (Test-Path $pkgLockPath) {
    $pkgLockRaw = [System.IO.File]::ReadAllText($pkgLockPath, $utf8NoBom)
    $pkgLockUpdated = [regex]::Replace($pkgLockRaw, '(?m)^(  "version"\s*:\s*")\d+\.\d+\.\d+(")', "`${1}$Version`${2}", 1)
    $pkgLockUpdated = [regex]::Replace($pkgLockUpdated, '(""[\s]*:[\s]*\{[\s]*"name"\s*:\s*"[^"]+"\s*,\s*"version"\s*:\s*")\d+\.\d+\.\d+(")', "`${1}$Version`${2}", 1)
    [System.IO.File]::WriteAllText($pkgLockPath, $pkgLockUpdated, $utf8NoBom)
}

# 3. Cargo.toml ([workspace.package])
$cargoPath = Join-Path $root 'Cargo.toml'
$cargoRaw = [System.IO.File]::ReadAllText($cargoPath, $utf8NoBom)
$cargoUpdated = [regex]::Replace($cargoRaw, '(\[workspace\.package\][\r\n]+version\s*=\s*")\d+\.\d+\.\d+(")', "`${1}$Version`${2}", 1)
[System.IO.File]::WriteAllText($cargoPath, $cargoUpdated, $utf8NoBom)

Write-Host "Updated version to $Version in:" -ForegroundColor Green
Write-Host "  - src-tauri/tauri.conf.json"
Write-Host "  - package.json"
if (Test-Path $pkgLockPath) {
    Write-Host "  - package-lock.json"
}
Write-Host "  - Cargo.toml"

if ($Build) {
    Write-Host ""
    Write-Host "Building Schwartz Quartet $Version Windows Setup (.msi & -setup.exe)..." -ForegroundColor Cyan
    Push-Location $root
    try {
        npx tauri build
        if ($LASTEXITCODE -ne 0) {
            exit $LASTEXITCODE
        }
        Write-Host ""
        Write-Host "Installers ready in:" -ForegroundColor Green
        Write-Host "  - $root\target\release\bundle\msi"
        Write-Host "  - $root\target\release\bundle\nsis"
    } finally {
        Pop-Location
    }
} else {
    Write-Host ""
    Write-Host "Next step: run 'npx tauri build' (or rerun with -Build) to generate .msi and -setup.exe." -ForegroundColor Yellow
}
