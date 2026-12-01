# Agent Note: 目检 1201a：Codex 额度读取慢一点就报“closed before response 2”；导出的创建时间写成 1970 年

Status: implemented

## Problem

目检 1201a（报告 `~/Documents/computer-use/2026-12-01-1928-aeroric-review-1201a/report.md`）：

- **R2 已过：** 换过模型的会话 5B41BD94 导出 Markdown，文件里有分叉之前那句原话 `Remember this codeword for later: HERON-27`，就在对话的第一条。12-01 的修复（`open_with_history`）在页面上生效了。
- **R3 没过：** “Agent 配置 › 用量与成本”页里，“Codex 订阅额度”那块显示 `Codex app-server closed before response 2.`，改动成本列表正常。
  - Codex 自己的日志（`~/.codex/logs_2.sqlite`，进程 `pid:4165`）：19:37:15 初始化完成，收到 `account/read`（id 2），之后一直没有回应，最后一条日志停在 19:37:20；
  - 手动跑同样的请求，`account/read` 要先等 ChatGPT 的工作区路由（`account/updated … workspaceRoutingReady`），用了约 2.7 秒才回。网络慢时超过 10 秒并不奇怪；
  - 所以这是等待超时，不是 app-server 退出了。`wait_for_result` 把 `recv_timeout` 的超时和通道断开报成了同一句“closed before response”；
  - 而且超时被当成传输错误，探测用的 app-server 被杀掉，下次读额度又起一个新的，再等一遍路由。
- **附带看到：** 导出文件的 `Created` 是 `1970-01-01T00:00:00Z`。任务记录里的 `createdAt` 是数字（毫秒），`session_export` 却按字符串读，读不到就成了 0。
- **R1 b 没测成：** Codex 的 Computer Use 拿不到程序坞。我自己截了一张屏幕：程序坞里的 Aeroric 是深色底，三条色带，天蓝最长、在上，翡翠绿居中，最短的玻璃色带在下，从左下展开，图标下方有运行中的小点。
- **R1 c：** 读到的 App 菜单名是 Aeroric，菜单里有 About Aeroric、Hide Aeroric、Quit Aeroric，只是没截到图。
- **R4 没测成：** 执行的 Codex 不肯替用户发测试消息，这一轮一条也没发。

## Decision

- `metrics::usage`：
  - 错误分三种：传输错误、超时（新加 `TimedOut`）、RPC 错误；
  - `wait_for_result` 里，`recv_timeout` 超时报“Timed out waiting for Codex response N.”，通道断开才报“closed before response N.”；
  - 超时不杀 app-server，`invalidates_client` 只对传输错误为真。下次读额度时，如果进程已经退出，由 `is_alive` 检查换掉；还活着，它的路由已经准备好，回得快。迟到的那条旧回应按 id 跳过；
  - 握手仍然等 10 秒；`account/read` 和 `account/rateLimits/read` 每次请求等 30 秒（`CODEX_CALL_TIMEOUT_SECS`）。
- 宿主 `session_export`：`createdAt` 改用 `record_millis` 读，数字（整数或浮点）和字符串都认。

## Alternatives considered

**超时后自动重试一次。** 没选：同一个进程上重试，等的还是那次路由；放宽到 30 秒、保留进程，效果相同，代码更少。

**额度读取改走 ChatGPT 的 HTTP 接口，不起 app-server。** 没选：要自己处理 Codex 的登录凭据和工作区路由，接口也没有公开文档。app-server 是 Codex 给的入口。

## Consequences

- 网络慢时，额度那块最多等 30 秒，不再报错；真的读不到，报的是“Timed out …”，和 app-server 退出分得开。
- 导出文件的创建时间是任务真正的创建时间。
- R4（失败的一轮只显示一次）还是没在页面上测过。执行的 Codex 一直不肯替用户发测试消息，这一项要用户亲口授权，或者用户自己发一条。

## Verification

- Rust：
  - `metrics::usage::codex_rpc_tests::a_slow_answer_is_a_timeout_and_a_gone_server_is_closed`：没回应时是超时，不换进程；别的 id 的回应被跳过；通道断开时报 closed，要换进程；
  - 宿主 `services::record_millis_tests::a_record_time_is_read_as_a_number_or_as_text`。
- 全量验证在 Mac mini 上跑（`scripts/native/remote.sh verify`）。
