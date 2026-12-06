#!/usr/bin/env bash
# build-cua-driver.sh — 按 scripts/cua-driver-ref.txt 钉死的 commit 编出 cua-driver，缓存到构建机的工具目录。
#
# 桌面操作 v1（任务 12-05-bcu-desktop-v1）：helper App 拉起嵌入模式的 cua-driver。Cua 只发 nightly，
# 所以固定 commit、从源码编，二进制缓存在 <工具目录>/cua-driver-<commit 前 12 位>/cua-driver，
# native:build 只拷贝。缓存已有就直接输出路径，不重编。升级 commit = 改 ref 文件，并重跑桌面 spike 套件。
#
# 只检出构建要的四处（spike 实测，少一处构建脚本就失败）：
#   libs/cua-driver、libs/cua/crates、libs/cua/skills、libs/images
# 只编 `-p cua-driver`：不含 cua-perception（AGPL 扩展），编进去的本地 crate 都是 MIT。
#
# 用法：scripts/native/build-cua-driver.sh        # 打印二进制路径
# 环境：AERORIC_TOOLS_DIR（默认 ~/aeroric-build/tools）
set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ref="$(tr -d '[:space:]' < "$script_dir/../cua-driver-ref.txt")"
tools="${AERORIC_TOOLS_DIR:-$HOME/aeroric-build/tools}"
out_dir="$tools/cua-driver-${ref:0:12}"
bin="$out_dir/cua-driver"

if [[ -x "$bin" ]]; then
  echo "$bin"
  exit 0
fi

src="$tools/cua-src"
mkdir -p "$tools"
if [[ ! -d "$src/.git" ]]; then
  git clone --filter=blob:none --no-checkout --quiet https://github.com/trycua/cua.git "$src" >&2
fi
git -C "$src" fetch --quiet origin "$ref" >&2 || true
git -C "$src" sparse-checkout set libs/cua-driver libs/cua/crates libs/cua/skills libs/images >&2
git -C "$src" checkout --quiet --force "$ref" >&2

echo "build-cua-driver: building $ref (first build takes ~20 min)" >&2
(cd "$src/libs/cua-driver/rust" && cargo build -p cua-driver --release >&2)

mkdir -p "$out_dir"
cp "$src/libs/cua-driver/rust/target/release/cua-driver" "$bin"
echo "$ref" > "$out_dir/REF"
echo "$bin"
