#!/bin/sh
# Called by Xcode: builds the Rust code for the iPhone or the simulator.
set -e
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
case "$PLATFORM_NAME" in
    iphonesimulator) target=aarch64-apple-ios-sim ;;
    *) target=aarch64-apple-ios ;;
esac
command -v cargo >/dev/null || { echo "error: install Rust from https://rustup.rs"; exit 1; }
if command -v rustup >/dev/null; then rustup target add "$target" 2>/dev/null; fi
# Xcode's SDKROOT points to iOS, but build scripts run on the Mac.
env -u SDKROOT IPHONEOS_DEPLOYMENT_TARGET=17.0 cargo build --release -p denon-ios --target "$target"
