# Agent Note: 浏览器操作和桌面操作的参考调研：浏览器先做，合同自建、引擎借开源、经 aeroric_context 给四族

Status: implemented

## Problem

2026-12-04 owner 定了 Q-N5（[1122 落地方向](../../proposed/architecture/2026-12-04-new-addition-1122-direction.md) §4）：浏览器操作和桌面操作都要做，最好对齐 Codex 桌面端。硬要求三条：

- 不抢鼠标和前台；
- 接管由用户发起；
- 对外动作走现有审批。

动手前要先弄清三件事：Codex 是怎么做的；开源里有什么可借；Aeroric 现有的工具、审批、能力包能承接多少。

完整报告在仓库外：`/Users/macbook/Documents/Aeroric-research/2026-12-04-browser-computer-use/Aeroric-浏览器与桌面操作调研.md`。内容包括：

- 对齐目标；
- 四族 Harness 自带能力；
- 11 组参考项目的逐项结论（许可、活跃度、issue 痛点、能否后台、怎么接）；
- 方案对比；
- 14 个待定问题。

调研只读：没改代码，没跑 GUI 自动化，没装软件。

## Decision

2026-12-03 owner 采纳了报告 §7 Q1–Q14 的全部推荐，结论在路线 §9、§10（Q-N5a–Q-N5n）。实施分在 Trellis 父任务 `12-03-browser-computer-use` 下。浏览器部分已落地，见 [浏览器操作 v1](../feature/2026-12-04-browser-use-v1.md)；桌面部分也已落地，见 [桌面操作 v1](../feature/2026-12-05-desktop-use-v1.md)。

定下的做法：

1. 先做浏览器，后做桌面。
2. 合同自建，引擎借开源：
   - core 持有工作区、控制代次、站点和 App 授权、回执；
   - 宿主端口后面挂引擎：浏览器先 spike `agent-browser`（Apache-2.0），桌面先 spike 嵌入模式的 Cua Driver（MIT；它的 AGPL 部分不碰）；
   - 工具作为 Browser、Computer 两个条件组加进 `aeroric_context`，四族同一套。
3. 浏览器 v1 用 Aeroric 自管 profile 的无头 Chromium，画面经 CDP 推到中栏面板（实现时放在会话右侧辅助面板的“浏览器”标签）。用户点“我来操作”才接管，控制代次加一。v1 不接用户日常的 Chrome。
4. 桌面 v1 的授权给一个稳定签名的 helper App。语义动作优先；引擎做不到后台就拒绝，并出一张“要置前”的卡片，由用户点。
5. 不抢前台写成宿主守卫和验收监测：禁止 LaunchServices 启动和 HID 层事件；禁止有窗口的浏览器 `bringToFront`；每个动作前后比对前台 App、焦点、光标、桌面空间。
   - 2026-12-04 P0 spike 实测：无头实例里的标签必须激活才有画面和滚轮，激活不影响 macOS 前台，所以对无头实例放开。见任务 `12-03-bcu-browser-spike` 的 `research/p0-browser-spike.md`。
6. Aeroric 自己发起审批：对外动作挂起调用、发审批卡，不依赖 Harness 的权限模式。判定用“界面规则 + 专用确认动作”，审查模型以后再说。

Q12 的原则改动另见 [原生端在用户授权下执行](2026-12-03-native-executes-authorized-actions.md)。

## 调研核实的事实

细节和出处见报告。

- **Codex 的两项能力都是 MCP 服务器。** `openai/codex` 开源部分把 `node_repl`、`cua_repl` 和 `connector_openai_browser` 认作浏览器和桌面的连接器。每次调用经 `_meta` 下发模型自带的确认策略；另有审查模型（Guardian）按风险规则逐个审动作。授权表按站点（访问、下载、上传、完整 CDP）和 bundle id 配置。
- **授权对象是独立身份。** Codex 的系统授权给 “Codex Computer Use”。macOS 后台不置前的机制只有第三方逆向，有两种说法：
  - 辅助功能语义动作，加上让 App “以为自己是激活的”；
  - SkyLight 私有的 `SLEventPostToPid`。
  只用公开 API 时，投给非前台进程的事件会被丢弃，而调用照样报成功。
- **Harness 自带的能力不能当主路径。**
  - Claude Code 的 `computer-use` 要交互会话，工作时还会隐藏其他 App；Aeroric 按 SDK 方式驱动 Claude，用不上；
  - Codex 的两项只在桌面 App 插件里；
  - OMP 自带 puppeteer 的 `browser` 工具，接口和审批都是它自己的。
- **Aeroric 的现成承接点**：
  - `aeroric_context` 的每任务 token 和回调宿主执行；
  - `ToolScope` 和 MCP 注解；
  - 工具清单写原因；
  - `PermissionRequest` 审批卡和手机审批；
  - H6 能力包；
  - `external_protocols.rs` 里的系统权限模型（含 `UnstableSignature`）。

## Alternatives considered

**直接用 Harness 自带的浏览器和 computer use。** 最强的理由是零开发，Codex 那套又正是 owner 觉得最好用的。没选：

- 它不随 `codex app-server` 出来；
- Claude 的要交互会话、会隐藏 App；
- 四家不一致，审批和留痕都不归 Aeroric。

**能力包里挂现成的 Playwright MCP 或 Chrome DevTools MCP 当正式功能。** 最强的理由是 H6 已经支持，今天就能用。没选：

- 绕开 Aeroric 的审批和回执；
- Chrome DevTools MCP 接用户 Chrome 时，macOS 上有没解决的抢焦点 issue。

保留作开发调试通道和 spike 对照组。

**桌面先做，或两条线同时做。** 最强的理由是 owner 两项都要。没选：桌面要先解决稳定签名、私有接口和后台可靠性，第一次目检会和浏览器的问题搅在一起。

**只用公开 AX API 自建桌面驱动。** 最强的理由是没有私有接口随系统升级失效的风险。暂不选：Electron 和网页里的点击大多做不到后台，用户会频繁被要求放行置前。作为 owner 不接受私有接口时的退路（报告 Q4）。

## Consequences

- **浏览器**：P0 spike（任务 `12-03-bcu-browser-spike`）和浏览器 v1 都已完成。v1 没有用 agent-browser 做引擎，改成自写 CDP：spike 发现它会按角色和名字重新解析旧 ref。取舍见 [浏览器操作 v1](../feature/2026-12-04-browser-use-v1.md)。
- **桌面**：P0 spike（任务 `12-05-bcu-desktop-spike`）和桌面 v1 都已完成，引擎用了嵌入模式的 Cua Driver，授权给稳定签名的 helper App。下面三条风险的落地情况：
  - 后台机制：spike 实测原生 App 后台 72 步全部成功，Electron 和只有画布的 App 由 driver 结构化拒绝；私有接口的风险仍在，系统大版本升级后先跑 spike 套件再放行。
  - 签名：helper 用构建机上的长期自签证书签名，授权按 bundle id + 证书认，重建不丢。另外发现嵌在 Aeroric.app 里启动时屏幕录制读不到授权，改为装一份副本到数据目录再启动。
  - 执行原则：随浏览器 v1 已改（见 [原生端在用户授权下执行](2026-12-03-native-executes-authorized-actions.md)）。

风险：

- **后台机制没有官方说明。** 第三方逆向的两种说法有出入；SkyLight 私有接口可能随系统大版本失效。
- **签名影响授权。** 默认 ad-hoc 签名每次构建都变，辅助功能和屏幕录制授权会失效。不先解决稳定签名，桌面操作没法日常用。
- **执行原则要改。** `external_protocols.rs` 写的是“原生端不代上游执行”，做 Computer Use 后不再成立，要单独记笔记。
- **两项能力在 Aeroric 驱动方式下能不能用，是按文档推断的。** 指 `codex app-server` 和 Claude stream-json 模式。2026-12-04 spike 只读核实的结果：
  - app-server 0.169.1 的协议 schema 里，这两项只作为管理员策略字段出现，没有方法和事件，推断基本成立；
  - Claude 2.1.312 的 `--help` 没说 `--chrome` 和 stream-json 互斥，原推断“用不上”改为“未验证”。
- **参考证据的分量。** OpenCUA、mac-cua 星数很少，借的是设计，不是可靠性证据。
