#!/bin/sh
# Per-user installer for Lectern on Linux (no root required).
# Installs the binary, libpdfium.so, icon, and .desktop entry so Lectern appears
# in application menus and "Open with", without changing the default PDF viewer.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
data_home="${XDG_DATA_HOME:-$HOME/.local/share}"
app_dir="$data_home/lectern"
bin_dir="$HOME/.local/bin"
icon_dir="$data_home/icons/hicolor/512x512/apps"
desktop_dir="$data_home/applications"

mkdir -p "$app_dir" "$bin_dir" "$icon_dir" "$desktop_dir"

cp "$here/lectern" "$app_dir/lectern"
chmod +x "$app_dir/lectern"
cp "$here/libpdfium.so" "$app_dir/libpdfium.so"
cp "$here/LICENSE-PDFIUM.txt" "$app_dir/LICENSE-PDFIUM.txt"

ln -sf "$app_dir/lectern" "$bin_dir/lectern"
cp "$here/lectern.png" "$icon_dir/lectern.png"

sed "s|^Exec=.*|Exec=$app_dir/lectern %f|" "$here/lectern.desktop" > "$desktop_dir/lectern.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$desktop_dir" >/dev/null 2>&1 || true
fi

echo "Installed Lectern to $app_dir"
echo "Desktop entry written to $desktop_dir/lectern.desktop"
