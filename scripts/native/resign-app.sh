#!/bin/bash
# resign-app.sh：用这台 Mac 上的 Apple Development 证书重签拷回来的 Aeroric.app，
# 钥匙串的“始终允许”才能跨构建保留（2026-12-22）。
#
# 系统按“分区”认谁能读钥匙串里的一条：Apple 签发的证书记的是团队（teamid），换了构建还是
# 同一个；自签和 ad-hoc 记的是这一次构建的哈希，每次构建都算一个新程序，要重新问一次。
#
# 只签两处，由内到外：Contents/MacOS 里主程序以外的（aeroric-cli），再签外层 App。
# Contents/Helpers 不碰：桌面操作 helper 的辅助功能、屏幕录制授权认构建机那张证书。
# aeroric-cli 带 hardened runtime：授权跟着团队走以后，不能让别的进程往它里面注入代码
# 去读凭据。它只链接系统库，用不到任何例外权限。
#
#   resign-app.sh <Aeroric.app>    直接改这个 App；别拿正在运行的那份来签（remote.sh build
#                                  在暂存目录里签好再换上去）
#
#   AERORIC_RESIGN_IDENTITY   证书名或 SHA-1；"-" 表示不重签。默认取唯一的 Apple Development
#   AERORIC_RESIGN_WAIT       一次 codesign 最多等多少秒，默认 180（第一次可能弹窗要用密钥）
#
# 退出码：0 签好了，或没有证书、照旧用构建机的签名；1 没签成；2 用法不对。
# 不打印证书名（里面有邮箱和团队）。只用 macOS 自带的 bash 3.2 的语法。
set -euo pipefail
shopt -s nullglob

if [ $# -ne 1 ] || [ ! -d "$1/Contents/MacOS" ]; then
  echo "用法：$0 <Aeroric.app>" >&2
  exit 2
fi
app="$1"
wanted="${AERORIC_RESIGN_IDENTITY:-}"
limit="${AERORIC_RESIGN_WAIT:-180}"

if [ "$wanted" = "-" ]; then
  echo "resign-app: 按 AERORIC_RESIGN_IDENTITY=- 不重签，保留构建机的签名；钥匙串会再问一次"
  exit 0
fi

# 每行“SHA-1 证书名”；-v 只列有效的，过期的不在里面。
identities="$(security find-identity -v -p codesigning | sed -nE 's/^ *[0-9]+\) ([0-9A-F]{40}) "(.*)".*$/\1 \2/p')"
if [ -n "$wanted" ]; then
  found="$(printf '%s\n' "$identities" | awk -v w="$wanted" '{h=$1; n=substr($0, 42)} toupper(w)==h || w==n')"
  if [ -z "$found" ]; then
    echo "resign-app: 钥匙串里没有 AERORIC_RESIGN_IDENTITY 指定的有效证书，没有签" >&2
    exit 1
  fi
else
  found="$(printf '%s\n' "$identities" | awk 'index(substr($0, 42), "Apple Development: ") == 1')"
  if [ -z "$found" ]; then
    echo "resign-app: 这台 Mac 上没有有效的 Apple Development 证书，保留构建机的签名；钥匙串会再问一次"
    exit 0
  fi
fi
# 同名的多张是续期留下的，要求里写的是名字，用哪张都一样；名字不同就得由人来选。
if [ "$(printf '%s\n' "$found" | cut -c42- | sort -u | wc -l)" -gt 1 ]; then
  echo "resign-app: 有不止一张 Apple Development 证书，用 AERORIC_RESIGN_IDENTITY 指定一张（名字或 SHA-1）" >&2
  exit 1
fi
identity="$(printf '%s\n' "$found" | head -1 | cut -d' ' -f1)"

# macOS 没有 timeout 命令。没人点密钥弹窗时，codesign 会一直等下去。
limited() {
  local pid watcher rc=0
  "$@" &
  pid=$!
  # 收到 TERM 时把自己的 sleep 一起带走，不留在后台。
  ( trap 'kill "$nap" 2>/dev/null; exit' TERM
    sleep "$limit" & nap=$!
    wait "$nap" && kill "$pid" 2>/dev/null ) >/dev/null 2>&1 &
  watcher=$!
  wait "$pid" || rc=$?
  kill "$watcher" 2>/dev/null || true
  wait "$watcher" 2>/dev/null || true
  return $rc
}

# 签完马上校验，不行再来一次（2026-11-18：codesign 偶尔留下坏的签名）。
sign() {
  local target="$1" attempt
  shift
  for attempt in 1 2; do
    if limited codesign --force --sign "$identity" --timestamp=none \
        --preserve-metadata=entitlements ${1+"$@"} "$target" \
      && codesign --verify --strict "$target"; then
      return 0
    fi
    echo "resign-app: $(basename "$target") 第 $attempt 次没签成" >&2
  done
  echo "resign-app: 没签成。第一次用这张证书时系统会问 codesign 能不能用密钥，输入登录密码并点“始终允许”；经 ssh 运行弹不出这个窗" >&2
  return 1
}

echo "resign-app: 用本机的 Apple Development 证书重签（第一次可能弹窗要用密钥，点“始终允许”）"
main="$(plutil -extract CFBundleExecutable raw "$app/Contents/Info.plist")"
for tool in "$app/Contents/MacOS/"*; do
  [ "$(basename "$tool")" = "$main" ] && continue
  # 标识写死成程序名：钥匙串也认它。ad-hoc 签过的可执行文件，标识后面带一串每次
  # 都不同的哈希，沿用下来就又成了新程序。外层 App 的标识从 Info.plist 来。
  sign "$tool" --options runtime --identifier "$(basename "$tool")"
done
sign "$app"
echo "resign-app: 签好了 $(basename "$app")，Contents/Helpers 没有动"
