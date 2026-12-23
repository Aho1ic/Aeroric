#!/bin/bash
# 把吃 CPU、内存的构建和测试放到另一台 Mac 上跑（2026-11-20）。
# 在仓库所在的这台 Mac 上运行；远端只放同步过去的副本，不碰 git 历史，提交照旧在本机做。
#
#   scripts/native/remote.sh sync        同步仓库和 ../dbx 到远端
#   scripts/native/remote.sh run <命令>  同步后，在远端仓库根目录跑一条 shell 命令
#   scripts/native/remote.sh verify      同步后跑全量验证，打印摘要（日志留在远端 logs/）；
#                                        任何一步没过，最后一行写“没通过”，以 1 退出
#   scripts/native/remote.sh build       同步后远端 pnpm native:build，成功才把 .app 拷回本机，
#                                        用本机的 Apple Development 证书重签（没有就保留原签名）
#   scripts/native/remote.sh release <参数>  同步后，在远端跑 release.mjs（发布或 --rehearse 演练）；
#                                        产物留在远端的 .artifacts/native/dist/
#   scripts/native/remote.sh status      远端磁盘余量与各产物目录大小
#
# 远端由环境变量给出，不写进仓库：
#   AERORIC_REMOTE_HOST            必填，user@host；可以写多个、用逗号隔开（如局域网地址和
#                                  WireGuard 地址），按顺序用第一个连得上的
#   AERORIC_REMOTE_KEY             登录密钥，默认 ~/.ssh/id_ed25519_mini
#   AERORIC_REMOTE_DIR             远端目录（相对远端 home），默认 aeroric-build
#   AERORIC_REMOTE_RUST            远端用的 Rust 版本（rustup），默认取本机 cargo 的版本，
#                                  两边的 rustfmt 结果和编译警告才一致
#   AERORIC_REMOTE_MAX_TARGET_GB   远端 core/target 超过这么大就先 cargo clean，默认 60
#
# native:generate 钉死 XcodeGen 2.46.0：远端放一份在 <远端目录>/tools/xcodegen-2.46.0/
# （从本机 Homebrew 的 Cellar 原样拷过去），PATH 里排在最前。
#
# 远端磁盘有限：编译不留增量缓存（CARGO_INCREMENTAL=0），调试信息只留行号
# （line-tables-only），每次结束报告磁盘余量。只有 macOS 自带的 bash 3.2，别用 bash 4 语法。
set -euo pipefail

hosts="${AERORIC_REMOTE_HOST:?设置 AERORIC_REMOTE_HOST，例如 user@192.168.1.2,user@10.0.0.2}"
key="${AERORIC_REMOTE_KEY:-$HOME/.ssh/id_ed25519_mini}"
dir="${AERORIC_REMOTE_DIR:-aeroric-build}"
max_gb="${AERORIC_REMOTE_MAX_TARGET_GB:-60}"
repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
dbx="$(cd -- "$repo/../dbx" && pwd -P)"
rust="${AERORIC_REMOTE_RUST:-$(cargo --version | awk '{print $2}')}"
# 几个地址是同一台机器：主机密钥按一个别名记，换了地址照样核对，不会换个地址就信任
# 一把新密钥；第一次连接时记下（accept-new），之后密钥变了就拒绝。
ssh_opts="-i $key -o BatchMode=yes -o ConnectTimeout=10 -o HostKeyAlias=${AERORIC_REMOTE_HOST_KEY_ALIAS:-aeroric-remote} -o StrictHostKeyChecking=accept-new"
host=""
IFS=',' read -r -a candidates <<< "$hosts"
for candidate in "${candidates[@]}"; do
  candidate="$(echo "$candidate" | tr -d '[:space:]')"
  [ -n "$candidate" ] || continue
  # shellcheck disable=SC2086
  if ssh $ssh_opts -o ConnectTimeout=5 "$candidate" true 2>/dev/null; then
    host="$candidate"
    break
  fi
done
if [ -z "$host" ]; then
  echo "远端都连不上：${hosts}（在公司要先连上 WireGuard）" >&2
  exit 3
fi
[ "${#candidates[@]}" -gt 1 ] && echo "--- 远端：$host" >&2
app_rel=".artifacts/native/AeroricDerivedData/Build/Products/Debug/Aeroric.app"

remote() {
  # shellcheck disable=SC2086
  ssh $ssh_opts "$host" "$@"
}

sync() {
  remote "mkdir -p ~/$dir/Aeroric ~/$dir/dbx ~/$dir/logs"
  # git 忽略的都不传：产物、依赖缓存、生成的工程，以及 .claude/worktrees 这类本地目录
  # （有时几十 G）。--delete 不删被排除的路径，远端自己的产物留着。
  local ignored
  ignored="$(mktemp)"
  git -C "$repo" -c core.quotepath=off ls-files --others --ignored --exclude-standard --directory \
    | sed 's#^#/#' > "$ignored"
  # 上面的清单只列本机现有的被忽略路径。本机删掉了构建目录（2026-12-01 清理过
  # core/target），它就不在清单里，--delete 会去删远端那份，远端得从头编译。
  # 构建目录固定排除：排除的路径 --delete 不碰。
  rsync -a --delete -e "ssh $ssh_opts" --exclude-from="$ignored" --exclude '.DS_Store' \
    --exclude '/core/target/' --exclude '/.artifacts/' --exclude '.build/' --exclude 'node_modules/' \
    "$repo/" "$host:$dir/Aeroric/"
  # dbx 只要工作区（已打好补丁的那份），不要它的 git 与被忽略的产物。
  git -C "$dbx" -c core.quotepath=off ls-files --others --ignored --exclude-standard --directory \
    | sed 's#^#/#' > "$ignored"
  rsync -a --delete -e "ssh $ssh_opts" --exclude-from="$ignored" --exclude '/.git/' \
    --exclude '.DS_Store' "$dbx/" "$host:$dir/dbx/"
  rm -f "$ignored"
}

# 远端每条命令前的环境：rustup 的 cargo 优先，钉住 Rust 版本，压缩产物体积，
# 超过上限先清理；同一时间只跑一次。
prelude() {
  cat <<EOF
set -uo pipefail
export PATH="\$HOME/$dir/tools/xcodegen-2.46.0/bin:\$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:\$PATH"
export RUSTUP_TOOLCHAIN="$rust" CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=line-tables-only CARGO_PROFILE_TEST_DEBUG=line-tables-only
ulimit -n 10240
cd ~/$dir/Aeroric
if ! mkdir ~/$dir/.lock 2>/dev/null; then echo "远端正在跑另一次（~/$dir/.lock）"; exit 75; fi
# 测试在临时目录里留下的 aeroric-* 目录：结束时删掉这次运行期间新建的那些。
touch ~/$dir/.lock/started
trap 'find "\${TMPDIR:-/tmp}" -maxdepth 1 -name "aeroric-*" -newer ~/$dir/.lock/started -exec rm -rf {} + 2>/dev/null; rm -rf ~/$dir/.lock' EXIT
if [ -d core/target ]; then
  kb=\$(du -sk core/target | cut -f1)
  if [ "\$kb" -gt \$(( $max_gb * 1024 * 1024 )) ]; then
    echo "core/target 有 \$(( kb / 1024 / 1024 ))G，超过 ${max_gb}G，先清理"
    (cd core && cargo clean -q)
  fi
fi
EOF
}

report() {
  cat <<'EOF'
echo "--- 远端磁盘：$(df -h ~ | tail -1 | awk '{print "剩 " $4 "，已用 " $5}')（测试的临时目录在退出时清理）"
for d in core/target ../checks-target .artifacts macos/AeroricKit/.build "$(getconf DARWIN_USER_CACHE_DIR)aeroric-release"; do
  [ -d "$d" ] && echo "    $d $(du -sh "$d" | cut -f1)"
done
EOF
}

verify_script() {
  # GitHub 的 Checks（.github/workflows/checks.yml）跑的每一项这里都跑，推送前就能看到
  # 它会不会红（2026-12-22：以前没跑 Clippy，main 上的 Checks 连着红了几十次没人发现）。
  # Clippy 用 checks.yml 里钉的 Rust 版本：新版本的规则更多，用本机的版本看不全。
  #
  # 分两路并行：Rust 全量测试最慢，自己一路；其余的一路。每一步的退出码都记下，任何
  # 一步没过，verify 以 1 退出（2026-11-29：以前总是 0，Rust 测试挂了只能靠读计数发现）。
  # 两路是子进程，没过的步骤记在文件里。prelude 开了 pipefail，`| tail` 不会吞掉退出码。
  cat <<'EOF'
log=~/LOGDIR/verify-$(date +%Y%m%d-%H%M%S)
mkdir -p "$log"
: > "$log/bad"
step() { [ "$1" -eq 0 ] || printf ' %s' "$2" >> "$log/bad"; }
since() { echo "secs=$(( $(date +%s) - $1 ))"; }
ci_rust=$(sed -n 's/^ *toolchain: *//p' .github/workflows/checks.yml | head -1)
# 另放一处：和 1.93 的测试产物分开，同步时也不会被 --delete 删掉。
checks=~/LOGDIR/../checks-target

core_lane() {
  (cd core && cargo fmt --check >/dev/null 2>&1); r=$?; echo "fmt $r"; step $r fmt
  (cd core && cargo fmt --check 2>&1 | grep '^Diff in' | head -5)
  s=$(date +%s)
  (cd core && cargo test --workspace --no-fail-fast > "$log/ws.log" 2>&1); r=$?
  echo "ws rc=$r $(since $s)"; step $r ws
  awk '/test result:/ {p+=$4; f+=$6} END {print "passed", p, "failed", f}' "$log/ws.log"
  grep -E '^test .* FAILED|panicked' "$log/ws.log" | head -10
}

other_lane() {
  s=$(date +%s)
  found='^crates/[^ ]+: (warning|error)'
  if cargo "+$ci_rust" clippy --version >/dev/null 2>&1; then
    # 不带 -D warnings：带上它，第一个有问题的 crate 就停，后面的看不到。CI 里一条警告
    # 就算没过，这里同样算，只是一次全列出来。
    CARGO_TARGET_DIR="$checks/core" cargo "+$ci_rust" clippy --manifest-path core/Cargo.toml \
      --locked --all-targets --message-format short > "$log/clippy.log" 2>&1; r=$?
    if grep -qE "$found" "$log/clippy.log"; then r=1; fi
  else
    echo "远端没有 Rust $ci_rust 的 clippy（checks.yml 用的版本）" | tee "$log/clippy.log"; r=1
  fi
  echo "clippy rc=$r rust=$ci_rust $(since $s)"; step $r clippy
  grep -E "$found" "$log/clippy.log" | sort -u | head -30
  for crate in remote-protocol remote-push remote-relay; do
    { cargo fmt --manifest-path "$crate/Cargo.toml" -- --check \
      && CARGO_TARGET_DIR="$checks/remote" cargo "+$ci_rust" clippy --manifest-path "$crate/Cargo.toml" \
        --locked --all-targets -- -D warnings \
      && CARGO_TARGET_DIR="$checks/remote" cargo test --manifest-path "$crate/Cargo.toml" \
        --locked --all-targets; } > "$log/$crate.log" 2>&1; r=$?
    echo "$crate rc=$r"; step $r "$crate"
  done
  swift test --package-path ios/AeroricCompanionKit > "$log/ios.log" 2>&1; r=$?
  echo "ios rc=$r"; step $r ios
  s=$(date +%s)
  swift test --package-path macos/AeroricKit > "$log/swift.log" 2>&1; r=$?
  echo "swift rc=$r $(since $s)"; step $r swift
  grep -E "Test Suite 'Aeroric[A-Za-z]+\.xctest' (passed|failed)" "$log/swift.log"
  pnpm native:build > "$log/build.log" 2>&1; r=$?; echo "build rc=$r"; step $r build
  tail -1 "$log/build.log"
}

core_lane > "$log/core-lane.out" 2>&1 &
other_lane > "$log/other-lane.out" 2>&1 &
wait
cat "$log/core-lane.out" "$log/other-lane.out"
node scripts/native/contracts.mjs --check 2>&1 | tail -1; step $? contracts
node scripts/native/digest.mjs --check 2>&1 | tail -1; step $? digest
pnpm -s verify-notes 2>&1 | tail -2; step $? notes
pnpm -s verify-docs 2>&1 | tail -1; step $? docs
node --test scripts/native/verify-docs.test.mjs > "$log/docs-test.log" 2>&1; r=$?; echo "docs-test rc=$r"; step $r docs-test
node --test scripts/native/resign-app.test.mjs > "$log/resign-test.log" 2>&1; r=$?; echo "resign-test rc=$r"; step $r resign-test
node --test scripts/native/{bundle,notices,release}.test.mjs > "$log/release-test.log" 2>&1; r=$?; echo "release-test rc=$r"; step $r release-test
echo "日志：$log"
bad=$(cat "$log/bad")
EOF
}

# verify 的结论放在磁盘报告之后，最后一行就是结论。
verify_verdict() {
  cat <<'EOF'
if [ -n "$bad" ]; then echo "--- 没通过：${bad# }"; exit 1; fi
echo "--- 全部通过"
EOF
}

cmd="${1:-}"
[ $# -gt 0 ] && shift
case "$cmd" in
  sync)
    sync
    ;;
  run)
    [ $# -gt 0 ] || { echo "用法：remote.sh run <命令>" >&2; exit 2; }
    sync
    { prelude; printf '%s\n' "$*"; echo 'rc=$?'; report; echo 'exit $rc'; } | remote bash -s
    ;;
  verify)
    sync
    { prelude; verify_script | sed "s#LOGDIR#$dir/logs#g"; report; verify_verdict; } | remote bash -s
    ;;
  build)
    sync
    { prelude; echo 'pnpm native:build; rc=$?'; report; echo 'exit $rc'; } | remote bash -s
    # 只有远端打包成功才拷回来。先拷到暂存目录，在副本上重签、校验，都过了才整个换上去：
    # 中途断了、签名没成，正在用的那份一点没动。远端原样的那份留着，下次只传有变化的。
    incoming="$repo/.artifacts/native/incoming"
    mkdir -p "$incoming/remote" "$repo/$(dirname "$app_rel")"
    rsync -az --delete -e "ssh $ssh_opts" "$host:$dir/Aeroric/$app_rel/" "$incoming/remote/Aeroric.app/"
    rm -rf "$incoming/signed" "$incoming/previous"
    mkdir -p "$incoming/signed" "$incoming/previous"
    cp -Rc "$incoming/remote/Aeroric.app" "$incoming/signed/"
    if ! { /bin/bash "$repo/scripts/native/resign-app.sh" "$incoming/signed/Aeroric.app" \
      && bash "$repo/scripts/native/verify-bundle.sh" "$incoming/signed/Aeroric.app"; }; then
      echo "没有换上新包，本机的 $app_rel 没有动" >&2
      exit 1
    fi
    if [ -d "$repo/$app_rel" ]; then mv "$repo/$app_rel" "$incoming/previous/"; fi
    mv "$incoming/signed/Aeroric.app" "$repo/$app_rel"
    rm -rf "$incoming/signed" "$incoming/previous"
    echo "已拷回 $repo/$app_rel"
    ;;
  release)
    # 远端的 dbx 没有 git（同步时不带），提交、构建号、dbx 的版本在本机核对好，
    # 写成一个小文件带过去；和同步的是同一刻的代码。
    facts="$(mktemp)"
    node "$repo/scripts/native/release.mjs" --write-facts "$facts"
    sync
    rsync -a -e "ssh $ssh_opts" "$facts" "$host:$dir/release-facts.json"
    rm -f "$facts"
    # 本机设的发布变量带过去：都是名字和路径，不是密钥。
    forward=""
    for name in AERORIC_RELEASE_IDENTITY AERORIC_RELEASE_TEAM_ID AERORIC_RELEASE_KEYCHAIN AERORIC_NOTARY_PROFILE AERORIC_NOTARY_KEYCHAIN; do
      [ -n "${!name:-}" ] && forward="$forward export $name=$(printf %q "${!name}");"
    done
    { prelude; echo "$forward"; echo "node scripts/native/release.mjs --facts ~/$dir/release-facts.json $*; rc=\$?"; report; echo 'exit $rc'; } | remote bash -s
    ;;
  status)
    { echo "cd ~/$dir/Aeroric 2>/dev/null || exit 0"; report; } | remote bash -s
    ;;
  *)
    sed -n '2,22p' "$0" >&2
    exit 2
    ;;
esac
