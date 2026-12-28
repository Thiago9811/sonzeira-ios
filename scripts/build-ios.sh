#!/usr/bin/env bash
# Build the app for iPhones and iPads with iOS 12 or later.
#
# This only works on a Mac, because only Apple's linker makes programs for iOS.
# `.github/workflows/ios.yml` runs it on one of GitHub's.
#
# Prereqs:
#   - Xcode 16. Apps from Xcode 26 are reported not to start on iOS 12.
#   - Rust with rustup, and CMake for libopus
#
# The app lands in dist/Sonzeira.ipa. It has no signature that counts: whoever
# installs it signs it with their own Apple ID, as Sideloadly does.

set -euo pipefail
cd "$(dirname "$0")/.."

export IPHONEOS_DEPLOYMENT_TARGET=12.0
target=aarch64-apple-ios
rustup target add "$target"
cargo build --release --locked --bin esound-rs --target "$target"

work="target/ios"
app="$work/Payload/Sonzeira.app"
rm -rf "$work"
mkdir -p "$app" dist
cp "${CARGO_TARGET_DIR:-target}/$target/release/esound-rs" "$app/Sonzeira"

# --- what iOS 12 has -----------------------------------------------------

# Since iOS 14.5, the sound has a framework of its own. Before that, it was
# inside of this one, and there it can still be found.
frameworks=/System/Library/Frameworks
install_name_tool -change "$frameworks/AVFAudio.framework/AVFAudio" \
    "$frameworks/AVFoundation.framework/AVFoundation" "$app/Sonzeira"

echo "--- libraries"
otool -L "$app/Sonzeira" | tail -n +2 | awk '{print $1}' | tee "$work/libraries.txt"
known='AVFoundation|AudioToolbox|CoreAudio|CoreFoundation|CoreGraphics|CoreText|Foundation|OpenGLES|QuartzCore|Security|SystemConfiguration|UIKit'
if new="$(grep -vE "^($frameworks/($known)\.framework/[A-Za-z]+|/usr/lib/lib(System\.B|objc\.A|c\+\+\.1|iconv\.2)\.dylib)$" "$work/libraries.txt")"; then
    echo "ERROR: iOS 12 may not have these, and would not start the app:"
    echo "$new"
    exit 1
fi
# Whatever the app expects from the system, to look up what is too new.
nm -mu "$app/Sonzeira" > "$work/symbols.txt"
# iOS 12 would end the app when it calls one of these.
if grep -E '_(CTFontCreateForStringWithLanguage|objc_alloc_init|objc_opt_[a-z]+|__chkstk_darwin|os_sync_[a-z_]+)( |$)' "$work/symbols.txt"; then
    echo "ERROR: these are newer than iOS 12"
    exit 1
fi
vtool -show-build "$app/Sonzeira"

# --- the app around it ---------------------------------------------------

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"
cp ios/Info.plist "$app/Info.plist"
for key in CFBundleShortVersionString CFBundleVersion; do
    plutil -replace "$key" -string "$version" "$app/Info.plist"
done
plutil -convert binary1 "$app/Info.plist"
printf 'APPL????' > "$app/PkgInfo"
ibtool --compile "$app/LaunchScreen.storyboardc" --minimum-deployment-target 12.0 \
    --target-device ipad --target-device iphone ios/LaunchScreen.storyboard
icon() { sips -z "$1" "$1" assets/icon.png --out "$app/$2" > /dev/null; }
icon 120 Icon-60@2x.png
icon 180 Icon-60@3x.png
icon 76 Icon-76~ipad.png
icon 152 Icon-76@2x~ipad.png

codesign --force --sign - "$app"
rm -f dist/Sonzeira.ipa
(cd "$work" && zip -qry ../../dist/Sonzeira.ipa Payload)
ls -lh dist/Sonzeira.ipa
