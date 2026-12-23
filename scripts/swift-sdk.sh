# Sourced by make-app.sh and check.sh: picks the SDK for `swift build`.
# Standalone Command Line Tools for macOS 27 ships SwiftUI.State as a macro whose compiler plugin
# (SwiftUIMacros) only comes with the full Xcode.app; without it, fall back to the bundled MacOSX26 SDK.
if [ -z "${SDKROOT:-}" ] \
   && [ ! -f "$(xcode-select -p)/usr/lib/swift/host/plugins/libSwiftUIMacros.dylib" ] \
   && [ -d "/Library/Developer/CommandLineTools/SDKs/MacOSX26.sdk" ]; then
  export SDKROOT="/Library/Developer/CommandLineTools/SDKs/MacOSX26.sdk"
fi
