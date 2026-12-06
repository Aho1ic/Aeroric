# Agent Note: 失败的回合在下一轮开始后仍显示失败

Status: implemented

## Problem

目检 1205d、1205e 在 OMP 和 DSH 会话里看到同一个现象：一轮失败后，标题写“失败，用时 0.1 秒”，回复区是空的；同一会话再发一条消息、新回合开始后，那一轮的标题变成“已完成”，回复区仍是空的。

根因分两层：

- **宿主的历史统计不知道这一轮失败了。** 会话页每一轮的标题来自 `session.history` 的 `stats.turns[].failed`，由 `transcript_stats` 从 Agent 自己的会话文件里读。Codex（`task_complete` 带 `error`）和 Claude（API 错误行）会把失败写进文件；OMP 的会话文件只有消息，DSH 的 `session.jsonl` 只有 `turn/start`、`turn/end`，都不写失败。宿主只把“没见过的结束状态”记到任务记录的 `unknownTurnEnds` 上（[A3](./2026-11-17-a3-unknown-turn-end-is-not-done.md)），普通的失败结束（`TurnEnded { reason: failed, rawStatus: 无 }`）没有记。
- **界面那一处“失败”是临时补的。** `LiveSessionView.markingFailure` 在“最后一轮、页面空闲、任务状态是 failed（`facts.lastTurnFailed`）”时把最后一轮标成失败。下一轮一开始，这三个条件都不再成立：任务变成 running，页面有了实时行，失败的那一轮也不再是最后一轮。标题于是回到统计里的“已完成”。

## Decision

**宿主把每一个失败结束的时刻记在任务记录上，`session.history` 据此把那一轮标成失败，不再依赖任务的当前状态。**

- 任务记录新增字段 `failedTurnEnds: [at, …]`（毫秒，宿主时钟），最多留 50 条。写入：`reducer::note_failed_turn_end`，经 `TaskService::note_failed_turn_end` 走单写者路径。
- `TaskServiceSink::update`（`aeroric-host/src/live.rs`）看到 `TurnEnded { reason: failed }`：
  - 带 `rawStatus` 的照旧记 `unknownTurnEnds`；
  - 不带的记 `failedTurnEnds`。
- `turn_outcome::mark_failed_ends` 把“`at` 之前最后开始的那一轮”标成 `failed`，同时清掉 `interrupted`、`unfinished`。已经是失败或已经有 `notRun` 的轮次不动，保留更具体的原因。`notRun` 不设：这一轮可能跑了很久才失败，不能一律说“没跑成”。
- 调用位置与 `mark_unknown_ends` 相同：`session.history` 组装统计（`services.rs`）、重跑读回合（`session_live_services/rerun.rs`）。顺序为：先 `grade`，再 `mark_unknown_ends`，再 `mark_failed_ends`，最后 `mark_restarts`。
- 界面的 `markingFailure` 保留。它只在宿主刚写完记录、页面还没重读历史的那一刻起作用；历史重读后，统计里已经带着 `failed`。

## Alternatives considered

**在 Swift 里记住失败过的回合。** 最强的理由是改动小，只动 `LiveSessionStore`：回合结束时把失败的那一轮记下来，标题按它画。没选：只在这一次打开的页面里有效，重开会话或在另一台设备上看，仍然是“已完成”。手机端和委派卡片读的也是 `session.history`。

**把失败也写进 `unknownTurnEnds`。** 最强的理由是不加新字段。没选：`unknownTurnEnds` 的每一条都会被分级成“没跑成 · 结束状态不明”，已知的失败会被说错原因；该字段的条目还要求带 `status` 和 `message`，语义不同。

**让 OMP、DSH 的统计从会话文件里猜失败**（例如有用户消息、没有任何回复、耗时很短）。最强的理由是不碰落盘格式。没选：猜不准，回复为空也可能是 Agent 真的只调了工具就结束；而且宿主手里本来就有确切的结束原因。

**按宿主的回合开始时刻对回合，避免错算到更早一轮。** 最强的理由是：失败发生在 Agent 写下这一轮之前时（例如启动即失败），“`at` 之前最后开始的一轮”会是上一轮已经正常结束的回合。没选，理由同 [B1-7](./2026-11-18-review-batch-1-core-gaps.md) 的取舍：宿主时钟和会话文件的时钟可能不一致（SSH 远程会话），按时间窗会漏掉真正的失败。界面原来的 `markingFailure` 在这种情况下也会标错最后一轮，本次没有让它变得更糟。

## Consequences

- **收益**：
  - 失败的回合在后续回合开始、结束、重开会话后都显示“失败”；OMP、DSH 与 Codex、Claude 的表现一致。
  - 实时界面和历史对同一轮的说法一致。
- **代价**：
  - 任务记录多一个字段。每次失败的回合结束都会多写一次记录、多一个修订号。
  - 50 条以前的失败回合会回到会话文件读出的状态（OMP、DSH 下是“已完成”）。
  - 失败发生在 Agent 写下这一轮之前时，会错算到上一轮，见 Alternatives。
  - 宿主写记录和客户端收到 `TurnEnded` 后重读历史之间有竞争：客户端先读到的话，下一次重读前这一轮靠 `markingFailure` 标出；下一轮开始后、结束前这段时间里可能仍显示“已完成”。
- **验证**：
  - core 单测 `turn_outcome::a_failed_turn_stays_failed_after_the_next_turn`：OMP、DSH 两种会话文件各两轮，第一轮失败、第二轮正常；只看会话文件时第一轮不是失败，标上 `failedTurnEnds` 后第一轮失败、第二轮不变；已有 `notRun` 的轮次保留原因；被停止且未完成的轮次改记失败；记录字段解析会跳过坏条目。
  - core 单测 `reducer::failed_turn_ends_are_kept_on_the_record`：追加、最多 50 条，后续 failed → running → done 的状态变化不清掉它。
  - host 集成测试 `a_failed_turn_stays_failed_in_history_after_the_next_turn`：假 Codex 先回一轮 `failed`、再回一轮 `completed`，会话文件里不写失败；`session.history` 的第一轮 `failed = true`、没有 `notRun`，第二轮不是失败。
  - 2026-12-06 写这篇时所在的机器没有 Rust 和 Swift 工具链，也连不上 Mac mini：改到的 Rust 文件只过了 `rustfmt --check`（stable 1.11.0），以上测试尚未编译运行，需要在 Mac mini 上用 `remote.sh` 跑。界面没有目检。
