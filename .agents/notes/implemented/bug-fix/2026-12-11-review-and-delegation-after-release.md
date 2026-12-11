# Agent Note: 宿主重启或会话进程释放后，审查请求和委派卡照样能用

Status: implemented

## Problem

目检 1211a 发现两处：

- 点“请人审查”，提示“这个会话还没有可审查的改动”。可作者会话明明改过文件，上一轮 astra 的审查也没看到任何文件（覆盖 0/1）。
- 新委派已经回报，自动验收 1/1 也通过了，还没发回主会话，可作者会话正文里没有它的卡片，只在“进度 › 委派”里有一行。

原因：
- “上一个改了文件的回合”（`ReviewLoop.last_diff`）只存在内存里，宿主在 15:30 重启过，就没了。磁盘上的审查记录其实存着上一轮审过的改动，只是请求审查时没有去读。
- 宿主把委派卡的变化写进父会话的更新日志。父会话的进程空闲后被释放，日志就没了，变化写不进去。页面只在打开或重新同步时读一次卡片。审查卡早就因为同样的原因加了定时补读（`followReview`），委派卡没有。

## Decision

- `ReviewLoop::request`：内存里没有上一次的改动时，就用磁盘上上一轮审查记下的回合和改动，再审一次。
- `LiveSessionStore.followDelegations`：页面空闲时每 4 秒读一次 `delegation.list`，用 `LiveSessionModel.syncDelegation` 合并：
  - 已显示的卡片换成新内容；
  - 没显示、但还要用户处理的卡片补进来。

## Alternatives considered

- **把 `last_diff` 也存盘**：改动的文件清单和统计本来就随审查记录存着；另存一份，两份还要保持一致。
- **委派卡变化时把父会话的日志拉起来**：日志跟着会话进程走，为了一张卡片拉起进程不值得。轮询的接口只读内存，开销很小。

## Consequences

- 重启后重新审查的，是上一轮审查过的那个回合，不是更新的回合。更新的回合只有在宿主活着时才会被记下。
- 页面开着时，每 4 秒会多读一次委派列表。

## Verification

- `review::tests::a_request_after_a_restart_reviews_the_last_round_again`。
- `DelegationTextTests.testACardReadFromTheHostShowsAndUpdates`。
