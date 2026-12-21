# Agent Note: 连接测试加一项“模型能不能调用工具”

Status: implemented

## Problem

连接测试（Agent 配置 › 连接 › 模型旁的“测试”）只发一句“Reply with the single word: pong”，回了 2xx 就算通过。

目检 1210i 白跑了一轮：
- 作者会话用 Magpie 的 gpt-6.2-astra，模型能正常聊天，却说自己“没有命令执行环境”，一条命令也没跑。
- 原因：Magpie 把 gpt-6.2-astra 转到 `dot/gpt-6.2-astra`，这个上游把 Responses 请求转成 Chat Completions（回复 id 是 `resp_chatcmpl-…`），转换时丢掉了工具列表。
- 这条连接的测试照样是“通过”。

Agent 离不开工具调用。测试只看能不能回话，这类连接就会一路显示正常，直到跑任务时才发现。

## Decision

- 回话成功（2xx）后，再发一次带工具的请求：
  - 给一个工具 `aeroric_probe`（参数 `word`），让模型用 `word="pong"` 调用一次，不要回文字。
  - 不设 `tool_choice`。有的中转不认 `"required"`，而能正常工作的模型按要求会去调用。
  - 输出上限 512 token，推理模型要先想再调。
- Responses 上给的是 custom（freeform）工具，不是 function 工具：
  - Codex 跑命令用的 `exec` 就是 custom 工具。
  - 2026-12-12 实测，用 function 工具时，Magpie 的 gpt-6.2-astra 在 Responses 和 Messages 上都调用了，测不出 1210i 的问题。把 Responses 转成 Chat Completions 的上游，可能留下 function 工具、丢掉 custom 工具。
  - 判定时，`custom_tool_call` 和 `function_call` 都算调用。
- 在哪些协议上测（`test_record::tool_protocols`）：
  - Agent 用的协议：Responses（Codex）和 Messages（Claude Code），连接提供哪个就测哪个。
  - 两个都没有时，测 Chat Completions。
- 怎样算调用了（`model_detect::tool_called`）：
  - Responses：`output[]` 里有 `custom_tool_call` 或 `function_call`；
  - Messages：`content[]` 里有 `tool_use`；
  - Chat Completions：`choices[0].message.tool_calls`，也认 cline 包了一层 `data` 的写法。
  - 名字必须是 `aeroric_probe`。
- 记录：`TestRecord.tools` 存每个协议的结果（状态码、是否调用、没调用时模型说了什么）。
  - `passed()` 改成“回话成功，且每个协议都调用了”。
  - 旧记录没有这个字段，读出来是空列表，结论不变。
- 界面：
  - 点“测试”后，标签写“测试通过 / 不能调工具 / 测试失败”。
  - 下面一行写“工具调用：Responses 通过 · Messages 没调用（模型说的话）”。
  - 模型行上次的测试结果，悬停说明里也有这一行。

## Alternatives considered

- **设 `tool_choice: required`（Messages 设 `any`）**：结果最确定，但部分 OpenAI 兼容中转对它直接回 400，会把能用的连接误判为失败。
- **只在 Chat Completions 上测**：1210i 的问题出在 Responses 这条路上，只测 Chat Completions 测不出来。
- **跑一次真的 Agent 会话来测**：最接近实际，但要启动 CLI、耗时几十秒、花更多额度，而且是在测 CLI 而不是连接。

## Consequences

- 一次测试最多多发两个请求，耗时和额度都多一点。点“测试”前界面本来就说明会花一点额度。
- 不支持工具的模型（比如纯生图模型）会显示“不能调工具”。对 Agent 来说这个结论是对的。
- 中转偶尔不稳定时，模型可能这次没调用、下次又调用了。标签只说明这一次测试的结果。

## Verification

- `model_detect::tool_probe_tests`：三种协议的请求都带上探测工具；只有调用了 `aeroric_probe` 才算，光回文字不算。
- `test_record::tests::a_test_passes_only_when_every_tool_check_called`、`the_tool_check_runs_over_the_protocols_agents_speak`。
- `ConnectionTestRecordTests.testAModelThatCannotCallToolsSaysSo`。
- 宿主 `agent_connections_services::a_test_message_goes_through_the_connection_with_its_key`：
  - 假上游接两次请求：回话回 pong，紧接着的工具检查回一次 `aeroric_probe` 调用；
  - 核对工具检查走同一个出口、带同一把凭据，记录里 `tools[0].called` 为真，测试记成通过。
  - 2026-12-21 才补上：这次改动提交时，这个用例仍按“只回 pong 就通过”写，全量验证里一直失败。
