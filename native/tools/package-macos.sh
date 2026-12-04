#!/bin/bash
# Package an already-built aarch64-apple-darwin release on an Apple Silicon Mac.
set -euo pipefail

fail() { printf 'macOS packaging: %s\n' "$*" >&2; exit 1; }
[[ $# -eq 4 ]] || fail 'Usage: package-macos.sh SOURCE_ROOT BINARY VERSION OUTPUT_DIR'
[[ $(uname -s) == Darwin ]] || fail 'Run this script on macOS.'
[[ $(uname -m) == arm64 ]] || fail 'Run this script on Apple Silicon (arm64).'

source_root=$(cd "$1" && pwd -P)
binary=$2
version=$3
output_dir=$4
[[ -f "$binary" ]] || fail "Binary does not exist: $binary"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9.-]+)?(\+[A-Za-z0-9.-]+)?$ ]] || fail 'VERSION must be a semantic version without a v prefix.'
numeric_version=${version%%[-+]*}
icon="$source_root/native/assets/icon.png"
script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
readme="$script_dir/../packaging/README-macos.txt"
[[ -f "$icon" && -f "$readme" ]] || fail 'Missing source icon.png or packaging README-macos.txt.'
for tool in lipo sips iconutil codesign ditto plutil shasum xcrun; do
    command -v "$tool" >/dev/null || fail "Required Apple build tool is unavailable: $tool"
done
[[ $(lipo -archs "$binary") == arm64 ]] || fail 'BINARY must contain exactly the arm64 architecture.'
minimum_system_version=13.0
binary_minimum=$(xcrun vtool -show-build "$binary" | awk '$1 == "minos" { print $2 }')
[[ "$binary_minimum" == "$minimum_system_version" || "$binary_minimum" == "$minimum_system_version.0" ]] || fail "BINARY deployment target must be $minimum_system_version; found: $binary_minimum"

mkdir -p "$output_dir"
output_dir=$(cd "$output_dir" && pwd -P)
archive="$output_dir/swtor-calculator-$version-macos-arm64.zip"
work=$(mktemp -d "$output_dir/.macos-package.XXXXXX")
trap 'rm -rf "$work"' EXIT
payload="$work/payload"
app="$payload/SWTOR Gear Calculator.app"
executable="$app/Contents/MacOS/swtor-calculator"
resources="$app/Contents/Resources"
mkdir -p "$app/Contents/MacOS" "$resources" "$work/AppIcon.iconset"
install -m 755 "$binary" "$executable"
# Keep the genuine Rust executable as CFBundleExecutable, with no shell wrapper.
cmp "$binary" "$executable"
install -m 644 "$readme" "$payload/README-macos.txt"

for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$icon" --out "$work/AppIcon.iconset/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z "$double" "$double" "$icon" --out "$work/AppIcon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$work/AppIcon.iconset" -o "$resources/AppIcon.icns"
cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleDisplayName</key><string>SWTOR Gear Calculator</string>
    <key>CFBundleExecutable</key><string>swtor-calculator</string>
    <key>CFBundleIconFile</key><string>AppIcon.icns</string>
    <key>CFBundleIdentifier</key><string>com.swtor-calculator.app</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleName</key><string>SWTOR Gear Calculator</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$numeric_version</string>
    <key>CFBundleVersion</key><string>$numeric_version</string>
    <key>SWTORReleaseVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>$minimum_system_version</string>
    <key>LSArchitecturePriority</key><array><string>arm64</string></array>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
plutil -lint "$app/Contents/Info.plist"
chmod 644 "$app/Contents/Info.plist" "$resources/AppIcon.icns"
find "$payload" -type d -exec chmod 755 {} +

# Community build: local integrity signature, not Developer ID or notarization.
codesign --force --sign - --timestamp=none "$app"
codesign --verify --deep --strict --verbose=2 "$app"
[[ -x "$executable" ]] || fail 'The packaged executable lost its executable bit.'

# Archive only the app and guide; never copy configuration, credentials or build files.
ditto -c -k --norsrc --noextattr "$payload" "$work/archive.zip"
# Verify the delivered archive, including permissions and signature after extraction.
ditto -x -k "$work/archive.zip" "$work/unpacked"
unpacked_app="$work/unpacked/SWTOR Gear Calculator.app"
[[ -x "$unpacked_app/Contents/MacOS/swtor-calculator" ]] || fail 'ZIP did not preserve the executable bit.'
cmp "$executable" "$unpacked_app/Contents/MacOS/swtor-calculator"
plutil -lint "$unpacked_app/Contents/Info.plist"
codesign --verify --deep --strict --verbose=2 "$unpacked_app"
mv -f "$work/archive.zip" "$archive"
printf 'Created %s\n' "$archive"
shasum -a 256 "$archive"
