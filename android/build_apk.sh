#!/usr/bin/env bash
# ---------------------------------------------------------------------------
#  Build the KAVACH C2 console for Android and publish it to dist/kavach-c2.apk.
#  The backend serves that file on http://<laptop-ip>:7600 for phones/tablets.
#
#  Usage:   android/build_apk.sh                      # arm64 phones/tablets (default)
#           android/build_apk.sh x86_64-linux-android # Android emulator on a PC
#
#  Needs:   Android SDK + NDK (default ~/Android/Sdk), JDK 17+ (Gradle 9 / AGP 8),
#           rustup target add aarch64-linux-android, dioxus-cli (dx) 0.7.x
# ---------------------------------------------------------------------------
set -euo pipefail
cd "$(dirname "$0")/.."

TARGET="${1:-aarch64-linux-android}"
LABEL="KAVACH C2"                     # launcher name shown under the app icon

: "${ANDROID_HOME:=$HOME/Android/Sdk}"
: "${ANDROID_NDK_HOME:=$(ls -d "$ANDROID_HOME"/ndk/* 2>/dev/null | sort -V | tail -1)}"
export ANDROID_HOME ANDROID_SDK_ROOT="$ANDROID_HOME" ANDROID_NDK_HOME NDK_HOME="$ANDROID_NDK_HOME"

jdk_ok() { [ -x "$1/bin/java" ] && "$1/bin/java" -version 2>&1 | grep -qE 'version "(1[7-9]|[2-9][0-9])'; }
if [ -z "${JAVA_HOME:-}" ] || ! jdk_ok "$JAVA_HOME"; then
  JAVA_HOME=""
  for j in /usr/lib/jvm/java-21-openjdk-amd64 /usr/lib/jvm/java-17-openjdk-amd64 "$HOME"/.jdks/*; do
    if jdk_ok "$j"; then JAVA_HOME="$j"; break; fi
  done
fi
if [ -z "$JAVA_HOME" ]; then
  echo "ERROR: JDK 17+ is required. Install it (sudo apt install openjdk-17-jdk) or set JAVA_HOME." >&2
  exit 1
fi
export JAVA_HOME PATH="$JAVA_HOME/bin:$PATH"
echo "JDK: $JAVA_HOME   NDK: $ANDROID_NDK_HOME   target: $TARGET"

APP=target/dx/ugv_c2/release/android/app

# 0) dx reuses the Gradle project: drop native libs of earlier builds, otherwise a stale library
#    for another ABI would be packaged into this APK.
rm -rf "$APP/app/src/main/jniLibs"

# 1) Rust (release-optimised) + Gradle project generation + first APK
dx build --android --release --target "$TARGET" --no-default-features --features mobile

# 2) Launcher label: dx derives it from the crate name ("UgvC2") - set a proper one and re-package.
sed -i "s|<string name=\"app_name\">[^<]*</string>|<string name=\"app_name\">$LABEL</string>|" \
  "$APP/app/src/main/res/values/strings.xml"
(cd "$APP" && ./gradlew -q assembleDebug)

# 3) Publish
mkdir -p dist
OUT=dist/kavach-c2.apk
[ "$TARGET" = "aarch64-linux-android" ] || OUT="dist/kavach-c2-${TARGET%%-*}.apk"
cp "$APP/app/build/outputs/apk/debug/app-debug.apk" "$OUT"
# version info for the download page (http://<laptop-ip>:7600)
{
  echo "version=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)"
  echo "built=$(date '+%d %b %Y %H:%M %Z')"
  echo "abi=${TARGET%%-*}"
} > "$OUT.txt"
echo
echo "APK ready: $OUT ($(du -h "$OUT" | cut -f1))"
sha256sum "$OUT"
echo "Phones/tablets on this network can download it from http://<laptop-ip>:7600 (backend running)."
