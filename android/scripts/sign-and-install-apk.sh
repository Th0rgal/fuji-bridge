#!/usr/bin/env bash
set -euo pipefail

# Build release APK, sign it with your local Android keystore, and optionally install via adb.
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT_DIR/android"

./gradlew assembleRelease

APK_IN="app/build/outputs/apk/release/app-release-unsigned.apk"
APK_OUT="app/build/outputs/apk/release/fuji-bridge-v2-arm64.apk"

if [[ -n "${FUJI_ANDROID_KEYSTORE:-}" ]]; then
  apksigner sign \
    --ks "$FUJI_ANDROID_KEYSTORE" \
    --ks-key-alias "${FUJI_ANDROID_KEY_ALIAS:-fuji-bridge}" \
    --out "$APK_OUT" \
    "$APK_IN"
  echo "Signed APK: $APK_OUT"
else
  echo "Built unsigned APK: $APK_IN (set FUJI_ANDROID_KEYSTORE to sign)"
fi

if [[ "${1:-}" == "--install" ]]; then
  adb install -r "${APK_OUT:-$APK_IN}"
fi
