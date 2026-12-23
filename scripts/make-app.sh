#!/bin/sh
# Build, sign, and install the native Deutsch Trainer.app to /Applications.
# Bundles both the SwiftUI macOS executable and the Rust API engine + data/ so
# the installed app is completely self-contained.
set -eu

cd "$(dirname "$0")/.."
REPO=$(pwd)

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
VERSION="${VERSION:-1.0}"

# 1. Build the Rust API backend in the background while Swift compiles (separate build folders).
cargo build --locked --release --target-dir target &
CARGO_PID=$!

# 2. Build the native SwiftUI macOS app.
. "$REPO/scripts/swift-sdk.sh"
SWIFT_CACHE="$REPO/target/swift-module-cache"
mkdir -p "$SWIFT_CACHE"
swift_build() {
  CLANG_MODULE_CACHE_PATH="$SWIFT_CACHE" swift build \
    --package-path "$REPO/macos" \
    -c release \
    --scratch-path "$REPO/target/swift-build" "$@"
}
SWIFT_OK=1
swift_build -Xswiftc -module-cache-path -Xswiftc "$SWIFT_CACHE" || SWIFT_OK=0
wait "$CARGO_PID"
[ "$SWIFT_OK" = 1 ]

SWIFT_BIN="$REPO/target/swift-build/release/DeutschTrainer"
if [ ! -x "$SWIFT_BIN" ]; then
  SWIFT_BIN=$(swift_build --show-bin-path)/DeutschTrainer
fi

# 3. Assemble target/Deutsch Trainer.app.
APP="$REPO/target/Deutsch Trainer.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/data"

cp "$SWIFT_BIN" "$APP/Contents/MacOS/DeutschTrainer"
cp "$REPO/target/release/deutsch" "$APP/Contents/MacOS/deutsch-server"
chmod +x "$APP/Contents/MacOS/DeutschTrainer" "$APP/Contents/MacOS/deutsch-server"

# Bundle exercise bank and forms data inside Contents/Resources/data/.
cp -R "$REPO/data/uebungen" "$APP/Contents/Resources/data/uebungen"
cp -R "$REPO/data/formen" "$APP/Contents/Resources/data/formen"

# Generate the app icon.
uv run --script "$REPO/macos/make-icon.py" "$APP/Contents/Resources/AppIcon.icns" || echo "Icon skipped (uv could not generate it)"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Deutsch Trainer</string>
  <key>CFBundleDisplayName</key><string>Deutsch Trainer</string>
  <key>CFBundleIdentifier</key><string>local.deutsch-trainer</string>
  <key>CFBundleExecutable</key><string>DeutschTrainer</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>15.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.education</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSAppTransportSecurity</key>
  <dict>
    <key>NSAllowsLocalNetworking</key><true/>
  </dict>
  <key>NSMicrophoneUsageDescription</key><string>Zum Sprechen: deine Antworten werden über das Mikrofon erkannt.</string>
  <key>NSSpeechRecognitionUsageDescription</key><string>Zum Sprechen: deine gesprochenen Antworten werden in Text umgewandelt.</string>
  <key>CFBundleURLTypes</key>
  <array>
    <dict>
      <key>CFBundleURLName</key><string>Deutsch Trainer</string>
      <key>CFBundleURLSchemes</key>
      <array>
        <string>deutschtrainer</string>
      </array>
    </dict>
  </array>
</dict>
</plist>
PLIST

# 4. Codesign inner helper binary first, then the app bundle.
if [ -z "${CODESIGN_IDENTITY:-}" ]; then
  IDENTITIES=$(security find-identity -v -p codesigning 2>/dev/null || true)
  for pattern in "Deutsch Trainer Local" "Apple Development:" "Developer ID Application:"; do
    FOUND=$(printf '%s\n' "$IDENTITIES" | sed -En "s/.*\"(${pattern}[^\"]*)\".*/\1/p" | head -n 1)
    if [ -n "$FOUND" ]; then
      CODESIGN_IDENTITY="$FOUND"
      break
    fi
  done
fi
SIGN_IDENTITY="${CODESIGN_IDENTITY:--}"

if [ "$SIGN_IDENTITY" = "-" ]; then
  codesign --force --sign - "$APP/Contents/MacOS/deutsch-server"
  codesign --force --sign - "$APP"
else
  codesign --force --options runtime --sign "$SIGN_IDENTITY" "$APP/Contents/MacOS/deutsch-server"
  codesign --force --options runtime --entitlements "$REPO/macos/DeutschTrainer.entitlements" --sign "$SIGN_IDENTITY" "$APP"
fi
codesign --verify --deep --strict "$APP"

# 5. Install to /Applications (falling back to ~/Applications if /Applications is not writable).
if [ -n "${INSTALL_DEST:-}" ]; then
  DEST="$INSTALL_DEST"
elif [ -w /Applications ]; then
  DEST="/Applications/Deutsch Trainer.app"
else
  mkdir -p "$HOME/Applications"
  DEST="$HOME/Applications/Deutsch Trainer.app"
fi

if [ "${SKIP_INSTALL:-0}" != "1" ]; then
  rm -rf "$DEST"
  ditto "$APP" "$DEST"
  codesign --verify --deep --strict "$DEST"
  echo "built $APP ($VERSION, signed: $SIGN_IDENTITY) and installed to $DEST"
else
  echo "built $APP ($VERSION, signed: $SIGN_IDENTITY)"
fi
