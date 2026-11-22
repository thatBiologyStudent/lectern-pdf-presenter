#!/bin/sh
# Packages a Linux or macOS release build into dist/.
# Usage: scripts/package-unix.sh <linux-x64|mac-arm64|mac-x64>
set -eu

platform="${1:-}"
if [ -z "$platform" ]; then
    echo "Usage: $0 <linux-x64|mac-arm64|mac-x64>" >&2
    exit 1
fi

root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$root/Cargo.toml" | head -n 1)
if [ -z "$version" ]; then
    echo "Could not read version from Cargo.toml" >&2
    exit 1
fi

bin="$root/target/release/lectern"
if [ ! -f "$bin" ]; then
    echo "Missing release binary: $bin" >&2
    exit 1
fi

dist="$root/dist"
stage="$dist/stage"
rm -rf "$stage"
mkdir -p "$dist"

case "$platform" in
    linux-x64)
        pkg="$stage/lectern"
        mkdir -p "$pkg"
        cp "$bin" "$pkg/lectern"
        chmod +x "$pkg/lectern"
        cp "$root/vendor/pdfium/linux-x64/lib/libpdfium.so" "$pkg/libpdfium.so"
        cp "$root/vendor/pdfium/linux-x64/LICENSE" "$pkg/LICENSE-PDFIUM.txt"
        cp "$root/assets/lectern.png" "$pkg/lectern.png"
        cp "$root/packaging/linux/lectern.desktop" "$pkg/lectern.desktop"
        cp "$root/packaging/linux/install.sh" "$pkg/install.sh"
        chmod +x "$pkg/install.sh"
        cp "$root/README.md" "$pkg/README.md"
        out="$dist/lectern-$version-linux-x64.tar.gz"
        rm -f "$out"
        tar -czf "$out" -C "$stage" lectern
        echo "Packaged $out"
        ;;
    mac-arm64|mac-x64)
        arch="${platform#mac-}"
        app="$stage/Lectern.app"
        mkdir -p "$app/Contents/MacOS" "$app/Contents/Frameworks" "$app/Contents/Resources"

        cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>Lectern</string>
    <key>CFBundleDisplayName</key>
    <string>Lectern</string>
    <key>CFBundleIdentifier</key>
    <string>io.github.thatbiologystudent.lectern</string>
    <key>CFBundleVersion</key>
    <string>$version</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
    <key>CFBundleExecutable</key>
    <string>lectern</string>
    <key>CFBundleIconFile</key>
    <string>Lectern</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key>
            <string>PDF Document</string>
            <key>CFBundleTypeRole</key>
            <string>Viewer</string>
            <key>LSHandlerRank</key>
            <string>Alternate</string>
            <key>LSItemContentTypes</key>
            <array>
                <string>com.adobe.pdf</string>
            </array>
        </dict>
    </array>
</dict>
</plist>
EOF

        cp "$bin" "$app/Contents/MacOS/lectern"
        chmod +x "$app/Contents/MacOS/lectern"
        cp "$root/vendor/pdfium/$platform/lib/libpdfium.dylib" "$app/Contents/Frameworks/libpdfium.dylib"
        cp "$root/vendor/pdfium/$platform/LICENSE" "$app/Contents/Resources/LICENSE-PDFIUM.txt"

        iconset="$stage/Lectern.iconset"
        mkdir -p "$iconset"
        src_png="$root/assets/lectern.png"
        for sz in 16 32 128 256 512; do
            sips -z "$sz" "$sz" "$src_png" --out "$iconset/icon_${sz}x${sz}.png" >/dev/null
        done
        for sz in 16 32 128 256; do
            sz2=$((sz * 2))
            sips -z "$sz2" "$sz2" "$src_png" --out "$iconset/icon_${sz}x${sz}@2x.png" >/dev/null
        done
        iconutil -c icns "$iconset" -o "$app/Contents/Resources/Lectern.icns"

        codesign --force --deep --sign - "$app"

        out="$dist/lectern-$version-macos-$arch.zip"
        rm -f "$out"
        ditto -c -k --keepParent "$app" "$out"
        echo "Packaged $out"
        ;;
    *)
        echo "Unsupported platform '$platform'" >&2
        exit 1
        ;;
esac

rm -rf "$stage"
