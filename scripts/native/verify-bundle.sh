#!/usr/bin/env bash
# verify-bundle.sh — post-signature integrity gate (P4-01 Action 7).
#
# Fails non-zero unless the outer bundle verifies strictly and every helper
# inside Contents/MacOS has a valid ad-hoc signature.
#
# Usage: verify-bundle.sh <path-to-.app>
set -euo pipefail
shopt -s nullglob

if [[ $# -ne 1 || ! -d "$1" ]]; then
  echo "usage: $0 <path-to-.app>" >&2
  exit 2
fi

APP="$1"
CONTENTS="$APP/Contents"
EXECUTABLE="$(plutil -extract CFBundleExecutable raw "$CONTENTS/Info.plist")"

codesign --verify --strict --verbose=2 "$APP"
codesign --display "$APP" > /dev/null

for helper in "$CONTENTS/MacOS/"*; do
  [[ "$(basename "$helper")" == "$EXECUTABLE" ]] && continue
  codesign --verify --strict "$helper"
done

# 桌面操作 v1：helper App 要能通过校验；ad-hoc 签名只警告（授权在下次构建后会失效）。
for nested in "$CONTENTS/Helpers/"*.app; do
  codesign --verify --strict "$nested"
  requirement="$(codesign -dr - "$nested" 2>&1 | grep designated || true)"
  if [[ "$requirement" == *"certificate leaf"* ]]; then
    echo "verify-bundle: $(basename "$nested") signed with a fixed certificate"
  else
    echo "verify-bundle: WARNING $(basename "$nested") is ad-hoc ($requirement)" >&2
  fi
  [[ -x "$nested/Contents/MacOS/cua-driver" ]] || echo "verify-bundle: WARNING $(basename "$nested") has no cua-driver" >&2
done

echo "verify-bundle: intact — $(basename "$APP") and all helpers signed"
