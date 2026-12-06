#!/usr/bin/env bash
# make-signing-cert.sh — 在构建机上建一张长期的自签代码签名证书，放进专用钥匙串文件。
#
# 桌面操作 v1：macOS 的辅助功能、屏幕录制授权认的是“bundle id + 签名证书”。helper App
# “Aeroric Computer Use” 用这张证书签，主 App 重建、helper 重建都不会让授权失效（桌面 spike 实测）。
# 证书只在构建机上：换构建机要把 <签名目录> 整个拷过去，否则用户要重新打开授权。
#
# 不碰登录钥匙串（ssh 里用登录钥匙串签名要 owner 解锁）：证书在 <签名目录>/aeroric-local.keychain-db，
# 钥匙串密码随机生成，存在同目录的 keychain.pass（权限 600）。已存在就什么都不做。
#
# 用法：scripts/native/make-signing-cert.sh
# 环境：AERORIC_SIGNING_DIR（默认 ~/aeroric-build/signing）
set -euo pipefail

dir="${AERORIC_SIGNING_DIR:-$HOME/aeroric-build/signing}"
name="Aeroric Local Signing"
kc="$dir/aeroric-local.keychain-db"
mkdir -p "$dir"
chmod 700 "$dir"
cd "$dir"

if [[ -f "$kc" ]] && security find-identity -p codesigning "$kc" | grep -Fq "\"$name\""; then
  echo "make-signing-cert: \"$name\" already in $kc"
  exit 0
fi

[[ -f keychain.pass ]] || { openssl rand -hex 24 > keychain.pass; chmod 600 keychain.pass; }
pass="$(cat keychain.pass)"

cat > cert.cnf <<'CNF'
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = Aeroric Local Signing
[ext]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
CNF
openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -config cert.cnf -keyout key.pem -out cert.pem 2>/dev/null
chmod 600 key.pem
openssl pkcs12 -export -legacy -inkey key.pem -in cert.pem -name "$name" -passout pass:"$pass" -out cert.p12 2>/dev/null \
  || openssl pkcs12 -export -inkey key.pem -in cert.pem -name "$name" -passout pass:"$pass" -out cert.p12
chmod 600 cert.p12

[[ -f "$kc" ]] || security create-keychain -p "$pass" "$kc"
security set-keychain-settings "$kc"
security unlock-keychain -p "$pass" "$kc"
security import cert.p12 -k "$kc" -P "$pass" -T /usr/bin/codesign >/dev/null
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$pass" "$kc" >/dev/null
echo "make-signing-cert: created \"$name\" in $kc"
security find-identity -p codesigning "$kc" | grep -F "$name"
