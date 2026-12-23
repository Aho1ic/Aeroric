# Agent Note: 全量测试和打包放到另一台 Mac 上跑

Status: implemented

## Problem

用户反映：每次打包、跑全量测试时，开发用的 MacBook 都会非常卡。

2026-11-20 的几次全量验证（`cargo test --workspace`、`swift test`、`pnpm native:build`）都在这台 MacBook 上跑：

- H2 第一步那次跑了 79 分钟，15 分钟负载平均值约 55；
- 两次都有测试在高负载下等 5 秒超时，单独重跑才通过。

用户有一台闲置的 Mac mini（M4、10 核、24 GB 内存），磁盘剩 120 GB 左右，希望把这类工作挪过去。

动手前核对的事实：

- **网络路径。** 虚拟机发往 Mac mini 的 SSH 连接被断开，读不到对方的版本行。MacBook 直连 Mac mini 正常。MacBook 上开着 Clash Verge 和 Tailscale，虚拟机的流量经 MacBook 转发。所以由 MacBook 连 Mac mini；登录密钥由用户自己装在 MacBook 上（`~/.ssh/id_ed25519_mini`），不经手密码。
- **Rust 版本。** MacBook 上实际用的是 Homebrew 的 Rust 1.93.0（PATH 里 `/opt/homebrew/bin` 在前），Mac mini 是 rustup 的 1.96.1。两边版本不同，`rustfmt` 和编译警告都可能对不上。
- **XcodeGen。** `native:generate` 钉死 2.46.0。MacBook 上是 Homebrew 的 2.46.0，Homebrew 现在只给 2.48.0。
- **签名。** MacBook 上的打包是临时签名（ad-hoc），没有设 `AERORIC_SIGN_IDENTITY`。Mac mini 上没有签名证书，但临时签名不需要证书。
- **体积。** 本机仓库里，git 忽略的目录很大：
  - `core/target` 138 GB；
  - `.claude/worktrees` 99 GB；
  - `.artifacts` 27 GB；
  - `../dbx` 的 `target` 54 GB。

  第一版脚本按固定名单排除，漏了 `.claude`，传了 20 GB 才发现，已停下并删除。

## Decision

**`scripts/native/remote.sh`**，在 MacBook 上运行，有六个子命令：

- `sync`：同步仓库和 `../dbx`；
- `run`：同步后在远端执行一条命令；
- `verify`：同步后跑全量验证；
- `build`：远端打包，成功才把 .app 拷回本机原路径；
- `release`：远端跑发布脚本或演练，git 查得到的事实写成小文件带过去，见 [macOS 官网版发布](2026-12-22-macos-website-release.md)；
- `status`：报告远端磁盘余量和产物大小。

远端主机、密钥、目录都由环境变量给出，仓库里不写地址。

2026-11-20 补：`AERORIC_REMOTE_HOST` 可以写多个地址、用逗号隔开（如局域网地址和 WireGuard 地址），按顺序用第一个连得上的，都连不上时退出码 3 并提示先连 WireGuard。几个地址是同一台机器，主机密钥按别名 `aeroric-remote` 记（`HostKeyAlias`），第一次连接时记下（`accept-new`），之后换了地址也核对同一把，密钥变了就拒绝。

**同步规则。**

- 按 `git ls-files --others --ignored --exclude-standard --directory` 排除，git 忽略的都不传，不维护名单。
- `.git` 照常传。
- `../dbx` 只传打好补丁的工作区，不传它的 `.git`。
- `--delete` 不会删被排除的路径，远端自己的产物会留下。
- 首次同步 15 秒，之后每次约 1 秒，远端副本约 700 MB。

**远端环境。**

- rustup 的 `cargo` 排在 PATH 前面，`RUSTUP_TOOLCHAIN` 钉成本机 `cargo --version` 的版本。远端已装 1.93.0 和它的 `rustfmt`。
- XcodeGen 2.46.0 从 MacBook 的 Homebrew Cellar 原样拷到 `<远端目录>/tools/`，排在 PATH 最前。为装它临时装的 Homebrew 2.48.0 已卸掉。
- 磁盘：
  - `CARGO_INCREMENTAL=0`，调试信息只留行号；
  - `core/target` 超过 60 GB（可配）先 `cargo clean`；
  - 每次结束报告磁盘余量。
- 同一时间只跑一次（远端 `.lock` 目录）。日志留在远端 `logs/`。
- 测试会在临时目录留下 `aeroric-*` 目录（几次全量下来约 100 MB，会越积越多），每次运行结束时删掉这次运行期间新建的，不碰别的应用的临时文件（2026-11-20 补）。

**`verify` 的退出码**（2026-11-29 补）：
- 以前 `verify` 总是以 0 退出：每一步只打印自己的退出码，脚本最后一条是磁盘报告。2026-11-28 那次 Rust 测试挂了一个（`ws rc=101`），`verify` 照样返回 0，只靠读日志里的计数才发现；
- 现在每一步（fmt、cargo 全量、contracts、swift、打包、笔记、文档）都记退出码。任何一步没过，磁盘报告之后的最后一行写“没通过：<哪几步>”，以 1 退出；全过写“全部通过”，以 0 退出；
- 远端脚本开着 `pipefail`，`node … | tail -1` 这类管道会带回前面那条命令的退出码；
- 核对：在 MacBook 的 bash 3.2 上，用替身命令渲染出远端脚本跑了四遍：全过的退出 0，cargo 测试、contracts、笔记校验各自失败的，都退出 1 并写出那一步；之后在 Mac mini 上实跑一次全量，全过，退出 0。

**`verify` 跑 CI 跑的每一项**（2026-12-22 补）：
- 以前它不跑 Clippy、远程三个 crate、iOS 包和摘要检查。GitHub 的 Checks 每次都停在 Clippy：能查到的最近 60 次里 59 次失败、1 次取消，没有一次通过，本地验证却一直说“全部通过”；
- 现在 `.github/workflows/checks.yml` 里的检查这里都有，另外多一项 `native:build`；
- Clippy 用 `checks.yml` 里钉的 Rust 版本（从文件里读，不写第二份）。本机的 1.93 比 CI 的 1.97 少十几条规则，用本机版本跑仍然看不全。远端没装这个版本时，这一步算没过；
- 分两路并行：Rust 全量测试一路，其余一路，总时间由 Rust 测试决定；
- Swift 两边用同一个 Xcode（27.2）：CI 的 `swift` 任务跑在 `xcode-27` 镜像上，用 `DEVELOPER_DIR` 钉住。原来的 `macos-latest` 是 Xcode 26.6，编 AeroricUI 时编译器自己崩溃（`NativeKnowledgeReviewView.swift`，IR 生成），还把名叫 `State` 的泛型参数和 `@State` 弄混。构建机升级 Xcode 时，`checks.yml` 要跟着改；
- Clippy 和远程 crate 的产物放在 `<远端目录>/checks-target`，不和测试产物混在一起，同步时也不会被 `--delete` 删掉。

**提交仍在 MacBook 上做**，远端只有副本。审阅用的 App 仍按原规则：打包成功才重启。

## Alternatives considered

**虚拟机直接连 Mac mini。** 最强的理由是少一跳。没选：连接被 MacBook 上的转发拦下。要通，就得改用户的代理规则；而由 MacBook 连，本来就是代码所在的地方。

**在 Mac mini 上 `git clone`，用 `git pull` 同步。** 最强的理由是只传提交过的东西，干净。没选：验证总是发生在提交之前，未提交的改动正是要验的内容。另外 `../dbx` 带着本地补丁，不是任何提交。

**按固定名单排除。** 第一版就是这样，漏了 `.claude/worktrees`。按 git 的忽略规则排除，不会漏，也不用维护。

**用 Mac mini 上 Homebrew 的最新 XcodeGen，放宽版本钉。** 没选：版本钉是因为 2.46.0 的 `-p` 参数语义经过实测（`generate.mjs` 的注释），换版本要重新核对，不在这件事的范围里。

**改代码迁就 Xcode 26.6**（2026-12-22）。最强的理由是能一直用 `macos-latest`，也证明旧编译器编得过。没选：重名可以改，编译器崩溃只能靠试着改写界面绕开；App 只用构建机的 Xcode 打包，旧编译器编得过没有用处。

**推送后看 GitHub 的结果，不在本地重复跑**（2026-12-22）。最强的理由是不用维护两份清单。没选：推送要用户点头才做，提交常常攒好几个，等到那时才发现问题就晚了；GitHub 的 macOS 机器跑完一次也要十几分钟。代价是 `checks.yml` 加了新检查时，`verify` 要跟着加。

## Consequences

- **收益**：
  - MacBook 上不再跑编译和测试，只同步文件、做提交；
  - 首次在 Mac mini 上从头跑全量用了 13 分钟，其中 `cargo test --workspace` 10 分半；Rust 3926 个测试全部通过，结果与 MacBook 一致；
  - 远端打包加拷回共 135 秒，拷回的 .app 签名校验通过。
- **局限**：
  - Mac mini 的磁盘只剩约 95 GB，全量测试加打包后 `core/target` 占 24 GB；
  - 远端的 Node 是 22（MacBook 是 25），满足手册要求的 22.18+；
  - 真实窗口的 UI 自动化仍然暂停，与在哪台机器跑无关；
  - MacBook 上 `.claude/worktrees`（99 GB）和 `core/target`（138 GB）很占磁盘，本次没动。
- **验证**：在 MacBook 上实际跑了 `status`、`sync`（两次）、`verify`（第一次因 XcodeGen 版本失败，补装后打包单独通过）、`build`（拷回并核对签名）。
