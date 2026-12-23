#!/usr/bin/env bash
# verify-bundle.sh — post-signature integrity gate (P4-01 Action 7).
#
# Fails non-zero unless the outer bundle verifies strictly and every helper
# inside Contents/MacOS has a valid signature. Says, without failing, whether
# macOS will ask for its grants and for the keychain again after the next build.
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

# 2026-12-12：外层 App 用固定证书签，“App 管理”这类授权才不会每次构建都失效。
outer="$(codesign -dr - "$APP" 2>&1 | grep designated || true)"
if [[ "$outer" == *"certificate leaf"* ]]; then
  echo "verify-bundle: $(basename "$APP") signed with a fixed certificate"
else
  echo "verify-bundle: WARNING $(basename "$APP") is ad-hoc — macOS will ask for its grants again after each build" >&2
fi

# 2026-12-22：钥匙串按 securityd 的规则认程序：Apple 签发的开发证书或 Developer ID 记团队，
# 换了构建还认；其他签名记这一次构建的哈希。构建机上总是后一种，拷回来由 resign-app.sh 重签。
cli="$CONTENTS/MacOS/aeroric-cli"
wwdr='certificate 1[field.1.2.840.113635.100.6.2.1] exists and certificate leaf[field.1.2.840.113635.100.6.1.12] exists'
devid='certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists'
if [[ -f "$cli" ]] && codesign --verify "-R=anchor apple generic and (($wwdr) or ($devid))" "$cli" 2>/dev/null; then
  echo "verify-bundle: aeroric-cli is known to the keychain by its team — 始终允许 survives rebuilds"
else
  echo "verify-bundle: aeroric-cli is known to the keychain by this build only — it will ask again after a rebuild"
fi

echo "verify-bundle: intact — $(basename "$APP") and all helpers signed"
