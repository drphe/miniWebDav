#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
command -v xcodebuild >/dev/null || { echo 'Build requires macOS with Xcode and the iOS SDK.' >&2; exit 1; }

output="$PWD/build/TranferIt-unsigned.ipa"
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT

xcodebuild -project ios/TranferIt.xcodeproj -scheme TranferIt \
  -configuration Release -sdk iphoneos -destination 'generic/platform=iOS' \
  -derivedDataPath "$work/DerivedData" \
  CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO CODE_SIGN_IDENTITY= DEVELOPMENT_TEAM= \
  build

app="$work/DerivedData/Build/Products/Release-iphoneos/TranferIt.app"
test -f "$app/Info.plist"
binary="$(/usr/libexec/PlistBuddy -c 'Print CFBundleExecutable' "$app/Info.plist")"
xcrun lipo "$app/$binary" -verify_arch arm64
if codesign --display "$app/$binary" 2>/dev/null; then
    codesign --remove-signature "$app/$binary"
fi
if codesign --display "$app" 2>/dev/null || [[ -e "$app/embedded.mobileprovision" ]]; then
    echo 'Signing data remains in the app.' >&2
    exit 1
fi

mkdir -p "$(dirname -- "$output")" "$work/Payload"
ditto "$app" "$work/Payload/TranferIt.app"
(cd "$work" && zip -q -yr app.ipa Payload)
unzip -tq "$work/app.ipa"
mv -- "$work/app.ipa" "$output"
printf '%s\n' "$output"
