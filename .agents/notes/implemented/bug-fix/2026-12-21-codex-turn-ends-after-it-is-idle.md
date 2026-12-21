# Agent Note: Codex 先把自己标成空闲，再说这一轮结束了；委派结果不再晚一轮回到主会话

Status: implemented

## Problem

2026-12-21 走 M5 第 4 步时（[主线笔记](../../proposed/feature/2026-12-04-mainline-cross-model-delivery.md)），Codex 主会话发起的委派晚了一轮才送回：

- 子会话 20:58 报告；主会话第一轮 21:04 结束；合并的 `[Aeroric 委派结果]` 没有送出去。
- 直到手机发来一句补充、那一轮 21:09 结束，结果才送出，主会话又多跑了一轮。

委派的约定是“全部结束、并且主会话空闲时合并送回；主会话忙时，等它的下一个 TurnEnded”（[委派笔记](../feature/2026-10-31-delegation.md)）。实际的做法是：

- `Delegations::on_update` 收到主会话的 `TurnEnded` 后，另开线程跑 `try_return`；
- `try_return` 用 `DelegationHost::idle` 判断主会话空不空，宿主的实现是 `!driver.snapshot().turn_active`。

Codex 驱动收到 `turn/completed` 后，顺序是：

1. 先把映射出的 `TurnEnded` 推给各个订阅方（`receive` 里的 `for update in updates`）；
2. 然后才清掉 `active_turn`。

委派的线程只要抢在第 2 步之前读快照，就会看到 `turn_active: true`，以为主会话还在跑。`pending_return` 留着，要等下一次 `TurnEnded` 才再试。

Claude、omp、ACP 三个驱动都是先清 `active_turn` 再推 `TurnEnded`，没有这个问题。

## Decision

Codex 驱动在 `receive` 里，先按回合信号改状态，再推更新。和 Claude 驱动的 `turn_result` 是同一个顺序。

- **回合开始：** 先写 `active_turn`，再推 `TurnStarted`，然后报“运行中”。
- **回合结束：**
  1. 先清 `active_turn`，记下 `idle_since` 和这一轮的结果（`settled`）；
  2. 再取消主线程上没回答的审批（`drop_pending`，子代理的照旧保留）；
  3. 然后推 `TurnEnded`；
  4. 最后报这一轮的状态：还有子代理的审批就是“等你输入”，否则是这一轮的结果。

**不变量：** 订阅方听到一轮开始或结束时，同一时刻读到的 `snapshot().turn_active` 已经和它一致。

顺序变了，有两处跟着变：

- 回合结束时被取消的审批，`PermissionResolved` / `PermissionSendFailed` 现在排在 `TurnEnded` 前面，和 Claude 一样。
- 回合结束时如果正好有主线程审批被取消，原来会先报一次“运行中”（`waiting_over` 看到 `active_turn` 还在），紧接着再报结果。现在不再报这一次多余的“运行中”。

## Alternatives considered

- **委派那边不查 `idle()`，`TurnEnded` 触发时直接送：** 最强的理由是只改一处，和驱动无关。没选：
  - `idle()` 还挡着别的情况：一轮结束后队列里马上开了新一轮（比如等这一轮结束才发的用户消息），这时送就成了插话；
  - 问题出在驱动违反了“听到结束时快照已经空闲”，其他三族都守着这一点，只修委派一处，下一个读快照的订阅方会再踩一次。
- **`try_return` 看到不空闲时过一会儿再试：** 能绕过去，但要选一个等多久，还掩盖了顺序问题。
- **只把 `TurnEnded` 挪到清状态之后，取消审批的顺序不动：** 改动最小。没选：这样 `drop_pending` 仍在 `active_turn` 还在时运行，多余的“运行中”还在，而且和 Claude 的顺序不一致。四族一致，排查起来更简单。

## Consequences

- Codex 主会话一轮结束时，等着的委派结果当场送回，不再等下一轮，也不会因此多跑一轮。
- 委派回传和投递队列都用 `!snapshot().turn_active` 判断空闲（宿主的 `HostDelegations::idle`、`HostDeliveries::idle`），在 Codex 上现在和其他三族一致。
- 回合结束时取消审批的那几条更新，在会话记录里的位置提前到 `TurnEnded` 前，和 Claude 的记录一样。

## Verification

- `codex::driver::tests::a_turns_start_and_end_are_seen_with_the_snapshot_agreeing`：
  - 用一个在收到更新时当场读快照的订阅方，核对 `TurnStarted` 时 `turn_active` 已为真，`TurnEnded` 时已为假；
  - 状态仍是“运行中 → 完成”两步。
  - 修之前 `TurnEnded` 是在同一个任务里、清标记之前推的，这个用例必然读到真。没有拿修之前的代码实际跑一遍。
- Mac mini 全量验证（2026-12-21）：Codex 驱动 34 个用例全过；Rust 4221 过 1 失败，fmt、contracts、Swift、打包、笔记和文档校验都过。
  - 失败的是 `agent_connections_services::a_test_message_goes_through_the_connection_with_its_key`，和这次改动无关。
  - 它是 `1fbc09a5`（连接测试检查工具调用）留下的：`passed` 改成要求每个协议都调用了工具，这个用例的假上游只回一次 pong，没跟着改。
  - 已随这次一起修好，见 [连接测试笔记](../feature/2026-12-12-connection-test-checks-tool-calls.md) 的 Verification。修完后这个测试文件的 8 个用例在 Mac mini 上全过。
