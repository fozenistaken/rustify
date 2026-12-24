#!/bin/sh
# Builds dist/Rustify.dmg from app/target/release/Claude-rustify. Usage: packaging/macos.sh <version>
set -eu
cd "$(dirname "$0")/.."
version=$1
app=dist/dmg/Rustify.app
icons=dist/app.iconset
rm -rf dist/dmg "$icons"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$icons"

cp app/target/release/Claude-rustify "$app/Contents/MacOS/Rustify"
cp LICENSE dist/THIRD-PARTY.txt "$app/Contents/Resources/"
for size in 16 32 128 256 512; do
    sips -z $size $size app/assets/app-1024.png --out "$icons/icon_${size}x$size.png" >/dev/null
    double=$((size * 2))
    sips -z $double $double app/assets/app-1024.png --out "$icons/icon_${size}x$size@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/app.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>com.rustify.desktop</string>
    <key>CFBundleName</key><string>Rustify</string>
    <key>CFBundleExecutable</key><string>Rustify</string>
    <key>CFBundleIconFile</key><string>app</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>13.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSAudioCaptureUsageDescription</key><string>Rustify listens to its own player so the DJ decks, effects and equalizer can change the sound.</string>
</dict>
</plist>
PLIST

codesign --force --sign - "$app"
codesign --verify --strict "$app"
ln -s /Applications dist/dmg/Applications
hdiutil create -volname Rustify -srcfolder dist/dmg -ov -format UDZO dist/Rustify.dmg
