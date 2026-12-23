# Agent Note: Codex 会话里，MCP 工具的审批能批准了

Status: implemented

## Problem

[自动化、MCP、Hook、插件的排期](../../proposed/feature/2026-12-22-automation-mcp-hooks-plugins.md)第 1 步。“每次询问”时，Codex 调用能力包带来的 MCP 工具前会先问。它不用命令审批那几个请求，而是发 `mcpServer/elicitation/request`，也就是 MCP 服务器向人提问用的那条路。驱动不认识它，回的是错误 -32601，Codex 当成拒绝，页面上只留一行“未知”。用户没有机会批准。

2026-10-31 目检时 Aeroric 自己的工具碰到过同一件事，当时给自己的服务器设了自动放行，能力包的服务器没有，也不应该有。

## Decision

- **只把工具审批变成审批卡。** 认三个条件：`_meta.codex_approval_kind` 是 `mcp_tool_call`，`mode` 是 `form`，没有要填的字段。
- 卡片写“需要你批准使用 MCP 工具”，内容是“服务器 · 工具 参数”，参数最多显示 300 个字。
- **“本会话允许”只在 Codex 提供时出现**（`_meta.persist` 里有 `session`），回答里带 `_meta.persist = session`。允许回 `accept`，拒绝回 `decline`。
- **服务器自己提的问题**（要填表、要打开网页）：Aeroric 还没有表单，当场回 `decline`，页面上写明是哪个服务器、问了什么。以前回的是错误，看不出发生了什么。
- 其他会拒绝审批的地方照旧：审查、讨论用的只读会话由宿主替用户拒绝。

## 依据

- 请求和回答的形状：用本机的 Codex 0.179.0 导出协议核对；仓库里 0.162.1、0.167.0、0.169.1 三份快照都有这个请求，字段一样。
- `codex_approval_kind`、`mcp_tool_call`、`persist`、`session` 这几个词：来自 Codex 开源代码 `protocol/src/mcp_approval_meta.rs`，本机的程序里也有 `codex_approval_kind`。
- `content` 是空还是空对象，源码里没有确认到，所以总是回空对象。

## Alternatives considered

**给能力包的服务器也设自动放行。** 最强的理由是一行就能改好。没选：这些是第三方的工具，会联网、会改东西；[H6](../feature/2026-11-21-h6-capability-packs-mcp.md) 定了能力包照常过权限。

**凡是没有字段的提问都当成工具审批。** 最强的理由是不依赖 `_meta` 里的词，Codex 改名也不怕。没选：服务器自己也可以只问一句“继续吗”，那样会把它的问题写成“使用工具”，用户批准的就不是他以为的东西。

## Consequences

- 无人值守的会话调用 MCP 工具时，会停下来等人批准；以前是被悄悄拒绝，然后继续往下跑。和命令审批一样。
- 不设成必需的服务器如果启动慢，会话第一轮仍可能没有它的工具，这一点没有变。
- Codex 以后改了标记的写法，会退回“服务器的提问”，也就是拒绝并写明，不会误批。

## Verification

- `map_tests::an_mcp_tool_is_approved_like_a_command`：三种回答的写法，没提供就没有“本会话允许”，带字段的、没有标记的、要打开网页的都不算审批。
- `driver_tests`：`an_mcp_tool_waits_for_the_user_and_gets_their_answer`、`a_servers_own_question_is_declined_and_said`。假 Codex 按协议快照核对每条消息。
- 真实的 Codex 会话里用能力包的工具走一次审批：NOT RUN，要用户同意跑真实会话。
