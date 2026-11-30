# Agent Note: 客户端收齐了回答才断开的流，网关记成功，不再记“client disconnected”

Status: implemented

## Problem

目检 1129c 的 GPT 口令题，页面上答对了 HERON-27，网关却把这次请求记成状态 0，错误写着 “client disconnected before the upstream response completed”。1129b 也有一条一样的（16:21:26），那次 Codex 拿到了 `exec` 调用，接着往下跑。

查网关记录，近十天 Codex 的这类记录有 45 条，每条都有输出 token。这说明上游的用量已经发到了，也就是 `response.completed` 已经转给了客户端。Claude 的这类记录输出都是 0，是用户真的中途打断了。

原因：Codex 收到 `response.completed` 就挂断，有的上游在发完最后一个事件后还要过一会儿才关连接。网关的流一直等上游关连接才算收尾，客户端先挂断，就走进 `ProxyBodyState` 的 `Drop`，一律记成客户端中断。

后果：
- 请求历史里，成功的请求标成失败，状态是 0；
- 熔断器把它当中性结果，这个渠道少记一次成功。

打断不进失败计数和“最近错误”横幅，所以页面上没有报错，只有请求历史和成功率不对。

## Decision

- `UsageCapture` 本来就逐个解析发给客户端的事件，现在顺带记下有没有过最后一个事件：Responses 的 `response.completed`、Messages 的 `message_stop`、Chat 的 `data: [DONE]`。记在 `TokenUsage.completed` 上；
- `ProxyBodyState` 的 `Drop` 里，`completed` 为真就按成功收尾：熔断器记一次成功，请求行写上游的状态码，不写错误；
- 没收到最后一个事件就断开的，照旧记“client disconnected”。

## Alternatives considered

**收到最后一个事件就主动结束流，不等上游关连接。** 没选：最后一个事件后面，上游可能还有字节（Chat 在 `[DONE]` 之前、某些中转在之后补一段用量）。提前截断，可能丢掉本来能记下的用量，还要改 unfold 循环里的收尾顺序。只改“怎么记”，风险小。

**按“有输出 token”判断成功。** 没选：有的上游在中途的事件里就带 usage（Chat 每个块都可能带）。有用量不等于回答完整，最后一个事件才算数。

## Consequences

- **收益：** 请求历史和成功率不再把 Codex 收齐了的请求算成中断，熔断器也记上这次成功。
- **局限：**
  - 只认这三种结尾。有的上游不发 `[DONE]` 就关连接，这种情况本来就走正常收尾，不受影响；
  - 已经记下的旧记录不改。
- **验证：**
  - Rust：`local_router::usage::tests::a_stream_counts_as_complete_only_once_its_last_event_has_gone_by`，三种协议各测有结尾和没结尾；
  - `Drop` 里成功收尾这条分支没有单独的测试：要模拟客户端在上游关连接前挂断，得另搭一个慢关连接的假上游，这次没搭；
  - 目检 1129d（报告 `~/Documents/computer-use/2026-11-29-2336-aeroric-review-1129d/report.md`）：新建 GPT 会话连问五轮，加上 1129b 那个会话换到 GPT、再换回 deepseek 各问一轮，共 9 次请求，全部记 200，没有错误；从开始时间起全库没有状态 0 或“client disconnected”的记录。直接对照：同一个会话的 GPT 口令题，17:50 那次记的是 `8|0|client disconnected…`，这次 23:53 记 `8|200|`；
  - 网关不记“是从哪条分支收尾的”，所以 9 次里有几次是客户端先挂断、走了 `Drop` 的成功分支，从记录上看不出来。
