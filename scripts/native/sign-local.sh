#!/usr/bin/env bash
# sign-local.sh — account-free signing of a built .app bundle (P4-01).
#
# Order matters: sign helpers first, then the outer bundle, so each signature
# is computed over already-signed contents (inside-out). Nested frameworks or
# XPC services would go between these two steps; today the bundle has none.
#
# Identity: AERORIC_SIGN_IDENTITY when set (a code-signing certificate in the
# login keychain); else the build machine's "Aeroric Local Signing" from
# scripts/native/make-signing-cert.sh, when it exists; else ad-hoc ("-").
# An ad-hoc signature changes with every build, so macOS asks again after a
# rebuild for App Management, when the host replaces its helper copy; a stable
# certificate makes that grant stick. The keychain is stricter: it knows a
# self-signed program by the hash of one build, so it asks after each build
# whatever is chosen here, until resign-app.sh signs the copied app with an
# Apple-issued certificate on the Mac that runs it.
#
# Usage: sign-local.sh <path-to-.app>
set -euo pipefail
shopt -s nullglob

if [[ $# -ne 1 || ! -d "$1" ]]; then
  echo "usage: $0 <path-to-.app>" >&2
  exit 2
fi

APP="$1"
CONTENTS="$APP/Contents"
EXECUTABLE="$(plutil -extract CFBundleExecutable raw "$CONTENTS/Info.plist")"

# The build machine's long-lived self-signed certificate, in its own keychain
# file (scripts/native/make-signing-cert.sh).
COMPUTER_IDENTITY="${AERORIC_COMPUTER_SIGN_IDENTITY:-Aeroric Local Signing}"
COMPUTER_KEYCHAIN="${AERORIC_COMPUTER_SIGN_KEYCHAIN:-$HOME/aeroric-build/signing/aeroric-local.keychain-db}"
have_local_cert() {
  [[ -f "$COMPUTER_KEYCHAIN" ]] \
    && security find-identity -p codesigning "$COMPUTER_KEYCHAIN" | grep -Fq "\"$COMPUTER_IDENTITY\""
}
unlock_local_keychain() {
  local pass_file
  pass_file="$(dirname "$COMPUTER_KEYCHAIN")/keychain.pass"
  [[ -f "$pass_file" ]] && security unlock-keychain -p "$(cat "$pass_file")" "$COMPUTER_KEYCHAIN"
  return 0
}

IDENTITY="-"
SIGN_KEYCHAIN_ARGS=()
if [[ -n "${AERORIC_SIGN_IDENTITY:-}" ]]; then
  if security find-identity -p codesigning | grep -Fq "\"$AERORIC_SIGN_IDENTITY\""; then
    IDENTITY="$AERORIC_SIGN_IDENTITY"
  else
    echo "sign-local: no code-signing identity named \"$AERORIC_SIGN_IDENTITY\"; signing ad-hoc" >&2
  fi
elif have_local_cert; then
  # 2026-12-12 (user): with an ad-hoc signature every build is a new app to
  # macOS, so "允许 Aeroric 修改 Mac 上的 App" (App Management: the host
  # replaces its helper copy under <data>/computer) was asked again after each
  # build. The build machine's long-lived certificate makes the app the same
  # app across builds.
  unlock_local_keychain
  IDENTITY="$COMPUTER_IDENTITY"
  SIGN_KEYCHAIN_ARGS=(--keychain "$COMPUTER_KEYCHAIN")
fi
echo "sign-local: identity ${IDENTITY/#-/ad-hoc}"

# Sign, then check the signature; one retry. On 2026-11-18 codesign twice left
# a broken helper signature (once it died with SIGBUS, exit 138) and the cause
# did not reproduce; a second attempt costs seconds, a broken bundle costs a
# host that the system kills at launch.
sign() {
  local target="$1" attempt
  for attempt in 1 2; do
    if codesign --force ${SIGN_KEYCHAIN_ARGS[@]+"${SIGN_KEYCHAIN_ARGS[@]}"} --sign "$IDENTITY" "$target" \
      && codesign --verify --strict "$target"; then
      return 0
    fi
    echo "sign-local: signing $(basename "$target") failed (attempt $attempt)" >&2
    sleep 1
  done
  return 1
}

# 桌面操作 v1：Contents/Helpers/ 里的 helper App 先签（由内到外），用构建机上的固定证书：
# macOS 的辅助功能、屏幕录制授权认“bundle id + 证书”，ad-hoc 签名每次构建都会让授权失效。
# 证书在专用钥匙串文件里（scripts/native/make-signing-cert.sh 建的），不碰登录钥匙串。
for nested in "$CONTENTS/Helpers/"*.app; do
  nested_identity="-"
  keychain_args=()
  if have_local_cert; then
    unlock_local_keychain
    nested_identity="$COMPUTER_IDENTITY"
    keychain_args=(--keychain "$COMPUTER_KEYCHAIN")
  else
    echo "sign-local: WARNING no \"$COMPUTER_IDENTITY\" in $COMPUTER_KEYCHAIN; signing $(basename "$nested") ad-hoc —" \
      "its Accessibility / Screen Recording grants will not survive the next build" >&2
  fi
  nested_exe="$(plutil -extract CFBundleExecutable raw "$nested/Contents/Info.plist")"
  for inner in "$nested/Contents/MacOS/"*; do
    [[ "$(basename "$inner")" == "$nested_exe" ]] && continue
    echo "sign-local: nested helper $(basename "$nested")/$(basename "$inner") (${nested_identity/#-/ad-hoc})"
    codesign --force --timestamp=none ${keychain_args[@]+"${keychain_args[@]}"} --sign "$nested_identity" "$inner"
  done
  echo "sign-local: nested app $(basename "$nested") (${nested_identity/#-/ad-hoc})"
  codesign --force --timestamp=none ${keychain_args[@]+"${keychain_args[@]}"} --sign "$nested_identity" "$nested"
  codesign --verify --strict "$nested"
done

for helper in "$CONTENTS/MacOS/"*; do
  # Skip the main executable; it is re-signed by the bundle signature below.
  if [[ "$(basename "$helper")" == "$EXECUTABLE" ]]; then
    continue
  fi
  echo "sign-local: helper $(basename "$helper")"
  sign "$helper"
done

echo "sign-local: bundle $(basename "$APP")"
sign "$APP"
