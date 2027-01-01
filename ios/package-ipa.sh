#!/bin/sh
# Builds "build/Denon.ipa" for SideStore, which signs it with your Apple ID.
set -e
cd "$(dirname "$0")/.."
xcodebuild -quiet -project ios/Denon.xcodeproj -scheme Denon -configuration Release \
    -destination 'generic/platform=iOS' -derivedDataPath build/ios CODE_SIGNING_ALLOWED=NO build
rm -rf build/ipa build/Denon.ipa
mkdir -p build/ipa/Payload
cp -R build/ios/Build/Products/Release-iphoneos/Denon.app build/ipa/Payload/
(cd build/ipa && zip -qry ../Denon.ipa Payload)
rm -rf build/ipa
echo "Built build/Denon.ipa"
