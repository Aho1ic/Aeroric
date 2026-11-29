# Agent Note: 目检 1128a：换来源后历史只剩分叉之后的部分；旧模型留在历史里的工具清单被当成当前工具

Status: implemented

## Problem

目检报告在 `~/Documents/computer-use/2026-11-29-1154-aeroric-review-1128a/report.md`，测的是 11-29 01:33 的构建（`3733c612` 加上 `read_handoff` 新描述）。复核了 [1127e](2026-11-28-review-1127e-e10-model-switch.md) 的几项修复：

- 两个 Codex 会话，都从 Magpie `chatflow/gpt-6.2-astra` 起步，第一轮让模型记住 HERON-27，再在会话里换到 ultrarouter 的 `deepseek-v4.1-flash`（会话搬到本机登录的配置，网关转给渠道）：
  - A 跨越了号池更新；
  - B 是号池更新后新建的干净样本。
- 另有一个 Claude Code 会话，经 ultrarouter 跑；还有两个新会话，抽查它们会不会主动调 `read_handoff`。

**通过的：**
- Claude Code 经 ultrarouter，29 次 `count_tokens` 全是 200，没有 404；
- 换来源后，两个会话都答对了暗号，问起已有进展时都调了 `read_handoff`；
- 两个新会话列根目录时，都没调 `read_handoff`；
- 页面上没有再出现“aeroric_context 没有启动”。

**没过的，查到的原因：**

1. **换来源后的第一轮，模型说 Aeroric 的工具不可用（B），或请求被拒（A）。**
   - B 的会话文件（Codex 0.172.0）里，换过去的第一轮：
     - 模型先调 `exec`，代码是 `ALL_TOOLS.filter(t => t.name.includes("list_roles") …)`，Codex 回 “unsupported custom tool call: exec”；
     - 接着调 `list_agents`；
     - 最后答“Aeroric 的工具在本次会话中已不可用”。
     第三轮它直接调了 `mcp__aeroric_context` 的 `read_handoff`，可见这时工具其实在。
   - `exec` 来自换之前那条线程：GPT 那边 Codex 用 Responses Lite 和代码模式，把工具清单作为一条 `additional_tools` 记进历史。清单里只有 `exec`，MCP 工具放在 `exec` 的 `ALL_TOOLS` 里。
     分叉后这条清单随历史带了过去。deepseek 不走 Lite，当前的工具放在请求的 `tools` 里，但历史里那条旧清单 Codex 照样发出。
   - 网关的 Chat 桥（`chat_bridge::offered_tools`）把 `tools` 和所有 `additional_tools` 合在一起，于是给模型同时摆出了旧的 `exec` 和真的工具。deepseek 是 Chat 上游，只有桥把 `exec` 当成工具发给它，它才调得出 `exec`，所以确实是这么发的。
   - A 的第一轮走 ultrarouter，网关记录：
     - 先是 3 次 502，“Responses upstream InvalidParameter: Top-level function names conflict with flattened namespace tools: collaboration__followup_task, …”；
     - 然后一次 400001，也就是页面上那句“请求被拒”。
     两份清单里都有 `collaboration` 命名空间，上游把它们展开后撞了名。这是推断，请求体没有记下来。
2. **A 那一轮失败后，用户消息和报错各显示两遍，11 秒后还是两遍。**
   - A 换过去后的会话文件（`01a22578…`）只有 89 行，从分叉后的第一轮开始。会话头里写着 `forked_from_id`、`history_mode: paginated` 和 `history_base`（`thread_id`、`end_byte_offset`）：Codex 0.172 分叉时不再复制历史，只记“前面接哪条线程的前多少字节”；
   - Aeroric 读会话文件的地方都不认这个，所以：
     - 换过来源的会话，历史页只剩分叉之后的几轮；
     - 页面判断“历史赶上了没有”，比的是换来源之前那条线程里的条数（1 条用户消息、1 条回答）。分叉后的历史里只有 1 条用户消息（这一轮的），没有多出来，进行中的行就一直不清，于是同一轮显示了两遍。
3. **报错旁边没有“换个模型”按钮。** 这一项是任务书写错了：按钮只在报错是额度用完、限流或需要重新登录时出现，这次是请求被拒（400），本来就不该有。

**还有一点，不算问题：** 按任务书用侧栏任务 ID 查网关记录，Codex 会话查到 0 行。原因是 Codex 会话一台 app-server 管一个配置，网关记录的 `task_id` 写的是 `codex-app-server:<配置>`，按会话查要用 `session_id`（Codex 的线程 ID）。用线程 ID 查，A、B 的每一轮都在。下一份任务书改用线程 ID。

## Decision

1. **读会话文件时把分叉前的历史接回来**（`sessions::transcript_file::read_to_string`）：
   - 第一行是带 `history_base` 的 `session_meta`，就去同一个 `sessions` 目录里找那条线程的会话文件（先找同一天的目录，再找整棵 `YYYY/MM/DD`；`.jsonl.zst` 也算）；
   - 取它的前 `end_byte_offset` 字节，截在整行处，放在这个文件的 `session_meta` 之后。基础线程自己的 `session_meta` 不要，否则统计会把系统提示算两遍；
   - 基础线程本身也是分叉的，接着往前找，最多 8 层；找不到就原样返回；
   - 宿主读会话的地方都经过这个函数：历史页、`read_session`、交接、预算、重跑、讨论。所以接回来以后，各处看到的又和旧版 Codex 复制历史时一样了。
2. **再换一次来源时，分叉接着的那些线程一起拷过去**（宿主 `copy_transcript`，用 `transcript_file::fork_bases`）：
   - 换来源要把会话文件拷进新配置的 Codex 目录，再从那里分叉。以前只拷当前这一份；
   - 当前这份本身是分叉时，Codex 要在新目录里按 `history_base` 找到它接着的线程，找不到就缺了开头。现在按从旧到新的顺序，把它们也拷过去；
   - 拷过去的是解压后的文本，文件名也去掉 `.zst`。
3. **网关丢掉历史里过时的工具清单**（`local_router::transforms::drop_stale_tool_lists`，在 `prepare_request` 里调用）：
   - 请求里有 `tools` 数组，就删掉 `input` 里的 `additional_tools` 条目；
   - 依据：Codex 只在 Responses Lite 下用 `additional_tools` 声明工具，这时请求里没有 `tools` 键（`ResponsesApiRequest.tools` 为空时不写出来）。两者同时出现，`additional_tools` 只能是以前那个模型留下的；
   - Lite 请求照旧。Chat 桥拆回命名空间用的映射，也改为从处理过的请求体算。

## Alternatives considered

**只在 Chat 桥里不合并旧清单。** 最强的理由是改动最小，B 的情形就是 Chat 桥。没选：A 走的是 Responses 上游，清单原样转发过去，被上游拒收。放在 `prepare_request`，所有上游都不再收到过时的清单。

**换来源时让 Codex 不带历史里的工具清单（分叉后先压缩，或换一种方式开新线程）。** 没选：这是 Codex 自己的行为，Aeroric 改不了；压缩要多一次模型调用，还会丢细节（1127e 已经否过）。

**历史页另起一个“逻辑会话”读取层，按页把两个文件拼起来。** 没选：宿主的读取方都是先整份读进内存再解析，只有 `read_session_page_lines` 按字节分页，而它只用于导入。在整份读取这一处接上，所有读取方一次都改好；分页那条路径读的是导入的会话，那里不会有分叉。

**页面判断“历史赶上了”时改用别的依据（比如按回合 ID）。** 没选：根因是历史读少了；读全了，原来的判断就是对的。

## Consequences

- **收益：**
  - 换过来源的 Codex 会话，历史页又能看到换之前的几轮；
  - 失败的一轮不再显示两遍，交接清单和 `read_session` 也看得到分叉前的内容；
  - 换到 deepseek 这类不走 Lite 的模型后，模型不再看到已经不存在的 `exec`；
  - Responses 上游不再因为两份工具清单撞名而拒收。
- **局限：**
  - 导出（`sessions/export.rs`）和恢复时的探测（`sessions/resume.rs`）逐行打开文件，不走这个函数，导出的分叉会话仍只有分叉之后的部分；
  - 找基础线程时，同一天的目录里找不到，就要扫整棵 `sessions` 目录，会话很多时慢一些。只在读带 `history_base` 的文件时才扫；
  - 历史页“读不懂的行”报的行号，现在算的是接上之后的行号；
  - 换之前那个模型的系统提示（里面讲代码模式和 `ALL_TOOLS`）仍留在历史里，这是 Codex 自己的，没动。工具清单去掉以后，模型手上已经没有 `exec` 可调。
- **验证：**
  - Rust：
    - `sessions::transcript_file::tests::a_fork_reads_with_the_history_it_was_forked_from`：两层分叉；基础线程是压缩过的，而且分叉后还在往下写；还有找不到基础线程的情形；`fork_bases` 按从旧到新列出两层；
    - `local_router::transforms::tests::a_tool_list_left_in_the_history_goes_once_the_request_lists_its_own`；
  - 页面效果留给下一轮目检。
