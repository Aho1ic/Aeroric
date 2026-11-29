# Agent Note: 目检 1129a：换源后 Codex 的“已移除延后命名空间”提示让模型以为工具没了；同样的用户消息被并成一条；菜单只写第一个渠道

Status: implemented

## Problem

目检报告在 `~/Documents/computer-use/2026-11-29-1406-aeroric-review-1129a/report.md`，测的是 [1128a](2026-11-29-review-1128a-findings.md) 修完后 11-29 13:52 的构建。

做法：新建一个 Codex 会话，从 Magpie `chatflow/gpt-6.2-astra` 起步，第一轮让模型记住 HERON-27；然后在会话里选 `ultrarouter › deepseek-v4.1-flash`，再选 `apikey-casa/gpt-6.2-sol`。另外只读打开 1128a 留下的 A 会话。

**通过的：**
- 换来源前后，历史里每条消息都只出现一次，切走再切回也一样；
- 两次换模型后，模型都答对了暗号和上一轮的回答；
- 网关里没有再出现 “Top-level function names conflict”。

**没过的，查到的原因：**

1. **换到 deepseek 的第一轮，模型说 “The Aeroric context tools are not available in this session”（R1d）。**
   - 工具其实在：
     - 分叉后的线程 14:14:48 一起来，Aeroric 的 Context 服务器 13 毫秒内就答了 `tools/list`（`context-stages/` 的记录）。第一次请求模型是在这之后；
     - A 会话里同一个型号、同一种设置，后来直接调通过 `mcp__aeroric_context` 的 `list_roles`；
     - 这一轮唯一的工具调用是 `list_mcp_resources`，Codex 去问了 `aeroric_context`，日志写 “unknown method resources/list”，说明服务器连着。
   - 误导模型的是 Codex 自己写进上下文的一段话：
     - GPT 那边，Codex 把 MCP 工具设成“延后加载”，在开发者消息里写一段 `<tools>`：“Deferred tool namespaces: - mcp__aeroric_context: …”；
     - deepseek 是 Codex 不认识的型号，用兜底的型号信息，不支持工具搜索，工具改成直接给。第一轮的开发者消息里，Codex 写了这段变化：“Removed deferred tool namespaces: - mcp__aeroric_context: … No deferred tool namespaces remain.”；
     - 它的意思是“不再延后加载”，模型读成了“Aeroric 的工具被移除了”。模型回答里用的正是这个说法，又用 `list_mcp_resources` 找了一下，拿到空列表就放弃了。
   - 这个“工具在、模型却说没有”的结论，是从上面的记录推出来的：网关不记请求体，没法直接看到发给 deepseek 的工具清单。不过两边的输入 token 对得上：1128a 的 B 第一轮是 39242，减掉 1128a 去掉的那条旧工具清单（约 2.6 万字符）后，和这次的 34316 相当。
2. **页面上的 `ultrarouter › deepseek-v4.1-flash`，网关实际转给了咕嘎咕嘎（R1g）。**
   - 咕嘎咕嘎把自己的 `deepseek-v4.1-flash-1017` 映射成 `deepseek-v4.1-flash`，于是两个连接对外都叫这个名字。网关按名字在所有候选里挑，看优先级和健康状况；ultrarouter 从 1128a 起一直报 502/400，这次一次都没被选上。
   - 菜单的分组名来自 `session_catalog::model_detail`，它只取第一个候选连接的名字，所以菜单上只写了 ultrarouter。
3. **1128a 的 A 会话，失败标在了第一轮（HERON）下面，两轮被拒的 `list_roles` 不见了（R3）。**
   - A 被拒的两轮各只留下一条用户消息，没有回答；第三轮又发了同一句话。Codex 历史解析里有一条去重规则：上一条是用户消息、文字又相同，就并进去（`append_codex_user_message`）。这条规则本来是为旧版 Codex 写的，那时同一轮会把用户消息记两遍（`user_message` 事件和 `response_item`）。结果三轮的三条用户消息并成了一条；
   - 页面从最后一轮往前，按顺序把每轮的结果（用时、账单、没跑成）对到历史上。历史里少了两轮，最早那个失败就对到了 HERON 那一轮。
4. **又换了一次模型（选 `apikey-casa/gpt-6.2-sol`）后，输入框上方还写着“已换到 deepseek-v4.1-flash，下一条消息开始生效”（R2a）。**
   - 那个选项在第一组，也就是当前来源自己的型号，直接就地改了型号，没有经过“换来源”那条路，所以没人清掉上一次的提示。

**不算问题：** R2 没有产生新的分叉（RUN3）。`apikey-casa/gpt-6.2-sol` 在当前来源（经网关的本机登录配置）的型号表里，网关按名字转给 Magpie，就地改型号就行，不用分叉。所以这一轮没测到“再换一次来源时把分叉接着的线程一起拷过去”，下一份任务书要选另一个来源分组里的型号。

## Decision

1. **网关丢掉过时的“延后命名空间”说明**（`local_router::transforms::drop_stale_deferred_notes`，在 `prepare_request` 里，紧跟 1128a 的 `drop_stale_tool_lists`）：
   - 请求里有 `tools`，其中的命名空间工具没有一个带 `defer_loading: true`，这些命名空间就算“直接给出”；
   - 开发者和系统消息里，一个内容块整段是 `<tools>…</tools>`，标题是 “Deferred tool namespaces:” 或 “Removed deferred tool namespaces:”，列出的命名空间又全都直接给出了，就删掉这一块。删完空了的消息也去掉；
   - 用户消息不碰；列着还没直接给出的命名空间，整块保留；没有 `tools` 的请求（Responses Lite）不碰。
2. **两条各带自己 id 的用户消息不再合并**（`sessions::codex::append_codex_user_item`）：
   - `response_item` 里的用户消息带 `id`（`msg_…`）。现在把它记在 `SessionMessage.message_id` 上；两条都有 id 且 id 不同，就算文字相同也各算一条；
   - 没有 id 的 `user_message` 事件照旧并进同一轮的那条，现有测试的行为不变。
3. **一个型号名有多个连接提供时，菜单上列出全部渠道**（`session_catalog::model_detail`）：分组名写成 “ultrarouter / 咕嘎咕嘎”，按候选顺序去重。只钉在一个连接上的配置不变。
4. **换模型的提示该清就清**（`LiveSessionView`）：就地改型号时清掉上一次换来源留下的提示；提示说的是“下一条消息”，所以发出消息后也清掉。

## Alternatives considered

**让 Codex 对 deepseek 也延后加载工具（给网关的型号补上支持工具搜索的信息）。** 没选：deepseek 走的是 Chat 桥，桥只把 `tool_search` 转成普通函数，延后加载要模型多绕一步，更不稳。直接给工具，再去掉那段误导的话，路径最短。

**把 “Removed deferred tool namespaces” 改写成 “现在直接可用”，而不是删掉。** 没选：改写要替 Codex 编一句话，Codex 改了措辞就对不上；删掉以后，模型手上的 `tools` 就是唯一的说法，和从一开始就用 deepseek 的会话一样。

**菜单里让每个渠道各列一份型号，选哪个就钉在哪个连接上。** 没选：网关的“全部第三方模型”就是按名字跨连接挑，钉连接要另起一种路由，还会失去故障时换渠道。如实写出会用到哪些渠道，比假装钉住了更对。

**历史解析按 `task_started` 分轮，再在轮内去重。** 没选：解析是逐行、无状态的（`parse_session_line` 也给别的路径用），按 id 判断不用加状态；旧版 Codex 那条重复记的事件本来就没有 id。

## Consequences

- **收益：**
  - 从代码模式的 GPT 换到 deepseek 这类直接给工具的型号，第一轮不再看到 “Removed … mcp__aeroric_context”；
  - 有被拒轮次、又重发同一句话的会话，历史里每轮都在，每轮的用时和“没跑成”对回到自己那一轮；
  - 菜单写的渠道和网关可能用的渠道一致；
  - 换模型的提示不会挂着一个已经不是当前的型号。
- **局限：**
  - 只认 Codex 现在的两种标题，Codex 改了措辞就不再删，模型又会看到原话；
  - 第 1 条是根据记录推断的原因，要等下一轮目检看 deepseek 第一轮会不会直接调 `list_roles`；
  - Codex 的用户消息现在带 `messageId`，转写里的条目 id 跟着变了（从 `m<序号>` 变成 `msg_…`），只影响页面内部的 id；
  - 同一个型号名由多个渠道提供时，菜单的分组名会变长；
  - 导出（`sessions/export.rs`）仍不接分叉前的历史，同 1128a。
- **验证：**
  - Rust：
    - `local_router::transforms::tests::a_deferred_note_goes_once_its_namespace_is_offered_directly`；
    - `session_parsers::codex_user_items_with_their_own_ids_stay_apart_even_with_the_same_text`；
    - `settings::session_catalog::tests::a_model_two_connections_serve_is_labelled_with_both`；
  - 目检 1129b（报告 `~/Documents/computer-use/2026-11-29-1613-aeroric-review-1129b/report.md`，测这四条修完后的构建）：
    - 菜单分组名是 “ultrarouter / 咕嘎咕嘎”，网关这轮 5 条 deepseek 请求都走咕嘎咕嘎；
    - 从 GPT 换到 deepseek 的第一轮、GPT 换回 deepseek 的那一轮，都直接调了一次 `list_roles`，答 6，没有 `list_mcp_resources`；
    - 就地改型号后没有提示，发出消息后换来源的提示也消失；
    - 1128a 的 A 会话按顺序显示 7 轮，两轮“没跑成”各在自己的位置，HERON 那轮是“已完成”；
    - 没测到：新回合失败只显示一次（这一轮没有失败）。
  - 1129b 里 GPT 那一轮用了 5 分 13 秒，不是 Aeroric 的问题：
    - 模型先把 `exec` 当命令行，传了 JSON（`{"cmd":"true"}`），报 SyntaxError；然后用 `ALL_TOOLS` 找到工具，第三次才调成；
    - 调完后 Magpie 连着三次 60 秒没有输出（网关的 504），第四次 27 秒出结果。Magpie 11-23、11-24 也有过成串的这种 504。
  - 1129b 还看到：每换一次型号，Codex 都把整份基础说明和技能清单再写一遍进历史（GPT 一侧约 5.8 万字符，deepseek 一侧约 4.3 万字符）。来回换两次后，deepseek 的输入从 3.4 万涨到 6.2 万 token。网关可以只留最新那份，这次没做。
