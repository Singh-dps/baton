#!/bin/sh
# Build a self-contained local app using the current Mac's architecture.
set -eu
cd "$(dirname "$0")/.."
cargo build --locked
npm run build --prefix desktop
cargo build --manifest-path desktop/src-tauri/Cargo.toml --locked
app="target/Baton.app"
mkdir -p "$app/Contents/MacOS"
cp target/debug/relay "$app/Contents/MacOS/relay"
cp desktop/src-tauri/target/debug/baton-desktop "$app/Contents/MacOS/Baton"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>Baton</string>
  <key>CFBundleIdentifier</key><string>dev.baton.switchboard</string>
  <key>CFBundleName</key><string>Baton</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
codesign --force --sign - "$app"
printf 'Built %s/%s\n' "$PWD" "$app"
