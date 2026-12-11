# Agent Note: 委派的结论取子会话最后一条消息；astra 走 dot 线丢掉命令工具

Status: implemented

## Problem

目检 1210i 的委派卡上，“结论”一栏写的是子会话的开场白“我会先核对 `mean()` 的实现……”，不是它最后说的话。验收已经没过，角标却还是绿色的“已回报”。

同一轮里，审查会话和委派子会话都说“当前会话没有可用的命令执行环境”，主线没走通。

## Decision

- 宿主在子会话一轮结束时，原来把这一轮的所有消息拼起来当结果。改成只取最后一条非空消息（`delegation::final_message`），也就是交接时要求它“用一段话汇报”的那一条。前面过程中的话在子会话里照样能看到。
- 委派卡角标：已回报、但有验收没过（且不是过期的）时，写“已回报 · 验收未过”，用警告色。

**命令执行环境：查明是连接配置，没改代码。** 两个会话都用 Magpie 里的 gpt-6.2-astra，这个名字映射到上游的 `dot/gpt-6.2-astra`。
- 那条线的回包 id 是 `resp_chatcmpl-…`，说明上游把 Responses 请求转成了 Chat Completions。
- Codex 的命令工具 `exec` 是自由文本型（custom）工具，Chat Completions 表达不了，转换时被丢掉了，模型看不到任何能跑命令的工具。
- 依据：网关记录里，走 `dot/gpt-6.2-astra` 的 2 个 Codex 会话一次工具调用都没有；同一模型走 `chatflow/gpt-6.2-astra` 的 8 个会话里有 4 个正常调用了工具；作者会话用的 `codex/gpt-6.2-sol` 是原生 Responses，正常。
- 连接是用户自己配的，按约定不替用户改。

## Alternatives considered

- **结果保留全部消息，界面上取最后一段**：消息拼起来以后分不清边界（单条消息里也有空行），而且回给主会话的也是这段文字，主会话要的就是那段汇报。
- **在 Aeroric 网关里把 custom 工具降成函数工具再发给 Magpie**：Magpie 声明支持 Responses，网关没有理由替它转换；它背后的某条线不支持，只有那条线自己知道。以后可以考虑在连接测试里加一项“工具调用”检查，让这种映射在配置时就暴露出来。

## Consequences

- 子会话如果把结论拆成好几条消息发，卡上只有最后一条。
- gpt-6.2-astra 的映射改回 `chatflow/…`（或换一条原生 Responses 的线）之前，用它做审查或委派都跑不了命令。

## Verification

- `delegation::final_message_tests::the_report_is_the_last_message`。
- `DelegationTextTests`：有验收没过时，角标写“已回报 · 验收未过”。
- 根因的依据是 `gateway-usage.sqlite` 的 `router_requests` 和两份 rollout 的对比，见上。
