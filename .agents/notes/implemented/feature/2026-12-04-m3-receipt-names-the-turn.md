# Agent Note: 主线 M3：回执写明消息进了哪一轮，手机的回执跟着投递状态走

Status: implemented

## Problem

主线“跨模型交付走通”（[计划](../../proposed/feature/2026-12-04-mainline-cross-model-delivery.md)）的第三段：在手机上补一句话，要知道它到底进了哪一轮。

动手前的情况：
- 投递记录（`Delivery`）有状态、送达依据、插话还是等这轮结束，但不记进了哪一轮；
- 驱动的回执（`deliveryReceipt`）只有 id、结果、原因；
- 手机发消息时，宿主返回 `deliveryId`，手机不用它，回执停在“Mac 收下了这条消息”；
- 远程接口没有读投递记录的方法；手机只在 `task-status`、`task-changed` 两种事件上重读快照。

## Decision

**协议：`DeliveredTurn { turnId, steered, number? }`。**
- 回执（`deliveryReceipt`）多一个可选的 `turn`，驱动在“已送达”时带上；
- 投递记录多一个可选的 `turn`，队列在记成“已送达”时写入，之后不再改。

**四族怎么拿到回合 id（都在送达那一刻读驱动自己正在跑的回合）：**
- Codex：`turn/steer` 的回答对应正在跑的那一轮，是插话；`turn/start` 的回答带新回合 id，是开了新一轮；
- Claude：写入时已有回合在跑就记为插话，否则先开回合；回显到达时取当时的回合；
- omp：`steer` 是插话，`prompt` 是开了新一轮（发之前已经开了回合）；
- ACP（DSH 等）：没有插话，正在跑时的消息排到下一轮，送达的一律记“开了新一轮”；
- 没有回执、靠“回合开始”判定送达的，记那个回合，开了新一轮；
- 事后从会话记录里找到的，不记回合：不知道就不写。

**“第 N 轮”：** 队列在记“已送达”时，用检查点已结束的回合数加一算出来，和进度页“检查点 · 回合 N 结束”同一套数。
- 队列读检查点用一个注入的计数函数（`Deliveries::set_turn_count`），在队列的锁外调用；
- 检查点在把更新往下传之前已经放开自己的锁，不会互相等。

**宿主和远程：**
- 宿主新增 `delivery.get {taskId, id}`，别的任务的 id 一律“没有这条消息”；
- 远程接口转发 `delivery.get`（只对结构化会话），能力表加 `delivery.follow`；
- 用户自己的消息每次变状态，宿主事件日志写一条 `task-changed`（`change: "delivery"`，带 `deliveryId`），现有的事件桥照常推给手机。

**手机：**
- `task.input` 的回答里有 `deliveryId` 就记下，马上读一次 `delivery.get`；
- 每次因为事件重读快照时，没定下来的消息再读一次；送达、失败、不明、撤回之后不再读；
- 回执文字：“已排队：这一轮结束后发给 Agent”“已发给 Agent，等它确认收到”“已送达 · 插进了第 N 轮 / 开了第 N 轮”“没送达：…”“状态不明，去 Mac 上看”“已撤回”；
- 状态不明时不自动重发（沿用 Q-S4）。

**Mac：** 自己发的消息，插话的、或者等这轮结束才发的，送达后在消息下面写同样的“已送达 · 插进了第 N 轮 / 开了第 N 轮”，悬停看依据。空闲时直接发出去的不多写：它当然开了新一轮。

## Alternatives considered

**按时间推算进了哪一轮（送达时间落在哪个回合里）。** 没选：插话和新开一轮分不清，回合边界附近会算错。驱动自己知道当时有没有回合在跑。

**回合编号用驱动的回合 id 直接显示。** 没选：Codex 的 id 是一串字符，omp 是 `t3`，Claude 是 Aeroric 自己起的，用户对不上。用进度页的回合数，能在 Mac 上对照。

**手机定时轮询 `delivery.get`。** 没选：手机连着中继，轮询费流量；Mac 本来就推 `task-changed`，变了才读。

**点回执跳到会话里那一轮（计划里写了）。** 这一批没做：手机的会话页是最近 40 条消息，没有按轮的锚点，跳过去要先给 `session.messages` 加回合信息。等手机端目检时再看是否需要。

**投递状态变化推一种新事件，不借 `task-changed`。** 没选：手机收到 `task-changed` 本来就重读快照；加新事件名要两端都改白名单，得到的东西一样。

## Consequences

- 每条用户消息多 2–4 次 `task-changed` 事件，手机每次重读一次快照；消息不多，可以接受；
- 旧的投递记录没有 `turn`，界面照旧；
- 回合数以检查点为准：检查点之前就有的老会话，数字可能比真实回合少；
- Claude 在停止之后把排队消息开成新一轮的情况（1124e），回执会写“插进了”，那种情况本来就会被停下。

## Verification

- Rust：
  - `delivery::tests::a_delivered_message_says_which_turn_it_went_into`：插话的回执带回合，编号是已结束回合数加一；靠“回合开始”送达的记那个回合、开了新一轮；被拒的不记；
  - Codex 驱动 `a_delivered_message_is_receipted_by_codexs_answer`：插话回执是 `u1`、插话；
  - Claude 驱动 `claudes_echo_settles_a_delivered_message`：回合在跑时写入的，回显后记为插话；
  - 宿主 `session_live` 的投递用例：插话的 `delivery.get` 是第 1 轮插话，等这轮结束的是第 2 轮新开；别的任务读不到；
  - 协议夹具和 JSON Schema 加了 `turn`。
- Swift：
  - macOS：投递记录解码 `turn`；
  - iOS `CompanionTaskActionTests.testAMessagesReceiptFollowsItIntoItsTurn`：回答里的 `deliveryId` 触发读取，排队、送达的文字，快照后只重读没定下来的，旧消息的回答不覆盖新消息。
- 全量验证在 Mac mini 上跑，iOS 包单独跑；界面靠目检，手机部分要模拟器或真机。
