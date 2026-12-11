# Agent Note: 电脑操作提速，加“完全权限”开关

Status: implemented

## Problem

用户反馈电脑操作“鼠标点得太慢、不连贯”，允许用激进一点的办法提速；另外要一个设置：电脑和浏览器操作全部不再询问，默认关，打开要二次确认。

一次点击原来要经过：
- 经 helper 查前台和锁屏；
- 动作前读一遍界面树（元素动作复用上次观察）；
- 发给 cua-driver，Agent 光标先滑到目标、点完再停一会儿；
- 固定睡 400 ms；
- 读回一遍界面树；
- 回复里写“旧引用失效，下一步先 computer_observe”，Agent 再花一个模型来回去观察。

慢的大头是最后一步的模型来回，其次是光标动画和固定等待。

## Decision

**提速**
- `DriverLaunch.arguments`：开着光标浮层时传 `--glide-ms 80 --dwell-ms 30`（cua-driver 0.73.1 的参数）。光标还画，但不再拖住每次点击。
- `Computers::execute`：固定 400 ms 改成先等 120 ms 读回；没看到变化再等 250 ms 读一次。
- `Computers::finish_action`：读回那次就是下一次观察。把它记成当前快照、更新 `last_tree`，回复里附上窗口内容和新快照号。Agent 拿着新引用直接做下一步，不用再调 `computer_observe`。

**完全权限**
- 设置键 `computer_browser_full_access`，缺省为关；RPC `agent.fullAccess.get` / `agent.fullAccess.set`（`session_live_services/full_access.rs`）。
- `FullAccessApprovals` 包在电脑和浏览器共用的 `Approvals` 外面。开关打开时不发卡，直接经该服务的 `HostResponder` 替用户回答：卡上有“本任务允许”就选它，否则选“允许一次”。回答记为 `fullAccess`，回执写“用户在‘完全权限’设置上批准”。
- 例外：付款（只能在 Mac 上批的提交卡）照旧发卡。置前虽然也只能在 Mac 上批，但不涉及钱，照样直接通过。
- 设置 › 浏览器与电脑 加“完全权限”卡片。打开时弹确认框，说明后果；关掉不用确认。

## Alternatives considered

- **用 macOS 屏幕共享（VNC）注入输入**：用户提议过。VNC 收到输入后，最终也是在本机合成同样的事件，比 cua-driver 直接发不快，还要开远程管理、另存凭据。慢不在注入那一层，没做。
- **默认关掉光标浮层**：最快，但用户会看不到 Agent 在点哪里。改成缩短动画，开关仍在设置里。
- **一次调用做多步（批量动作）**：能再省来回，但要改工具契约，审批和回执也要能按步拆开。这次先让读回直接可用，批量留到以后。
- **完全权限连付款也放开**：钱出去了收不回来，留一张卡。用户要全放开再说。

## Consequences

- `computer_act` 的回复变长（带整棵树），和原来再调一次 `computer_observe` 的量差不多，但少一个模型来回。
- 读回读了两次时，记下的是第二次的快照，和 driver 里最新的一致。
- 完全权限对所有项目生效，但项目自己的“电脑/浏览器”开关和硬性禁止的 App（钥匙串之类）照旧拦着。系统授权（辅助功能、屏幕录制）照旧要用户自己给。

## Verification

- `computer::service::tests::the_read_back_hands_over_fresh_refs`：动作回复里带新快照；旧引用仍然作废，新引用可以直接点。
- `full_access::tests::full_access_answers_every_card_but_payments`。
- `HelperProtocolTests`：开浮层时带 `--glide-ms 80`、`--dwell-ms 30`。
- 实际点击速度要在 App 里看，留给下一轮目检。
