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
#       scripts/native/build-cua-driver.sh --dist # 给公开分发的包用，由 release.mjs 调用：它用环境变量
#                                                 # 给出路径改写、最低系统版本和编译目录；另存一份缓存，
#                                                 # 许可文本放在二进制旁边
# 环境：AERORIC_TOOLS_DIR（默认 ~/aeroric-build/tools）
set -euo pipefail

suffix=""
if [[ "${1:-}" == "--dist" ]]; then
  suffix="-dist"
  : "${MACOSX_DEPLOYMENT_TARGET:?--dist 由 release.mjs 调用}" "${CARGO_TARGET_DIR:?--dist 由 release.mjs 调用}"
fi

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ref="$(tr -d '[:space:]' < "$script_dir/../cua-driver-ref.txt")"
tools="${AERORIC_TOOLS_DIR:-$HOME/aeroric-build/tools}"
out_dir="$tools/cua-driver-${ref:0:12}$suffix"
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
rust="$src/libs/cua-driver/rust"
# Cua 在 rust-toolchain.toml 里钉了自己的 Rust；remote.sh 给 Aeroric 钉的版本会盖过它，太旧编不过。
unset RUSTUP_TOOLCHAIN
(cd "$rust" && cargo build -p cua-driver --release >&2)

mkdir -p "$out_dir"
if [[ -n "$suffix" ]]; then
  # 二进制最后放：它在，就说明旁边的许可文本和依赖清单也齐了。
  cp "$src/LICENSE.md" "$rust/THIRD_PARTY_NOTICES.md" "$out_dir/"
  (cd "$rust" && cargo metadata --locked --format-version 1 --filter-platform aarch64-apple-darwin) > "$out_dir/metadata.json"
fi
echo "$ref" > "$out_dir/REF"
cp "${CARGO_TARGET_DIR:-$rust/target}/release/cua-driver" "$bin"
echo "$bin"
