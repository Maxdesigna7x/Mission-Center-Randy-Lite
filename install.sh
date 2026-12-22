#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
app=mission-center-randy-lite
if [[ ${1:-} != --prebuilt ]]; then
  cargo build --locked --release
  src="target/release/$app"
else
  src="./$app"
fi
bin="$HOME/.local/bin"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
mkdir -p "$bin" "$data/applications" "$data/icons/hicolor/scalable/apps"
install -m755 "$src" "$bin/$app.new"
mv "$bin/$app.new" "$bin/$app"
install -m644 "$app.svg" "$data/icons/hicolor/scalable/apps/$app.svg"
cat > "$data/applications/$app.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Mission Center Randy Lite
GenericName=Monitor de recursos
Comment=Rendimiento, procesos y servicios del sistema
Exec="$bin/$app"
Icon=$app
Terminal=false
Categories=System;Monitor;
Keywords=CPU;GPU;RAM;Randy;Lite;procesos;monitor;
StartupWMClass=$app
DESKTOP
if command -v update-desktop-database >/dev/null; then update-desktop-database "$data/applications"; fi
