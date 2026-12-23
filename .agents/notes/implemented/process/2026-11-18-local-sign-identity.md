# Agent Note: 本机构建可选固定签名身份，免得每次重建都弹钥匙串授权

Status: implemented

## Problem

本机构建（`pnpm native:build`）用 `sign-local.sh` 做 ad-hoc 签名。ad-hoc 签名跟着二进制内容变，每次重建都不一样：

- 宿主 `aeroric-cli` 启动时读钥匙串里的凭据库；
- macOS 按签名认程序，签名变了就再弹一次授权框；
- 2026-11-18 三次重建后宿主分别等了 5 分钟、14 秒、49 秒才应答（`SecurityAgent` 在那段时间有记录），目检也被这个弹框挡过。

## Decision

`sign-local.sh` 多认一个环境变量 `AERORIC_SIGN_IDENTITY`：

- 设了且钥匙串里有这个名字的代码签名证书，就用它签 helper 和整个 bundle；
- 没设或找不到，照旧 ad-hoc，并在输出里写明用的是哪种；
- 证书由用户自己在"钥匙串访问 → 证书助理"里建（自签名即可），脚本不建证书、不碰钥匙串设置；
- 发布签名（Developer ID）不受影响，签名与分发文档补了一句用法。

## Alternatives considered

**脚本自动生成并导入自签名证书。** 最强的理由是开箱即用。没选：往用户钥匙串里加证书、改信任设置是安全设置，应由用户自己做；脚本只负责"有就用"。

**开发构建不读钥匙串，凭据改存文件。** 最强的理由是彻底不弹框。没选：开发构建和正式构建的凭据路径分叉，钥匙串那条路就少了日常验证；凭据明文落盘也降低了安全性。

## Consequences

- **收益**：设了固定身份后，系统按同一张证书认 App（“App 管理”、辅助功能这类授权）。
- **没达到的**：钥匙串的"始终允许"没有跨重建保留。2026-12-21、2026-12-22 用固定的自签证书签的两个新包都再弹了窗，见 [宿主等钥匙串授权](../bug-fix/2026-12-22-the-host-waits-for-the-keychain-once.md)；后来改在本机用 Apple 开发证书重签，见 [本机重签](../bug-fix/2026-12-22-resign-the-copied-app-with-the-apple-certificate.md)。
- **代价**：要用户自己建一次证书；不设时行为和以前一样。
- **验证**：在 Mac 上分别不设、设成不存在的名字跑 `pnpm native:build`，两次都签成 ad-hoc 并通过 `verify-bundle.sh`；没有用真实证书验证（需要用户先建证书）。
