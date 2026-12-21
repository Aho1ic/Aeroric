# Agent Note: 推送发送端可以配了 —— 宿主加 remote.pushConfigure，发送端可以只听本机

Status: implemented

## Problem

M5 手机部分（第 3 步“手机收到‘有事要你决定’”）要真的推送。开测前发现两处缺口：

- **Mac 端没有配置入口。** 宿主启动时会读 `push-config.json`（发送端地址、凭据 id），再从钥匙串读凭据。但没有任何地方会写这两样：
  - 设置页只能显示“此宿主未装配推送出口”；
  - 部署文档也只说“把 secret 存进 Mac 的钥匙串”，没说怎么存。
- **发送端只能听所有网卡。**
  - Mac 端只接受 https，或者发往本机的 http。
  - 在自己的 Mac 上跑发送端，最简单的做法是本机 http，可它固定绑定 `0.0.0.0`，会把端口暴露给整个局域网。

## Decision

- 宿主加一个 RPC：`remote.pushConfigure {senderUrl, user, secret?, enabled?}`，放在 `connection_services`。
  - 地址的检查规则和推送客户端一样：必须是 https，或者发往本机的 http。
  - 凭据存进钥匙串的凭据库（键 `push-sender-credential`），不写进配置文件，也不出现在回复里。
  - 没给凭据时，保留原来存的那份。
  - 发送端是宿主启动时装配的，所以回复里写 `restartRequired: true`。
- 发送端 `aeroric-remote-push` 加环境变量 `PUSH_HOST`：默认还是 `0.0.0.0`，设成 `127.0.0.1` 时只听本机。
- 这一轮在 MacBook 上配置的步骤：
  1. 发送端在 Mac mini 上用 release 构建，二进制拷到 MacBook 的 `~/aeroric-push/`。
  2. 用 `PUSH_HOST=127.0.0.1`、`APNS_ENVIRONMENT=sandbox` 启动。开发构建的 App 用的是 `aps-environment=development`。
  3. 铸造凭据时，`enroll` 的输出用管道直接转成参数，交给 `aeroric-cli rpc remote.pushConfigure --params-file /dev/stdin`。凭据只在管道里传一次，不落盘，也不显示。
  4. APNs 私钥（`.p8`）由用户放到 `~/aeroric-push/`。发送端只拿到路径（`APNS_KEY_P8`），Mac App 和手机都不碰它。

## Alternatives considered

- **在设置页加地址和凭据输入框：** 正式版要做。这一轮只是开发者自己配一次，先用 RPC，界面留给以后。
- **发送端跑在 Mac mini 上、走局域网 http：** Mac 端会拒绝非本机的 http。要用的话得给 mini 配 https 证书，不值得。
- **用 `PUSH_ENROLL_SECRET` 开放网络铸造：** 多出一个网络入口。在本机跑 `enroll` 就够了。

## Consequences

- 发送端是一个手动启动的进程，Mac 重启后要重新启动它，这一轮不做开机自启。
- 宿主要重启后才会用上新配置。

## Verification

- `remote-push` 的 `cargo test` 全部通过；宿主编译通过。
- 实机：配置完、宿主重启后，设置页应显示“推送可用”；手机登记后，`remote.pushTest` 应能收到一条推送。
- 2026-12-21 实机核对：
  - 发送端用 `~/aeroric-push/start.sh` 启动，宿主的 `remote.pushStatus` 显示 `wired: true`。
  - 配套 App 连上 Mac 后自己登记了推送：设备从 0 变 1，发送端多了 `bindings.json`。
  - `remote.pushTest` 被 APNs 收下 1 条，手机收到了。
  - 之后 M5 第 3 步的“有事要你决定”也收到了。
