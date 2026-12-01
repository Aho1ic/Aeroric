# Agent Note: 网关只把最新一份基础说明和技能清单发给上游，换模型时 Codex 重写的旧副本去掉

Status: implemented

## Problem

目检 1129b（报告 `~/Documents/computer-use/2026-11-29-1613-aeroric-review-1129b/report.md`）在一个 Codex 会话里来回换了三次型号：GPT → deepseek → GPT → deepseek。会话记录 `01a22660-…` 里看到，每换一次，Codex 都往历史里写一组开发者消息：
- 新型号的整份基础说明：换到 deepseek 写 `<model_switch>…</model_switch>`，约 1.7 万字符；换到 GPT 写 `<model_instructions>…</model_instructions>`，约 2.6 万字符。两种开头都写着下面这段“替换之前的基础说明”；
- 整份技能清单 `<skills_instructions>…</skills_instructions>`，2.2 万到 2.7 万字符；
- 多代理的角色说明和模式说明，各两三千字符和几百字符。

这些消息留在历史里，之后每次请求都带着。到最后一轮，这个会话自己的记录里就有三份基础说明、三份技能清单，约 13 万字符（分叉前的原线程里还有会话开头那一份），只有最新的一份还算数。网关记录里，deepseek 每次请求的输入从第一次切过去时的 3.4 万 token 涨到 6.2 万 token。中间的 GPT 那一轮输入 10 万到 11 万 token，又碰上 Magpie 连着三次 60 秒没输出，那一轮用了 5 分多钟。慢不全是输入大造成的，但输入大不会让它更快。

## Decision

网关在 `local_router::transforms::prepare_request` 里新加一步 `drop_superseded_instructions`，排在 1128a 的 `drop_stale_tool_lists`、1129a 的 `drop_stale_deferred_notes` 之后：
- 只看 Responses 请求 `input` 里角色是 developer 或 system 的消息；
- 内容块整段是 `<model_switch>…</model_switch>` 或 `<model_instructions>…</model_instructions>` 的算一组，`<skills_instructions>…</skills_instructions>` 算一组。每组只留历史里最后一个，前面的删掉；
- 删完内容空了的消息去掉；
- 用户消息不碰（用户自己贴一段同样标签的文字也不碰），没闭合的块不碰。

顺带收紧两处共用的清理：删完变空才去掉的只限 developer 和 system 消息。之前 `drop_stale_deferred_notes` 会去掉 `input` 里任何 `content` 为空数组的条目，带空 `content` 的 reasoning 条目也会被误删。

## Alternatives considered

**多代理的角色和模式说明也一起去重。** 没做：这两段小，一份两三千字符。角色说明有一种写法不带标签（“You are `/root`, …”），只能按开头的文字认，Codex 一改措辞就会认错。

**改 Codex，换模型时不再写整份说明。** 做不到：Codex 不是我们的代码。只能在网关这一层改发给上游的请求，Codex 自己存的历史不动。

**只留最新的基础说明，技能清单不动。** 没选：技能清单每份 2 万多字符，比基础说明还大。换模型后 Codex 写的是新型号能用的全部技能，旧清单没有新清单里没有的信息。

## Consequences

- **收益：** 换过几次型号的 Codex 会话，每次请求少带前几次换模型留下的说明。1129b 那个会话的最后一轮约少 9 万字符。一直没换过型号的会话，请求不变。
- **局限：**
  - 只认 Codex 现在这三个标签，Codex 改了标签就不再删，回到原来的样子；
  - 上游的提示缓存按前缀算。删掉的地方以后的内容和上一次请求不一样了，那一段在换模型之后的第一次请求里不会命中缓存。不再换模型时，每次删的是同一批，前缀不变，缓存照常；
  - 没看到实际发出去的请求体，网关不存请求体。“只有最新一份算数”是根据 Codex 写的那句“replace the previous base instructions”判断的；
  - 1129b 里 GPT 那一轮从 3.9 万跳到 10 万 token。2026-12-01 查过，原因还是不能确定，但可以排除历史：
    - 会话记录：39499 和 100480 这两次请求之间，历史里只多了 `exec {"cmd":"true"}` 和它的输出，约 1.1 KB；
    - Codex 自己的日志（那个家的 `logs_2.sqlite`，`history_item_count`）：第 3 次请求的历史从 29 条增加到 31 条，新增的就是一次 `exec` 调用和它 13 KB 的 `ALL_TOOLS` 输出（约 3 到 4 千 token）；Codex 收到的用量也是 100480，和网关记录一致；
    - 1129c 用同一个会话，历史里仍带着这 13 KB，GPT 的输入是 35049。所以多出来的 6 万多 token 只在 1129b 那一轮后两次请求的请求体里出现过，不在历史里。最可能是 `tools` 列表：模型在代码模式里用 `ALL_TOOLS` 翻过工具之后，Codex 把延后加载的工具定义整组加进了这一轮剩下的请求。网关不存请求体，没法直接证实；
    - 近 20 天的网关记录里，同一会话、同一型号的相邻请求中，输入涨过 2 万的只有这一次。`ALL_TOOLS` 出现在一百多个会话记录里，是因为 `exec` 工具的说明写着它，不代表那些会话真的用过。只出现过一次，就没为它加记录请求体大小的代码；再出现时，再考虑在 `router_requests` 里记请求体字节数和工具个数。
- **验证：**
  - Rust：`local_router::transforms::tests::only_the_latest_base_instructions_and_skills_list_go_upstream`，覆盖：每组只留最后一份；删空的消息去掉；用户消息、空 `content` 的 reasoning 条目、没闭合的块不碰；只有一份时请求不变；
  - 1128a、1129a 的两个网关测试照旧通过；
  - 目检 1129c（报告 `~/Documents/computer-use/2026-11-29-1727-aeroric-review-1129c/report.md`），接着用 1129b 那个会话：
    - deepseek 调工具的两次请求，输入从 62511、62829 降到 37331、37649，各少 25180 个 token；
    - 换到 GPT 后，同样的工具题输入是 35049、35136。1129b 里 GPT 那一轮是 100480、110771。这一轮 10.4 秒调到 `list_roles`，没再走 `exec` 的弯路，也没碰上 504；
    - 换回 deepseek 后输入 39254，没涨回 6 万；
    - 每次都答对 6 和 HERON-27。新建的、不换型号的会话照旧：OK、6、KESTREL-41，输入约 2.2 万 token；
  - 目检 1129d（报告 `~/Documents/computer-use/2026-11-29-2336-aeroric-review-1129d/report.md`），同一个会话又换了两次：GPT 输入 37292，deepseek 调工具的两次 40708、41026。比 1129c 多一两千 token，是这期间历史里多了几轮问答和工具输出；没有再涨到每换一次多两万多的样子。
