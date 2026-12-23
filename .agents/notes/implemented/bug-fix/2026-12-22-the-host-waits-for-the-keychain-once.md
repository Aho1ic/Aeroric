# Agent Note: 等钥匙串授权时不再反复重启宿主；没读到凭据时界面上写明

Status: implemented

## Problem

换上新包后，macOS 会弹窗问要不要让 `aeroric-cli` 读钥匙串里的凭据库。2026-12-21 晚和 2026-12-22 早上两次都卡在这里：
- App 每 30 秒左右杀掉宿主再拉起，每次又多弹一个窗。12-22 从 09:39 到 09:54 重启了 23 次，这段时间 Aeroric 不能用；
- 用户点了“始终允许”，最后生效的那个弹窗却记成“取消”。宿主不带凭据启动，推送变成“没配置”，界面上没有任何提示，只有 `host.log` 里有一行。

原因是启动顺序：
1. 宿主绑好监听、写出 ready；
2. 然后为了推送凭据第一次读凭据库，停在弹窗上，此时还没开始接受请求；
3. App 收到 ready 就去握手，30 秒没人回，报 `timed out`，杀掉重来。

## Decision

**宿主在报 ready 之前打开凭据库**（`startup.rs` 的 `open_credentials`），排在取租约、数据格式检查之后，迁移之前。
- `SecretStore` 加 `open()`，默认什么都不做；钥匙串实现读一次凭据库；
- 1 秒内没打开，先在 ready 管道上写一行 `{"waiting":"credentials"}`，然后一直等到用户回答；
- 打不开不挡启动：原因写在 ready 行的 `credentialsError` 里，凭据库照旧不会被覆盖；
- 等的时候 App 没了，宿主也跟着退出（`wait_for_parent_exit` 提前到启动阶段就看），不会占着数据目录。

**App 见到等待行就不再倒计时**（`HostSupervisor.readReadyLine`），进入新阶段 `waitingForCredentials`：
- 正文写“等你授权钥匙串”，说明在弹窗里点哪里；侧栏底部写“等授权”。

**没读到凭据时，正文上方有一条提示和“重新授权”：**
- 点了重启宿主，再弹一次；有任务在跑时先确认，因为会打断它们；
- 连上本来就在后台运行的宿主时，拿不到 ready 行，不显示这条。

## Alternatives considered

**把握手的超时调长。** 最强的理由是只改一个数。没选：用户多久回来点没有上限，多长都可能不够；真卡死的宿主也要等同样久才会被发现。

**宿主先接受请求，凭据在后台读。** 最强的理由是界面马上能用。没选：设置、连接、会话一上来就要读凭据，会一个个卡在同一把锁上，界面看着能用、点什么都不回应。

**被拒之后在同一个宿主进程里再读一次，不重启。** 最强的理由是不打断任务。没选：推送发送端、设置等在启动时已经按“没有凭据”装好，要一处处重装；重启宿主是现成的路，被打断的任务也能继续。

**让新包不再弹窗。** 没做：没有开发者团队 id 的签名，钥匙串按每次构建的内容认程序（`secret_vault.rs` 开头写的）。固定的自签证书没有改变这一点，这两次换包都弹了。要按团队认程序，得用 Apple 签发的证书：同一天随后做了，见 [拷回来的包在本机重签](2026-12-22-resign-the-copied-app-with-the-apple-certificate.md)。

## Consequences

- 没有 Apple 开发证书时，每个新包仍要授权一次，但只弹一个窗，什么时候点都行；
- 等授权时整个 App 都在等，已有的会话也看不了；
- 点了“拒绝”仍能用不需要凭据的部分，并且看得到原因；
- `waitingForCredentials` 只看宿主写的等待行：读钥匙串慢于 1 秒但没弹窗时，也会短暂显示“等你授权”。

## Verification

- Rust：
  - `host_lifecycle` 的 `the_host_says_it_waits_for_the_credentials_then_says_why_it_has_none`：先读到等待行，此时还没有监听；答“拒绝”后照常启动，ready 行写明原因；正常打开时没有这个字段；
  - `secret_vault::tests::opening_reads_the_vault_once_and_says_why_it_cannot`。
- Swift：
  - `SupervisorTests.testAHostWaitingForTheKeychainIsNotRespawned`：假宿主写等待行，超过期限才 ready，全程只启动一次；
  - `ShellPolicyTests.testWaitingForTheKeychainIsAStateOfItsOwn`：阶段和文字。
- Mac mini 全量验证（2026-12-22）：Rust 4226 过 0 失败，fmt、contracts、Swift、打包、笔记都过；文档检查挑出一处措辞，改后单独重跑通过。
- 实机（2026-12-22 10:43 换上新包）：钥匙串授权组件起来过一次，宿主约 7 秒后开始监听，全程只启动一次，凭据和推送配置都读到了。
- 没有验证的：
  - 实机上让弹窗停留超过 30 秒（这次授权得快，这种情况只有自动测试）；
  - 等授权时 App 没了，宿主跟着退出；
  - 界面上的“等你授权钥匙串”、提示条和“重新授权”按钮，留待目检。
