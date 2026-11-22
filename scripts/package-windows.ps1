# Packages the Windows release build into dist/lectern-<version>-windows-x64.zip
# containing lectern.exe, pdfium.dll, LICENSE-PDFIUM.txt, and README.md.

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
