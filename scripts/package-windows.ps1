# Packages the Windows release build into dist/lectern-<version>-windows-x64.zip
# and (when Inno Setup 6 ISCC.exe is available) dist/lectern-<version>-windows-x64-setup.exe.

param(
    [switch]$RequireInstaller
)

$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$CargoToml = Get-Content (Join-Path $Root "Cargo.toml") -Raw
if ($CargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
    $Version = $Matches[1]
} else {
    throw "Could not read version from Cargo.toml"
}

$Exe = Join-Path $Root "target\release\lectern.exe"
$Dll = Join-Path $Root "vendor\pdfium\win-x64\bin\pdfium.dll"
$License = Join-Path $Root "vendor\pdfium\win-x64\LICENSE"
$Readme = Join-Path $Root "README.md"

foreach ($f in @($Exe, $Dll, $License, $Readme)) {
    if (-not (Test-Path $f)) { throw "Missing required file: $f" }
}

$Dist = Join-Path $Root "dist"
$Stage = Join-Path $Dist "stage\lectern"
if (Test-Path (Join-Path $Dist "stage")) { Remove-Item -Recurse -Force (Join-Path $Dist "stage") }
New-Item -ItemType Directory -Force -Path $Stage | Out-Null

Copy-Item $Exe (Join-Path $Stage "lectern.exe")
Copy-Item $Dll (Join-Path $Stage "pdfium.dll")
Copy-Item $License (Join-Path $Stage "LICENSE-PDFIUM.txt")
Copy-Item $Readme (Join-Path $Stage "README.md")

$ZipPath = Join-Path $Dist "lectern-$Version-windows-x64.zip"
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
Compress-Archive -Path $Stage -DestinationPath $ZipPath
Remove-Item -Recurse -Force (Join-Path $Dist "stage")

Write-Host "Packaged $ZipPath"

# Build the Inno Setup installer if ISCC.exe is installed.
$Iscc = $null
$cmd = Get-Command iscc -ErrorAction SilentlyContinue
if ($cmd) {
    $Iscc = $cmd.Source
} else {
    foreach ($candidate in @(
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
        "C:\Program Files\Inno Setup 6\ISCC.exe",
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe")
    )) {
        if (Test-Path $candidate) {
            $Iscc = $candidate
            break
        }
    }
}

if ($Iscc) {
    $Iss = Join-Path $Root "packaging\windows\lectern.iss"
    & $Iscc "/DMyAppVersion=$Version" $Iss
    if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE" }
    $SetupExe = Join-Path $Dist "lectern-$Version-windows-x64-setup.exe"
    if (-not (Test-Path $SetupExe)) { throw "Expected installer not found: $SetupExe" }
    Write-Host "Packaged $SetupExe"
} elseif ($RequireInstaller) {
    throw "Inno Setup 6 (ISCC.exe) is required but was not found."
} else {
    Write-Host "Inno Setup 6 not found locally; skipping setup.exe."
}
