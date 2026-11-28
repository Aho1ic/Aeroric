# Agent Note: 目检 1127e：E10 同一会话中途换模型——没有被拒；顺带查出换来源后丢了 Aeroric 工具、失败的轮显示两遍、建会话失败没有提示、Claude 的 count_tokens 刷出几十条 404

Status: implemented

## Problem

[1118 调研](../../proposed/architecture/2026-11-19-new-addition-1118-research.md)的 E10：别的项目出过事故，同一个 Codex 线程从 DeepSeek 换到 GPT 后请求被拒，原因是上一家的推理条目（`reasoning_text`、`encrypted_content`）被原样发给了下一家。Aeroric 换模型时不压缩历史，可能踩到同样的坑，一直没复现过。

2026-11-27 owner 提供了额度：Magpie 的 `apikey-casa/gpt-6.2-sol`、`chatflow/gpt-6.2-astra`，以及 Aeroric 自己的 ultrarouter 连接上的 `deepseek-v4.1-flash`。目检报告在 `~/Documents/computer-use/2026-11-28-1121-aeroric-review-1127e/report.md`，测的是 `34b7d0a0` 的构建。每组在同一个会话里先跑两轮（第一轮让模型记住暗号 ORCHID-58），换模型，第三轮问暗号，第四轮再发一条。

**E10 本身的结论：没有被拒。**

| 组 | 从 | 换到 | 第三轮 | 第四轮 |
|---|---|---|---|---|
| E1 | Codex · ultrarouter `deepseek-v4.1-flash` | Magpie `apikey-casa/gpt-6.2-sol` | ORCHID-58 | done |
| E2 | Codex · Magpie `apikey-casa/gpt-6.2-sol` | ultrarouter `deepseek-v4.1-flash` | ORCHID-58 | done |
| E3 | Codex · Magpie `chatflow/gpt-6.2-astra` | Magpie `apikey-casa/gpt-6.2-sol` | 答不出（第一轮没建成会话，见下） | done |
| E4 | Claude Code · ultrarouter `deepseek-v4.1-flash` | Magpie `apikey-casa/gpt-6.2-sol` | ORCHID-58 | done |

按会话文件和网关记录（`gateway-usage.sqlite`）核对：
- **E1 正好是事故的情形：**
  - deepseek 第一轮在 Codex 的会话文件里留下一条 `reasoning` 条目，内容是 `reasoning_text`，没有 `encrypted_content`；
  - 换模型是“搬到新的来源”：复制会话、`thread/fork`，这条推理随历史带了过去；
  - 换过去之后的两轮，网关记录都是 Magpie、`apikey-casa/gpt-6.2-sol`、200。
- **E2 测不到这个风险：** apikey-casa 的 GPT 两轮都没有留下推理条目（不返回 `encrypted_content`），带过去的只有文字。
- **E4（Claude）：** deepseek 两轮回合标题写“思考”，换过去后 Magpie 的请求都是 200。
- **会话信息写“Codex › Codex”（本机登录）：** 报告记为“和所点的 Magpie 不一致”。这是 2026-10-30 定的换模型规则（`session.planSwitch`）：本机登录经网关、且网关能路由这个模型时，会话搬到本机登录的配置上，由网关转给对应渠道。网关记录证实，请求确实去了所点的渠道和模型。

所以在这两个渠道上，Aeroric 现在“只在下一轮带上新模型”的做法不会被拒，不用改成“先压缩、再分叉”。上游换成官方 OpenAI 会不会拒收别家的 `reasoning_text`，这次没测。

**顺带查出的问题：**

1. **会话换到别的来源后，第一轮没有 Aeroric 工具，也没有开场白。**
   - E1、E2 换过去之后的第一轮，都提示“Aeroric Context 工具（aeroric_context）没有启动”；
   - 搬来源走 `thread/fork`，驱动只发了 `{"threadId"}`。新建（`thread/start`）和恢复（`thread/resume`）都带 `developerInstructions` 和 `config`（里面有 Aeroric 工具服务和令牌），分叉漏了；
   - Codex 0.162.1、0.167.0、0.169.1 的协议快照里，`ThreadForkParams` 都有这两个字段。
2. **E1 第二轮失败后，同一条消息和报错各显示了两遍。**
   - ultrarouter 余额不足（网关记录 429 “Insufficient account balance”），Codex 先发一条 `error`“Quota exceeded…”，再以同一句话结束这一轮（`turnEnded` 的 `error`）。页面收到 `error` 时去重，收到 `turnEnded` 时不去重，于是两行；
   - 一轮结束后，页面要等历史里多出一条 Agent 的回答才清掉进行中的行。失败的一轮没有回答，历史里只多了用户的消息（和一段“没跑成”），进行中的用户消息和报错就一直留着，和历史重复。
3. **E3 第一轮失败，页面上什么也没写。**
   - 宿主的更新记录第 1 条是 `error`“无法创建 Codex 会话：transport closed”（Codex 进程在 `thread/start` 时断开），在提交后 5 秒；
   - 新会话的页面打开时，用快照里最新的序号当起点，之前的更新不再读。[1127a](2026-11-27-review-1127a-findings.md) 让 `session.state` 带上最近的警告，但只带 `notice`，不带 `error`；
   - 第一条消息没进任何线程，第二条消息开了新线程，所以第三轮答不出暗号。这是建会话失败的后果，不是换模型的问题。
4. **E1 换模型后，第二轮那条额度报错下面写“本机登录额度已用完或被限流”，并建议“换到第三方模型”。**
   - 报错其实来自 ultrarouter（第三方）；
   - 这句话由 `LiveNoticeRow.loginTrouble` 按报错里有没有 quota、429、额度这些词判断，只要会话在本机登录上就显示。会话搬到本机登录后，旧的报错也按新配置显示了这句；
   - 而本机登录的网关本来就会把模型转给第三方渠道，单看报错分不出是谁的额度。
5. **Claude Code 用只会 Responses 的渠道（ultrarouter）时，每轮有约 30 条失败的网关请求。**
   - 都是 `POST /v1/messages/count_tokens`，上游回 404 “Invalid URL”；
   - 网关把 Claude 的 `/v1/messages` 转成 Responses（`Pivot::ClaudeToResponses`），但只认这一个路径，`count_tokens` 被原样转发。

**看过、不改：**
- E4 换过去后出现“登录已失效：Claude（本机 · 本机登录经网关）”红条，403 “This group does not allow /v1/messages dispatch”，随后这一轮正常完成。这是本机登录的登录探测打到了另一个分组，和这个会话的模型无关。改法要动登录探测用哪个模型，另开一项；
- 宿主日志里每次启动 Codex 都有“failed to install system skills … Permission denied”，是 Codex 自己的系统技能目录权限，和这次无关。

## Decision

1. **`thread/fork` 带上开场白和配置**（`codex/driver.rs`），和 `thread/resume` 一样：有 `developerInstructions` 就带，有 `config` 就带。
2. **失败的一轮只显示一次，历史有了就清掉进行中的行**（`LiveSessionModel`、`LiveSessionStore`）：
   - `turnEnded` 是 `failed` 时，最近三行已有同一句话的报错，就不再加；
   - 页面记的“历史基线”从“回答条数”改成“回答条数和用户消息条数”（`LiveHistoryMerge.Mark`）。一轮正常结束仍以多出回答为准；失败的一轮，多出用户消息就算历史赶上了。
3. **`session.state` 的最近警告也带上驱动的 `error`**（`UpdateLog::recent_notices`），页面打开时显示成一行红色的错误。
4. **额度和登录的提示不再说“本机登录”**：改成“这个模型的额度已用完或被限流”“这个模型的登录需要重新登录”，按钮改成“换个模型”。
5. **网关自己回答 `count_tokens`**（`local_router` 的 `counts_tokens_locally`、`AttemptResponse::estimated_tokens`）：
   - 适用于 Claude 的请求，且渠道只会 Responses、或经 Chat 中转；
   - 按请求体约 4 字节一个 token 估算，回 `{"input_tokens": N}`，不转发。

## Alternatives considered

**换模型时照 LinkSense 的做法“先压缩、再分叉”。** 没选：E1 正是 DeepSeek 的推理条目带给 GPT 的情形，没有被拒；压缩要多一次模型调用，还会丢掉细节。等真遇到某个上游拒收再做，届时网关记录里会有 400。

**`count_tokens` 原样转发，但不记进网关记录。** 最强的理由是改动最小。没选：Claude Code 每轮还是要等几十个注定失败的请求；本地估算一次就回，而 Claude Code 只拿它估上下文，每轮的真实用量照样由上游报回。

**失败的一轮在页面上直接清掉进行中的行，不等历史。** 没选：Codex 有时在这一轮结束后才把用户消息写进会话文件，清早了，页面会暂时少一段。等历史里有了这条消息再清，两边不会同时缺。

**“本机登录额度已用完”只在报错确实来自本机登录时显示（让网关告诉页面是哪个渠道失败的）。** 最强的理由是说得最准。没选：要在会话更新里加上渠道信息，牵动协议；不点名的说法已经不会说错。

## Consequences

- **收益：**
  - 换过来源的 Codex 会话第一轮就有 Aeroric 工具和开场白；
  - 失败的一轮不再重复显示；建会话失败时页面写明原因；
  - 额度提示不再冤枉本机登录；
  - Claude 走 Responses 渠道时，网关记录里不再有成片的 404。
- **局限：**
  - E10 只测了 Magpie 和 ultrarouter 两个渠道，官方上游没测；GPT 一侧没有 `encrypted_content`，“GPT 的加密推理带给别家”这个方向没测到；
  - `count_tokens` 的估算偏粗，只影响 Claude Code 对上下文的估计；
  - 登录探测的误报红条另开一项。
- **验证：**
  - Rust：
    - `codex::driver_tests::a_fork_carries_the_opening_and_the_context_server`（请求按三份协议快照核对）；
    - `update::tests::recent_notices_are_warnings_and_errors_oldest_first`；
    - `local_router::server::tests::claude_count_tokens_is_estimated_for_a_responses_upstream`；
  - Swift：`LiveSessionModelTests` 的 `testAFailureSaidAsAnErrorShowsOnce`、`testAnErrorSaidBeforeThePageOpenedIsShown`、`testHistoryReplacesLiveRowsOnlyOnceItCaughtUp`（加了失败的一轮）；`LoginGatewayTests` 改了文案；
  - 页面效果留给下一轮目检。
