#!/usr/bin/env bash
set -euo pipefail

sdk="${ANDROID_HOME:-/opt/android-sdk}"
cmdline_revision="${ANDROID_CMDLINE_TOOLS_REVISION:-11076708}"
sdkmanager="$sdk/cmdline-tools/latest/bin/sdkmanager"

if [ ! -x "$sdkmanager" ]; then
  sudo mkdir -p "$sdk"
  sudo chown -R "$(id -u):$(id -g)" "$sdk"
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  curl -fsSL -o "$tmp/cmdline-tools.zip" \
    "https://dl.google.com/android/repository/commandlinetools-linux-${cmdline_revision}_latest.zip"
  unzip -q "$tmp/cmdline-tools.zip" -d "$tmp"
  mkdir -p "$sdk/cmdline-tools/latest"
  cp -a "$tmp/cmdline-tools/." "$sdk/cmdline-tools/latest/"
  sdkmanager="$sdk/cmdline-tools/latest/bin/sdkmanager"
fi

yes | "$sdkmanager" --sdk_root="$sdk" --licenses >/dev/null || true
"$sdkmanager" --sdk_root="$sdk" \
  "platforms;android-36" \
  "build-tools;36.0.0" \
  "ndk;29.0.14206865" \
  "platform-tools"
