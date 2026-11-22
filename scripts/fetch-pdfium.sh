#!/bin/sh
# Downloads the prebuilt PDFium library (bblanchon/pdfium-binaries) into
# vendor/pdfium/<platform>/ and verifies its SHA-256 checksum.
#
# Usage:  scripts/fetch-pdfium.sh [linux-x64|linux-arm64|mac-arm64|mac-x64|mac-univ]
#
# The PDFium version must match the pdfium-render feature in Cargo.toml
# (pdfium-render 0.9.5 "pdfium_latest" = PDFium 8125).
set -eu

VERSION=8125

platform="${1:-}"
if [ -z "$platform" ]; then
    os=$(uname -s)
    arch=$(uname -m)
    case "$os" in
        Linux)  os=linux ;;
        Darwin) os=mac ;;
        *) echo "Unsupported OS '$os' (use fetch-pdfium.ps1 on Windows)" >&2; exit 1 ;;
    esac
    case "$arch" in
        x86_64|amd64)  arch=x64 ;;
        aarch64|arm64) arch=arm64 ;;
        *) echo "Unsupported architecture '$arch'" >&2; exit 1 ;;
    esac
    platform="$os-$arch"
fi

case "$platform" in
    linux-x64)   hash=e1c3ce6e270cb5e0c20816b379ad9f2c1309972697c505f508de92bf5e7d6659 ;;
    linux-arm64) hash=8b8818f2ec57d1b213d952ca6d7f0ffeca9d0110487d0e20ad83ba918bc92efa ;;
    mac-arm64)   hash=4939bd935ac83ddc09a3a4f038bc43a19cea1660316a3667f26cb07a070e139d ;;
    mac-x64)     hash=8a5193535b80c7215d8932f6647ae5097465b6dba2811602c21e120c2af112b0 ;;
    mac-univ)    hash=0cf06803b9a4acc489fc967a1b05990622ca1cf41fa027ff9cc89eeab9b19279 ;;
    win-x64)     hash=9a964261760cff52570aabf038ab346d3a5034dd8b30d0d5fe8861235d356b8b ;;
    win-arm64)   hash=d394ba61991fb53f4d87f70988035f337d9e73f2bd2c3c1b966df8c43fcabb05 ;;
    *) echo "Unsupported platform '$platform'" >&2; exit 1 ;;
esac

root=$(cd "$(dirname "$0")/.." && pwd)
dest="$root/vendor/pdfium/$platform"

if [ -f "$dest/.version" ] && [ "$(cat "$dest/.version")" = "$VERSION" ]; then
    echo "PDFium $VERSION for $platform is already in $dest"
    exit 0
fi

url="https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F$VERSION/pdfium-$platform.tgz"

# Download into a fresh, empty temporary directory.
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

echo "Downloading $url"
curl -fL --retry 3 -o "$tmp/pdfium.tgz" "$url"

if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "$tmp/pdfium.tgz" | cut -d' ' -f1)
else
    actual=$(shasum -a 256 "$tmp/pdfium.tgz" | cut -d' ' -f1)
fi
if [ "$actual" != "$hash" ]; then
    echo "Checksum mismatch for pdfium-$platform.tgz: expected $hash, got $actual" >&2
    exit 1
fi
echo "Checksum OK"

rm -rf "$dest"
mkdir -p "$dest"
tar -xzf "$tmp/pdfium.tgz" -C "$dest"
echo "$VERSION" > "$dest/.version"
echo "PDFium $VERSION for $platform installed in $dest"
