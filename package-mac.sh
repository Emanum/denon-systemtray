#!/bin/sh
# Builds "build/Denon Widget.app" for this Mac.
set -e
cd "$(dirname "$0")"
PATH="$HOME/.cargo/bin:$PATH"
cargo build --release
app="build/Denon Widget.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp target/release/denon-widget "$app/Contents/MacOS/Denon Widget"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>Denon Widget</string>
  <key>CFBundleIdentifier</key><string>dev.emanum.denon-widget</string>
  <key>CFBundleName</key><string>Denon Widget</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.3.0</string>
  <key>CFBundleVersion</key><string>0.3.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key><string>Finds and controls your Denon speaker on the local network.</string>
</dict></plist>
PLIST
codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "Built $app"
