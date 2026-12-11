# Agent Note: 别处加的项目要进到已开窗口的侧栏

Status: implemented

## Problem

目检 1210g 一开始就卡住了：测试项目 M5-Review-CU 是用 `aeroric-cli rpc project.open` 加进宿主的，宿主的 `project.list` 里已经有它，但开着的 App 侧栏和新会话的“选择项目”里一直没有。V1–V7 全部没测成。

原因：App 只在三种时候重新读项目列表：
- 自己做了项目操作之后；
- 连上宿主时；
- 事件日志被重置时。

别的客户端改了项目（CLI、手机、第二个窗口），宿主不发任何事件，App 也就不知道。

## Decision

宿主在 `HostServices::assemble` 收尾时给下面这些方法包一层：
- `project.open`、`project.open_ssh`
- `project.remove`、`project.update_meta`
- `project.link_folder`、`project.unlink_folder`
- `project.save_projects`

这些方法回 `Success` 后，往事件日志追加一条 `workspace-changed`（`{"method": …}`）。方法表和事件名在 `dispatcher.rs` 的 `WORKSPACE_CHANGES` 与 `WORKSPACE_CHANGED`。

App 的状态泵本来每秒读一次 `events.since`。现在一批事件里只要有 `workspace-changed`，就调用一次 `refreshWorkspace()`。

## Alternatives considered

- **App 切到前台时刷新**：做目检的 Agent 用后台方式操作，App 不一定会被激活；另一台设备改的也照样收不到。没选。
- **定时轮询 `project.list`**：每秒多一次整表读取，而改动很少发生。事件日志本来就在轮询，没必要再加一条。
- **在每个 handler 里各自追加事件**：七处要改，以后新增方法也容易漏。集中包一层，方法表一眼看全。

## Consequences

- App 自己做的项目操作会多刷新一次（先是自己的那次 `refreshWorkspace`，再是事件带来的一次）。两次都只是读列表，没有副作用。
- 失败的调用不发事件，只读的方法也不发。
- 以后新增会改项目的方法，要记得加进 `WORKSPACE_CHANGES`。

## Verification

- `dispatcher::tests::a_workspace_change_is_announced_in_the_event_log`：
  - 读方法和被拒的调用不进日志；
  - 成功的 `project.open` 进日志一条，事件名是 `workspace-changed`，数据里带方法名。
- 打包后照旧靠目检：在 App 开着的时候用 CLI 加项目，侧栏一秒内应出现。
