# Agent Note: 后台任务通知不算用户消息，子代理记录可以点开看

Status: implemented

## Problem

会话 5f894103 撞上 402（额度用完）以后，历史里又冒出两条像是用户发的消息，每条后面都跟着一次 402。

查 Claude 的会话记录：这两条是 `origin.kind = "task-notification"` 的 user 行，内容是 `<task-notification>…`。这个会话之前放了一条后台命令和一个后台子代理，它们跑完时 Claude Code 会把通知当成新一轮送给模型，每一轮又撞上 402。任务记录的 `failedTurnEnds` 里因此有三次失败。

实时显示时宿主不把这种 user 行画出来；但重读历史时，`parse_claude_session_line` 把它们当成了用户消息。

同一批反馈里还有：委派面板里“Harness 自己的子代理”那几行点不开。

## Decision

- `claude::is_task_notification`：按 `origin.kind` 判断，或者看正文是否以 `<task-notification>` 开头。
  - 解析历史时跳过这种行。
  - `transcript_stats` 也不再把它当成新回合的开始，否则按“从最新往回”配对时，回合标题和耗时会错位。
- `session.history` 新增可选参数 `subagent`：读 `<会话>.jsonl` 同级目录下的 `<会话>/subagents/agent-<id>.jsonl`，不带统计。id 只能是字母、数字、`-` 和 `_`，防止拼出别的路径。
- App 里，委派面板的子代理行改成按钮，点开是只读弹窗 `SubagentTranscriptSheet`，按顺序列出：
  - 任务；
  - 每次工具调用一行（失败的标红）；
  - 回答。

## Alternatives considered

- **把通知显示成一条系统提示**：要给 `SessionContent` 加一个新变体，协议和两端的解码都要跟着改。后台任务的结果本来就在任务面板和子代理行里能看到，所以直接跳过。
- **后台任务完成时不让 Claude 自己开新一轮**：这是 Claude Code 自己的行为，宿主拦不住，硬拦会丢掉正常情况下的结果汇报。
- **子代理点击后跳到一个新会话页**：子代理不是 Aeroric 的任务，没有任务 id、没有输入框，开一个只读弹窗更贴切。

## Consequences

- 额度用完时，后台任务的通知仍然会让 Claude 再试几次，每次都是失败的一轮。历史里只剩原来那条用户消息，后面跟几次 402。
- 子代理弹窗只支持 Claude（它把子代理的记录单独存放）。其它 Agent 没有这个文件，弹窗显示“还没有记录”。

## Verification

- `session_parsers::a_claude_task_notification_is_not_a_message_from_the_person`。
- `services::subagent_transcript_tests`：路径拼法正确，带 `/`、`..` 或为空的 id 一律拒绝。
- `SubagentTranscriptTests`：工具参数取最有用的那个字段，失败的工具调用会标出来。
