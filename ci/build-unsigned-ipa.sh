#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
command -v xcodebuild >/dev/null || { echo 'Build requires macOS with Xcode and the iOS SDK.' >&2; exit 1; }
command -v pod >/dev/null || { echo 'Install CocoaPods before building.' >&2; exit 1; }

output="$PWD/build/Seafile-Simple-unsigned.ipa"
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT

# UniversalDetector refers to a public submodule by its SSH URL.
GIT_CONFIG_COUNT=1 \
GIT_CONFIG_KEY_0=url.https://github.com/BYVoid/uchardet.git.insteadOf \
GIT_CONFIG_VALUE_0=git@github.com:BYVoid/uchardet.git \
    pod install
xcodebuild -workspace seafilePro.xcworkspace -scheme seafileApp \
  -configuration Release -sdk iphoneos -destination 'generic/platform=iOS' \
  -derivedDataPath "$work/DerivedData" \
  CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO CODE_SIGN_IDENTITY= DEVELOPMENT_TEAM= \
  build

app="$work/DerivedData/Build/Products/Release-iphoneos/SeafilePro.app"
test -f "$app/Info.plist"
binary="$(/usr/libexec/PlistBuddy -c 'Print CFBundleExecutable' "$app/Info.plist")"
xcrun lipo -verify_arch arm64 "$app/$binary"
if codesign --display "$app" 2>/dev/null; then
    echo 'The application is signed, so the unsigned IPA was not packaged.' >&2
    exit 1
fi

mkdir -p "$(dirname -- "$output")" "$work/Payload"
ditto "$app" "$work/Payload/SeafilePro.app"
(cd "$work" && zip -q -yr app.ipa Payload)
unzip -tq "$work/app.ipa"
mv -- "$work/app.ipa" "$output"
printf '%s\n' "$output"
