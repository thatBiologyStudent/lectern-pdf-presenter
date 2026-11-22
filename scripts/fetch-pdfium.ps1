# Downloads the prebuilt PDFium library (bblanchon/pdfium-binaries) into
# vendor/pdfium/<platform>/ and verifies its SHA-256 checksum.
#
# Usage:  powershell -ExecutionPolicy Bypass -File scripts\fetch-pdfium.ps1 [-Platform win-x64|win-arm64]
#
# The PDFium version must match the pdfium-render feature in Cargo.toml
# (pdfium-render 0.9.5 "pdfium_latest" = PDFium 8125).

param(
    [string]$Platform = ""
)

$ErrorActionPreference = "Stop"

$Version = "8125"
$Hashes = @{
    "win-x64"   = "9a964261760cff52570aabf038ab346d3a5034dd8b30d0d5fe8861235d356b8b"
    "win-arm64" = "d394ba61991fb53f4d87f70988035f337d9e73f2bd2c3c1b966df8c43fcabb05"
}

if ($Platform -eq "") {
    if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { $Platform = "win-arm64" } else { $Platform = "win-x64" }
}
if (-not $Hashes.ContainsKey($Platform)) {
    throw "Unsupported platform '$Platform'. Use win-x64 or win-arm64 (use fetch-pdfium.sh on Linux/macOS)."
}

$Root = Split-Path -Parent $PSScriptRoot
$Dest = Join-Path $Root "vendor\pdfium\$Platform"
$Marker = Join-Path $Dest ".version"

if ((Test-Path $Marker) -and ((Get-Content $Marker -Raw).Trim() -eq $Version)) {
    Write-Host "PDFium $Version for $Platform is already in $Dest"
    exit 0
}

$Url = "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F$Version/pdfium-$Platform.tgz"

# Download into a fresh, empty temporary directory.
$Tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("pdfium-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $Tmp | Out-Null
try {
    $Archive = Join-Path $Tmp "pdfium.tgz"
    Write-Host "Downloading $Url"
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $ProgressPreference = "SilentlyContinue"
    Invoke-WebRequest -Uri $Url -OutFile $Archive -UseBasicParsing

    $Actual = (Get-FileHash -Algorithm SHA256 $Archive).Hash.ToLower()
    if ($Actual -ne $Hashes[$Platform]) {
        throw "Checksum mismatch for pdfium-$Platform.tgz: expected $($Hashes[$Platform]), got $Actual"
    }
    Write-Host "Checksum OK"

    if (Test-Path $Dest) { Remove-Item -Recurse -Force $Dest }
    New-Item -ItemType Directory -Force -Path $Dest | Out-Null
    tar -xzf $Archive -C $Dest
    if ($LASTEXITCODE -ne 0) { throw "tar failed with exit code $LASTEXITCODE" }
    Set-Content -Path $Marker -Value $Version -Encoding ascii
    Write-Host "PDFium $Version for $Platform installed in $Dest"
}
finally {
    Remove-Item -Recurse -Force $Tmp -ErrorAction SilentlyContinue
}
