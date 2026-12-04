# Agent Note: 主线 M2：进度页和委派卡列出这次用到的记忆

Status: implemented

## Problem

主线“跨模型交付走通”（[计划](../../proposed/feature/2026-12-04-mainline-cross-model-delivery.md)）的第二段：一次交付做完后，用户要能看到这次用了哪些记忆，用错了能当场改。

动手前（`main@81cbb78e` 加上 M1 的未提交改动）的情况：
- 记忆库按任务记了“用过”：`uses(item_id, task_id, kind)`，每个任务每条每种只记一次（C3）；
- 三条把记忆交给会话的路径，只有两条记了：
  - 开场带入：`profile_for_session(project, Some(task))` 记 `injected`；
  - `memory_recall`：宿主 `context_recall` 用 `recall_in_task(…, Some(task))` 记 `retrieved`；
  - H4 按消息附加：`recall_for` 用的是 `matches`，什么都不记。打开“开”档时，记忆原文已经放进消息前面，却查不到这次用过；
- `uses` 表没有读取接口，界面上看不到。

## Decision

**H4 附加的记成第三种 `attached`（附在消息前）。**
- 只在“开”档、真的附上了原文时记；“只挂描述”只给出处，模型要用得再调 `memory_recall`，那时记 `retrieved`；
- 只写 `uses` 表，不加 `injected` 或 `retrieved` 计数：这两个数影响开场的取舍（H7 按 `helpful + retrieved` 排）和记忆页的统计。自动附上的不是模型主动查的，算进去会让常被关键词碰到的条目越排越前。

**core：`Memory::uses_of(task)`。**
- 读 `uses` 表里这个任务的 `injected`、`attached`、`retrieved`，按第一次用到的先后（`rowid`）排，同一条合成一行，带上它是怎么来的（可以几种都有）；
- 投票（`vote`）不算用到；
- 永久遗忘的条目，`uses` 行随之删掉，不再列出；已归档、已有新版的照列，界面标出来。

**宿主：`memory.usesOf {taskId}`**，返回 `{uses: [{item, kinds}]}`。只在本机用，不进远程接口（手机看记忆不在主线范围）。

**委派卡：`DelegationCard.memory_uses`。**
- 子会话收尾时（和交付物、验收同一处）算一次条数，记在卡上，随卡推给 App；
- 数字为 0 时不写进 JSON，旧宿主读出来也是 0。

**Mac：**
- 进度页“交付物”下面一节“这次用到的记忆 N”：每行记忆原文一行、来路（“开场带入 · 附在消息前 · 自己查到”），已归档写“已归档”，已被替换写“已有新版”；先显示 6 条，其余“显示全部”；随进度页每 3 秒刷新一次；
- 委派卡交付那一行右侧“用了 N 条记忆”，点了弹出子会话的同一份列表（点开时才读）；
- 点任意一条：记忆页切到那条所在的范围和标签、清掉搜索，加载后给那一条描边、滚到中间；长的展开，归档或被替换的自动打开“历史版本”。

## Alternatives considered

**把 H4 附加的也算进 `injected` 计数。** 最强的理由是模型确实看到了原文，和开场带入一样。没选：`injected` 在记忆页和开场取舍里的意思是“开场带入”，混进来以后两边都说不清；单记一种，界面上也能分开讲。

**委派卡打开时再查条数，不存在卡上。** 最强的理由是数字总是最新的。没选：卡在会话的事件流里，每张卡渲染都去问宿主，主会话一长就是几十次；收尾时记一次足够，点开列表时读的是最新的。

**列表里用 `uses` 记下的时间排序。** 表里没有时间列，加列要迁移；`rowid` 就是插入顺序，够用。

**点一条在进度页里直接修订。** 没选：修订、撤回、置顶、证据都在记忆页，重做一份会分叉；跳过去、标出那一条就行。

## Consequences

- 开了“按消息找相关记忆”的会话，附上的记忆以后能在进度页看到；“只挂描述”时，模型没再查就不算用过；
- 委派卡的数字是子会话最近一次收尾时的；子会话之后又用了更多记忆，要等下一次收尾才变，点开的列表是当时的；
- `memory.usesOf` 不分项目权限：任务 id 本来就只在本机的 App 里出现。

## Verification

- Rust：
  - `memory::tests::a_task_lists_the_memories_it_used`：开场带入两条，再附上一次、重复附上、检索、投票、在另一个任务检索；列表是两条、顺序和来路对，投票和别的任务不混进来，附上不改计数，遗忘后不再列出；
  - 宿主 `a_task_that_used_no_memory_lists_none`：只记住没用过的不算，缺 `taskId` 报 `INVALID_ARGUMENT`；
  - 协议样例和 `session-live.json` 夹具里的委派卡带上 `memoryUses: 2`，JSON Schema 加了这一项。
- Swift：
  - `MemoryUsesTests`：来路和标题的文字、`LiveMemoryUse` 和委派卡 `memoryUses` 的解码（旧宿主为 0）、进度页的读取和失败提示、记忆页按条目切范围和标签并清掉搜索；
  - `LiveSessionContractTests` 读到夹具里的 `memoryUses`。
- 全量验证在 Mac mini 上跑；界面效果靠下一轮目检。
