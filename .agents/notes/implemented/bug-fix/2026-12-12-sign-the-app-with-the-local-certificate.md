# Agent Note: 外层 Aeroric.app 也用构建机的固定证书签名，授权不再每次构建都要重给

Status: implemented

## Problem

用户反馈：每次打新包，系统都弹“隐私与安全：已阻止 Aeroric.app 修改 Mac 上的 App”，要再去允许一次。

原因有两层：
- **谁在“修改 App”：** 宿主每次发现 helper 换了构建，就重装 `<data>/computer/Aeroric Computer Use.app`（`computer::helper::install_helper`）。重装时要挪开再删掉旧的副本，系统把这算作修改另一个已签名的 App，需要“App 管理”授权。
- **为什么每次都要重给：** 外层 Aeroric.app（连同里面的 `aeroric-cli`）是 ad-hoc 签名。系统认 ad-hoc 签名的 App 只看这一次构建的哈希，每次构建都算一个新 App，给过的授权就不认了。
  - 钥匙串的“始终允许”也是同样的原因，`sign-local.sh` 原来的注释里已经写了。
- helper 本身早就用固定证书签（桌面操作 v1），所以它的辅助功能、屏幕录制授权一直不丢。外层 App 没有跟上。

## Decision

- `sign-local.sh` 选外层 App 的签名身份，按以下顺序：
  1. 设了 `AERORIC_SIGN_IDENTITY`（登录钥匙串里的证书），用它；
  2. 否则构建机上有 `make-signing-cert.sh` 建的 “Aeroric Local Signing”（专用钥匙串文件），用它，和 helper 是同一张证书；
  3. 都没有，退回 ad-hoc。
- `verify-bundle.sh`：外层 App 不是固定证书签名时，打出警告。

## Alternatives considered

- **不再改动旧的 helper 副本：** 每次构建装到新的路径，旧的不删，就不会触发“修改 App”。但旧副本会越堆越多，要清理时还是得删，问题只是推后了。钥匙串的问题也解决不了。
- **用 Apple 开发者证书签：** 这个项目原则上不依赖开发者账号（P4-01），自签证书已经够让系统认出“同一个 App”。

## Consequences

- 换成固定证书后的第一个包，“App 管理”和钥匙串的“始终允许”还要再给一次。之后的构建，“App 管理”应当沿用。
- 钥匙串不沿用：2026-12-21 和 2026-12-22 两个新包都再弹了窗。等授权时的处理见 [宿主等钥匙串授权](2026-12-22-the-host-waits-for-the-keychain-once.md)，有 Apple 开发证书时由 [本机重签](2026-12-22-resign-the-copied-app-with-the-apple-certificate.md) 解决。
- 证书只在构建机（Mac mini）上。换构建机要把整个签名目录拷过去，否则签名会变，授权又要重给。helper 也是这样。
- 外层 App 换了签名身份，屏幕录制仍按 helper 副本算（`install_helper` 的说明），不受影响。

## Verification

- 在 Mac mini 上打包，构建日志应写 `sign-local: identity Aeroric Local Signing`，以及 `verify-bundle: Aeroric.app signed with a fixed certificate`。
- 在 MacBook 上，对拷回的 App 跑 `codesign -dr -`，指定要求里应有 `certificate leaf`。
- 再打一次包后，系统不应再弹“已阻止 Aeroric.app 修改 Mac 上的 App”。
