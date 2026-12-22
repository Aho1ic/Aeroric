# Agent Note: 手机预览交付物：远程接口拆掉宿主回答的外层，4 MB 上限才真的生效

Status: implemented

## Problem

主线收尾、逐条核对 [M4](../feature/2026-12-04-m4-phone-decisions.md) 时发现，手机从来没能打开过交付物。真机目检 1212a（2026-12-12）的 D4 就没过：点“usage.md · 第 1 版”，两次都显示“Mac 的回答读不懂”。当时没有记进仓库。

原因是三处对同一份回答的格式理解不同：
- 宿主的 `artifacts.read` 回 `{"content": ArtifactContent}`，文字在 `content.content`，Mac App 也是这样读的；
- 远程接口（`remote/rpc.rs` 的 `artifacts_read`）把它原样转给手机，查上限时却在最外层找 `size`。找不到就当成 0，**4 MB 上限从没拦过任何文件**；
- 手机（`CompanionStore.applyArtifactSlice`）在最外层找 `content` 字符串，找到的是一个对象，就报“读不懂”。

测试没发现，因为两边各写各的样例：Rust 的上限用例和 iOS 的分段用例都用了没包外层的格式，和手机的读法一致，和宿主的真实回答不一致。

## Decision

- `remote/rpc.rs` 的 `phone_slice(answer)` 把宿主的回答变成手机读的那一段：拆掉外层，核对 `size`，超过 `REMOTE_ARTIFACT_MAX` 就回 `ARTIFACT_TOO_LARGE`；
- 没有内容或读不出大小时拒绝，不当成 0 放行；
- `phone_slice` 是公开函数，宿主的集成测试拿真实的 `artifacts.read` 回答过一遍；
- 手机不改，已经装好的配套 App 不用重装；宿主的 `artifacts.read` 和 Mac App 也不变。

同一批的 `delivery.get` 也包了一层（`{"delivery": …}`），手机会拆，没有这个问题。

## Alternatives considered

**手机去拆外层。** 最强的理由是远程接口可以原样转发，不用知道内容。没选：上限在宿主这边查，本来就得拆开看；手机改了要重装，而且已经装好的手机会一直坏着。

**宿主的 `artifacts.read` 不包外层。** 没选：Mac App 和 `context.artifactRead` 都按包一层读，要一起改，换不来别的好处。

## Consequences

- 手机能打开 4 MB 以内的交付物；更大的写明“到 Mac 上看”，这是上限第一次真的起作用；
- 宿主的回答格式以后再变，宿主的集成测试会先失败。手机那一侧的格式仍靠 iOS 用例里的样例，两边没有共用的夹具。

## Verification

- Rust：
  - `remote::rpc::tests::a_deliverable_reaches_the_phone_as_its_slice_up_to_the_limit`：按协议类型拼出的宿主回答拆成一段，文字、编码、下一段的位置都在；刚好 4 MB 放行，多 1 字节拒绝；没有大小或没有外层的拒绝；
  - 宿主 `session_live` 的 `context_artifacts_read_the_tokens_task_and_refuse_strangers`：真实的 `artifacts.read` 回答过 `phone_slice` 后，文字和文件一致，大小对得上。
- Mac mini 全量验证（2026-12-22）：Rust 4222 过、2 失败，fmt、contracts、Swift、打包、笔记和文档校验都过。
  - 失败的两个和这次改动无关：`settings::models::tests::transport_error_carries_the_underlying_cause`（刚放掉的端口被别的进程抢走，连接被重置而不是被拒）、`pty_exit` 的 `the_exit_settles_once_even_while_the_reader_has_not_seen_eof_yet`（要杀的后代进程已经不在）；
  - 当时 mini 上还跑着 iOS 模拟器，负载到过 200。之后两个各单独跑 20 遍、`pty_exit` 整套 10 遍、核心库整套 3 遍，都没有失败。
- 没有在真机上验证。2026-12-22 owner 定：手机端之后重构，这一条跟着重构一起验。
