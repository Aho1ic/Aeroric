# 业务内核 aeroric-core

`core/crates/aeroric-core` 承载全部业务逻辑与对数据目录的写入。它不含 UI 类型，也不直接做平台 FFI 或 HTTP：卷探测、钥匙串、进程监管、网络等待都经端口由宿主实现。

## 模块

| 模块 | 职责 |
|---|---|
| `storage`、`storage_lock`、`location*`、`paths` | 数据目录 `~/.aeroric` 的租约、原子写、内容指纹、`runtime.json`、写者资格 |
| `projects` | 项目记录、身份归一（`ProjectTarget::identity_key()`）、分组名单 `project-groups.json` |
| `tasks` | 任务生命周期：`TaskService`、意图 `TaskIntent`、`OperationLedger`（`task-operations.json`）、崩溃对账、观察归约 |
| `runtime` | 运行注册表（`RunKey`）、`LiveRuns` 端口、杀进程目标 `KillTarget` |
| `agents` | 四族与自定义 Agent 的家族判定、启动参数（`launch.rs`）、托管 home、版本检测与升级 |
| `sessions` | 会话文件解析、发现、分页读取、续跑与导出；`sessions/live/` 是 Claude/Codex/omp 结构化驱动与 SSH 远程会话 |
| `terminal` | 原始字节流、控制租约、有界回放与退出结算 |
| `events` | 事件序号分配与发布的单一原子边界 |
| `agent_connections`、`settings`、`providers` | Agent 连接、模型目录与配置；应用设置；网盘 OAuth（PKCE + 回环） |
| `files`、`git`、`ide` | 文件服务、Git 全流程、IDE（LSP/DAP 进程由宿主管理） |
| `github` | GitHub：PR 链接解析、只发 GET 的读客户端、按项目存的 PR 快照和审查（D1）；用户发起的评论发布，带防重复标记（D2） |
| `connections`、`infrastructure`、`database`、`notebook`、`canvas` | SSH/SFTP 连接、Docker/端口/Conda、数据库、随手记、无限画布 |
| `extensions`、`adapters`、`operations` | skills/MCP/hooks/DSH 插件、外部 Agent 能力适配、Agent 安装/升级操作状态 |
| `schedule`、`todos` | 自动化规则（到点或有事发生时开会话）和运行记录；待办、交办与验收检查 |
| `metrics`、`maintenance` | 用量统计与索引；清理调度、周报、启动降级账 |
| `remote`、`local_router` | 手机远程连接的纯逻辑半边；本地路由 |
| `platform`、`storage_backends` | 平台特定实现（cfg 隔离）；18 种存储协议归一的文件操作 |

## 数据目录

| 文件 | 写者 | 说明 |
|---|---|---|
| `projects.json` | core | 项目记录 |
| `projects/<id>/tasks.json` | core | 任务记录；删空即删文件 |
| `project-groups.json` | core | 分组名单与顺序 |
| `task-operations.json` | core | 世代与未决认领的权威账本 |
| `runtime.json` | core | 写者 epoch/revision、内容指纹表、`volumeKind`；可丢弃 |
| `schedules.json` | core | 自动化规则、每条规则最近的运行、按事件触发的规则看到了哪里；读不出来时不覆盖 |
| `agent-homes/<family>/` | core/host | 托管 Agent home（omp 经 `PI_CODING_AGENT_DIR` 注入） |
| `github/<project>/<快照 id>.json` | core | PR 快照，每个 head 提交一份（D1） |
| `github/<project>/reviews/<id>.json` | core/host | PR 审查草稿：快照、审查会话、结论（D1） |
| `github/<project>/writes/<id>.json` | core | 发布到 GitHub 的草稿和每条评论的结果（D2） |

写入规则见 [写入基线](../../.agents/notes/implemented/architecture/2026-09-22-content-fingerprint-write-cover.md) 与 [写者资格](../../.agents/notes/implemented/architecture/2026-09-22-data-dir-writer-eligibility.md)。

## 自动化

`schedule/` 判断，宿主每 30 秒调一次 `Schedules::tick`，并实现 `ScheduleEnv`（任务记录、会话的轮次、额度、开会话）。一条规则按时间触发，或者带一个 `trigger`：会话做完、会话没跑成、有新提交（`schedule/events.rs`）。

- 事件从任务记录、会话文件和 git 里读，不用各家 Agent 的 Hook。会话看 `completedAt`，满 60 秒没有新的一轮才算；没跑成的等自动重试有了结果才算；还有后台命令或子 Agent 在跑的，等它们跑完，最多半小时。同一轮后来又接着做并结束，再算一次。提交认当前分支往前走；换过分支的，从 HEAD 记录里切过来的那一刻算起。
- 规则开的会话在任务记录上写 `scheduleRuleId`。它们，以及委派、审查、讨论的会话，不触发任何规则。它们在跑时，同一个 Git 仓库里（不管从哪个项目打开）的提交也不算，结束后重新记下当前位置；停下来等审批时没有在提交，用户的提交照算。
- 会话在做什么看驱动的 `activity()`：进程没了是 `NotOpen`，只等用户回答是 `Asking`，两者都不算在跑。
- 看到哪里先存盘，再开会话：宿主在两者之间退出时少开一次，不会重复开。
- 活跃时段、额度、上一次还在跑（选了补跑）、每天 24 个的上限推迟的事件合成一次补跑。
- 带 `trigger` 的规则，`repeat` 存一次性的 0 点，推迟的状态只存在 `events` 里，所以不认识这两项的旧版本不会运行它。

## 测试

`cargo test --manifest-path core/Cargo.toml --workspace`；集成测试在各 crate 的 `tests/`，共享夹具在 `core/crates/aeroric-core/tests/fixtures/`。测试使用隔离数据根与假 Agent，不碰真实 agent home。
