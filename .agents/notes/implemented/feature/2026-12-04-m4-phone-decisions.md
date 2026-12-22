# Agent Note: 主线 M4：宿主汇总“有事要你决定”，手机能验收、发出审查意见、预览交付物，并收到提醒

Status: implemented

## Problem

主线“跨模型交付走通”（[主线笔记](2026-12-04-mainline-cross-model-delivery.md)）的第四段：手机只在需要你决定时提醒，你在手机上就能决定。

动手前（`main@41897d7a`）的情况：
- 手机能看任务、发消息、答审批（`task.respond`），审批随任务列表一起来；
- 委派验收待确认（`awaitsAcceptance`）只在 Mac 的 Swift 里算，Mac 的“需要我处理”也不列它；
- 审查要你定由宿主的 `review.attention` 给出，只含升级和拒绝阻断，不含“先别自动发”时等你发出的意见；
- 远程接口没有验收、审查、交付物的方法；
- 推送只有完成、失败、等审批三种。

## Decision

**宿主汇总：`attention.list {}` → `{items}`。**
- 每项有 `id`、`kind`（`approval` `question` `acceptance` `review`）、`taskId`、一行 `summary`，以及请求 id、委派卡或审查卡；
- 审批和提问取自每个打开的会话驱动；
- 验收的判断从 Swift 搬到协议：`DelegationCard::awaits_acceptance`，子会话已报告、有未核的或通过后变旧的条款；列之前先按父任务重算一次条款状态（`refresh_acceptance`），手机标了“通过”下一次就不再列；
- 审查用 `ReviewCard::waits_on_user`：原来的 `needs_user`（升级，或结束时阻断被拒），加上 `waitingSend`；
- `id` 由协议里的 `acceptance_id`（委派 id 加上还没定的条款）和 `review_id`（会话、审查、轮次）生成：同一件事 id 不变，新的一轮或又变旧的条款是新的一件。

**Mac 的“需要我处理”：** 每 5 秒读一次 `attention.list`。
- 验收项并进“委派要你定”；
- 审查行改用它的审查项（多了等你发出的意见）；
- 旧宿主没有这个方法时，审查照旧读 `review.attention`；
- 其他十几种暂时仍由 App 自己算。

**提醒：** 宿主的会话汇入点（`TaskServiceSink`）看到委派卡或审查卡开始等你时，按 `id` 写一条 `decision-needed` 事件，同一个 `id` 只写一次（重启后还在等的会再写一次）。
- 事件桥把它转给手机，手机重读快照和列表；
- 推送平面把它变成新的推送种类 `decision_needed`（“有事要你决定”）：载荷照旧只有种类、事件序号和由任务 id 摘要出的合并键，没有标题、项目名、路径（沿用 AP6 的白名单）。
- 这一种要发送端认识：`remote-protocol` 和 `remote-push` 一起改了，自托管的发送端要重新部署才会推；没部署前这一种推送失败，其他种类不受影响。

**远程接口：**
- 读：`attention.list`、`artifacts.list`、`artifacts.read`；
- 写（带 `commandId` 的命令，同一条只执行一次）：`checkpoint.setObligation`（只收 `passed` / `failed`）、`review.send`、`review.retry`；
- 只放行列在 `HOST_METHODS` 里的方法；参数重新拼成宿主要的样子（手机发来的还带 `commandId`、`hostEpoch`、`projectId`，宿主拒收不认识的字段）；
- `artifacts.read` 按 256 KB 一段读；宿主回答外面的 `content` 一层在这里拆掉，手机读到的就是那一段（见 [修复笔记](../bug-fix/2026-12-22-phone-reads-a-deliverable.md)）；整份超过 4 MB 的回 `ARTIFACT_TOO_LARGE: … 到 Mac 上看`；
- 能力表加 `attention.decide`、`artifacts.read`。

**手机：**
- 任务页“待审批请求”下面一块“有事要你决定”，审批仍在原来那块，这里不重复；
- 验收：每条没定的条款“通过 / 未通过”；子会话的交付文件是按钮，点了一段段读完写进临时目录，用 Quick Look 打开；
- 审查：列前三条意见，等你发出时有“发给写代码的会话”；升级到你的写“在会话里回复写代码的 Agent，或到 Mac 上处理”；
- 每个决定下面写“正在… / 已… / 没能…：原因”，成功后重读列表；
- 快照、`decision-needed` 事件之后都重读列表。

## Alternatives considered

**手机自己拼列表。** 最强的理由是不动宿主。没选：验收的判断本来只在 Swift 里，手机还得再写一份，迟早对不上（backlog §2.2 第 2 条）。

**把 Mac 的“需要我处理”全部搬到宿主。** 没选：十几种里有些靠 App 自己的状态（自动重试、导入、待办），一次搬完风险大；先搬主线用的三种。

**审查在手机上逐条采纳或拒绝。** 没选：Mac 上也没有这个动作，采纳与否是写代码的会话回答的；手机能做的和 Mac 一样：发出意见、在会话里回复。

**复用“等审批”的推送种类。** 最强的理由是发送端不用重新部署。没选：通知文字会说“有审批在等”，用户点开找不到审批；新种类只多一个枚举值。

**交付物不设上限，手机想看多大都行。** 没选：经中继一段段传，几十 MB 要很久，还耗流量；4 MB 够看文档、PDF、截图。

**按设备授权读交付物（计划里写了）。** 现在没有按设备授权的机制：配好对的手机都能读项目文件，交付物按同样的边界。以后加设备权限时一起管。

## Consequences

- Mac 的“需要我处理”多了委派验收待确认和等你发出的审查意见；
- 每 5 秒的轮询多一次 `attention.list`，验收候选会触发一次条款重算（要读 git）；
- 发送端不升级时“有事要你决定”推不出去，日志里记一次失败；
- 审批同时出现在 `attention.list` 和任务列表里，手机只在原来的地方显示。

## Verification

- Rust：
  - 协议 `a_reported_delegation_with_open_criteria_awaits_acceptance`、`a_review_waits_on_the_user_when_it_stopped_or_holds_findings`；
  - 宿主 `live::decisions::a_card_waiting_on_the_user_is_said_once`、`session_live` 的 `nothing_waits_on_a_quiet_host`；
  - 远程 `a_phones_decision_reaches_the_host_with_only_what_it_takes`、`a_deliverable_reaches_the_phone_as_its_slice_up_to_the_limit`；
  - 推送 `a_decision_event_pushes_decision_needed_without_its_content`；`remote-protocol` 的种类名测试。
- Swift（iOS）`CompanionAttentionTests`：
  - 列表解码；验收和审查各发出什么命令，回执文字；成功后重读；列表读不到时写原因；
  - 交付物分两段读完写成文件；太大时写 Mac 给的原因。
- 全量验证在 Mac mini 上跑，iOS 包、`remote-protocol`、`remote-push` 单独跑；手机界面要模拟器或真机目检。
