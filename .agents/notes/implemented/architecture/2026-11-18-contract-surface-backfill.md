# Agent Note: 方法名只写一处——由 Rust 方法表生成契约，宿主和客户端都和它比对

Status: implemented

## Problem

2026-11-17 全量审查交接单 B5-1：契约里的方法名和宿主对不上。2026-11-18 的提案是分三步补齐：先放宽扫描和正则，再出一份差异清单，然后分服务手写回填 `command-map.json` 和每个方法的 schema。2026-12-22 动手前重新核对，三步都还没做，而差距变大了：

- 宿主注册 719 个方法，`methods.schema.json` 发布 532 个，两边都有的只有 247 个。
- 发布的 532 个里有 285 个宿主根本没有：Tauri 桌面端的命令名（`dsh.*`、`extensions.*`、`terminal.run_task` 等），还有多写了一层前缀的 `notebook.notebook_*`。没有客户端、CLI 或脚本调用它们。
- 宿主有而契约没有的有 472 个；这里面 15 个在另外三份 DTO schema 里有。
- `command-map.json` 描述的桌面端源码已经删掉，核对它的 `inventory.mjs` 和 `host-coverage.mjs` 也在 2026-10-27 删了。
- `envelope.schema.json` 的方法名正则拒绝 48 个现行方法名。提案里的新正则仍然拒绝 `handshake`，不满足提案自己的验收标准。
- 契约正文和夹具教人调用 `terminal.run_task`、`terminal.cancel_task`、`terminal.complete_task`，宿主注册的是 `task.run`、`task.cancel`、`task.complete`。
- 客户端检查把 Rust 源码里所有带点的字符串都当成方法名（约 1475 个），客户端写 `terminal.run_task` 也能通过。

提案里另外几条也不成立：iOS 当时已经在扫描范围里；`notebook.sync_updated` 没有接线，标 pending 是对的；`checkpointChanged` 从来不在 `event-topics.json` 里。

## Decision

**方法名只写在 `core/crates/aeroric-protocol/src/methods.rs` 一处。契约由它生成，宿主、CLI、脚本和 Mac 端都由用例和它比对。不手写回填。**

### 方法表

- 每个方法一行 `(名字, Offer)`，按名字排序。`Product` 表示 App 的宿主（`aeroric-cli serve`）提供；`Injected` 表示只有拿到 `maintenance`、`adapters`、`lsp_server` 端口的宿主才提供，`serve` 不传这三个。
- 只有这两种：注册着但一定拒绝的方法不留在宿主里，也就没有第三种标记。总数会随功能变，2026-12-22 建表时 `Product` 678 行、`Injected` 20 行（`maintenance.*` 6 个、`ide.lsp_*` 里要语言服务器的 12 个、`adapters.capabilities`、`session.control`）。总数不写死在用例里。
- 表里没有读写分类和能力列：宿主、CLI、Swift 都不读它们。要给外部 MCP 分读写时再加列。
- 表记的是“有这个方法”，不表示它该留着。

### 宿主等于表

- `ServiceSet::method_names()` 给出宿主应答的全部名字。`aeroric-host/tests/method_table.rs` 装配两台宿主，两个方向都比：和 App 一样装配的，等于 `Product` 行；给齐全部端口的，等于全部行。它同时要求没有名字注册两次。
- App 的宿主装哪些可选服务，由 `HostWiring::product` 一个函数决定，`serve` 和这个用例都调它。会碰真机的两样（防睡眠、额度采样）是参数，用例传假的。
- 共用的测试装置 `tests/host_harness` 每起一台宿主也查一遍有没有漏登记的名字，所以漏一行会让很多用例一起变红，并写出名字。
- 产品代码里没有断言：App 打包的是调试版宿主，启动时断言失败等于 App 打不开。

### 契约等于表

- `export-schema` 按表生成 `methods.schema.json`，每行有 `name`、`offered`；另有 DTO schema 的 15 个方法带 `schema`，指向那份文件。DTO schema 描述了表里没有的方法，生成就失败。
- 方法名的正则是 `^[A-Za-z0-9_]+(\.[A-Za-z0-9_]+)*$`，接受 `handshake`。
- `idempotencyKey` 不再写“`mutating` 必填”：宿主只有 5 个 `context.*` 方法认这个键，契约里也没有读写分类了。
- `command-map.json` 只剩 `events` 一段还被生成器读取。

### 客户端是表的子集

- CLI 和 `scripts/native/*.mjs`：`aeroric-protocol/tests/client_names.rs`。首段是某个服务名的带点字面量，和调用处的第一个字面量，都要在表里。
- 手机经远程面转给宿主的 `HOST_METHODS`：`aeroric-core/src/remote/rpc.rs` 的用例。
- Mac 端：`ClientMethodNamesTests` 读 `methods.schema.json`。`AeroricKit` 和 `AeroricApp` 的调用处都查；`AeroricClient`、`AeroricProtocol` 里的带点字面量逐个查，9 个能力名和审批种类名列为例外。Mac 端写了、但 App 的宿主不提供的 8 个方法列成名单，多一个少一个都不过。
- 手机端调用的是远程面自己的名字，仍对照 Rust 源码。
- `pnpm native:check protocol` 加了两项：宿主方法表和 Mac 端方法名。

### 删掉的方法

2026-12-22 用户同意后，删掉 21 个怎么调都答 `UNSUPPORTED_CAPABILITY` 的方法。宿主对不认识的名字也答这个码，所以删掉只改变错误文字；除了宿主自己的用例，仓库里没有人调用它们：

- `connections.` 开头的 19 个 WSL 方法（`get_wsl_status`、`run_wsl_task` 等）；
- `maintenance.install_release_update`、`maintenance.restart_and_install_release_update`。

带 WSL 目录的旧任务和项目照旧能读，也照旧拒绝启动（`WorkingDirectory::Wsl`），这部分没有动。

另外约 175 个方法（数据库 95 个，其次是 IDE 和 git）没有找到界面、CLI 或脚本的调用者，但功能是好的，也有用例，`aeroric-cli rpc` 还能手动调用。它们留不留是产品决定，不算“死代码”。

### 同主题笔记审计

| 笔记 | 分类 | 处理 |
|---|---|---|
| [方法面](2026-09-22-rpc-method-surface.md) | 部分取代 | 原文保留；开头列出由本篇取代的几条，双向链接 |
| [A5 客户端的方法名以宿主为准](../bug-fix/2026-11-17-a5-client-method-names-follow-the-host.md) | 部分重叠 | “宿主是权威”不变；检查依据改成生成的契约，原地注明 |
| [审查 Batch 3–5](../bug-fix/2026-11-18-review-batch-3-to-5.md) | 上级交接单 | 只改链接 |
| [B6 产物登记](../feature/2026-11-19-b6-artifact-registry.md) | 无关决定，一处事实过时 | 原地改：`artifacts.*` 已在契约里 |
| [终端回放与租约](2026-10-02-terminal-replay-and-lease.md) | 无关决定，一处事实过时 | 原地改：能力由握手应答通告，不写在方法上 |
| [事件 topic](2026-09-22-event-topic-namespace.md) | 无关 | 不动；事件表有同样的漂移，见 Consequences |

## Alternatives considered

**按原提案分服务手写回填。** 最强的理由是每个方法的参数和返回都进契约，回填时还能逐个问“该不该留”。没选：照现有三份 DTO schema 的写法，每个方法约 28 行 Rust，四百多个方法约 13,000 行，运行时没有人读；而且它挡不住下一个忘记登记的新方法。参数形状由宿主各服务的用例和 Swift 解码用例管；有外部读者的面（如 `session.live`）再写 schema。

**继续以 `command-map.json` 为来源，给它补行。** 最强的理由是能力门控、别名和旧命令出处都已经记在里面。没选：必填列（源码位置、可达性）指向已经删掉的程序；它的推导规则会造出 `notebook.notebook_x` 这种宿主没有的名字；那些语义没有人读。

**写脚本扫描宿主的注册点。** 最强的理由是不用另外维护一张表。没选：注册有字面量、常量、四种宏和五处循环，换一种写法就会静默漏掉；`host-coverage.mjs` 就因为这个要求注册名一律写成字面量，后来被删了。

**由宿主用例直接写出一份金样文件，不要表。** 最强的理由是名单必然和宿主一致。没选：契约会有第二个生成器，而且宿主多出一个方法时，只要重写金样就过了，没有人需要看一眼。

**每个注册点都用类型化的方法常量。** 最强的理由是编译期就能发现漏登记。没选：要改 700 多处注册，换来的只是把“用例变红”提前到“编译不过”。

**在 `HostServices::assemble` 里断言没有漏登记的方法。** 最强的理由是每台宿主都会查，不靠哪个用例想得起来。没选：`pnpm native:build` 打包的是调试版 `aeroric-cli`，断言在用户的 App 里也会触发，漏一行就让 App 起不来。检查放进共用的测试装置，覆盖面相近。

## Consequences

- **收益**：
  - 契约、宿主和客户端的方法名由用例保证相等；新增一个方法是宿主注册加表里一行，再跑一次 `pnpm native:contracts --write`。
  - 夹具和契约正文里的方法名都是宿主真有的（`unknown.json` 里故意写错的那一个除外，生成器会查它确实没有）。
  - `export-schema` 少了约 460 行；写死的 532、109、77、32、21、120、59 这些计数没有了。
- **代价**：
  - 从契约里去掉 285 个宿主没有的名字、109 条别名、读写分类和能力列，按 [方法面](2026-09-22-rpc-method-surface.md) 的规矩算协议变更。线上的帧没有变，也没有客户端用过它们。
  - 只查名字，不查参数和返回的形状。
  - Swift 里拼出来的名字（`"discussion.\(action)"`，`pause`、`resume` 等五个动作）查不到。
  - `serve` 如果绕过 `HostWiring::product` 自己改装配，用例看不出来。
- **还没做**：事件表有同样的漂移，宿主发的 `task-changed`、`decision-needed`、`workspace-changed` 不在 `event-topics.json` 里。`command-map.json` 要等事件表也换成 Rust 表以后才能删。

## Verification

2026-12-22，Rust 在构建机上跑，Swift 在 MacBook 上跑：

- `cargo test -p aeroric-protocol -p aeroric-host -p aeroric-cli`：771 过，0 失败，3 个忽略。`aeroric-core` 只跑了 `remote::rpc` 的 4 个。
- Clippy（1.97.0，`--all-targets`，整个 workspace）没有告警；改过的 Rust 文件 `rustfmt --check` 通过。
- `swift test --filter 'ClientMethodNamesTests|ProtocolGoldenTests'`：3 + 20 过。金样套件仍是 20 个用例，地板没有动。
- `pnpm native:check protocol`：六项里五项在构建机上通过；`contracts-free-of-local-state` 要用 `rg`，构建机没有装，把同样的四条命令在 MacBook 上单独跑过，结果符合要求。
- 反向验证（在构建机的副本上改，改完还原）：
  - 删掉 `canvas.boards.create` 一行：`method_table` 两个用例、`project_list_services` 三个用例都失败，写出这个名字；`contracts.mjs --check` 和 `protocol_roundtrip` 也失败。
  - 加一行 `canvas.boards.nope`：`method_table` 失败，写出“表里有、宿主没有”。
  - CLI 里 `project.open` 改成 `project.opne`，`stress.mjs` 里改成 `projct.load_projects`：`client_names` 两个用例失败，写出名字和文件。
  - `NotebookClient.swift` 改回 `notebook.rag.search`，`LiveSessions.swift` 改成 `tdo.save`：`ClientMethodNamesTests` 两个用例失败，写出名字和文件。
- 删掉 21 个方法之后：契约重新生成；`aeroric-protocol` 全部用例、`method_table` 2 个、`maintenance_services` 7 个通过。
- 2026-12-23 `remote.sh verify` 全量通过（Rust 4332 个，Swift 和 iOS 全部套件，Clippy 1.97.0）；打包后的 App 对删掉的 `connections.run_wsl_task` 答 `UNSUPPORTED_CAPABILITY`。
