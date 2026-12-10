# Agent Note: 浏览器操作 v1：Aeroric 自己的无头 Chromium，自写 CDP，经 aeroric_context 给四族

Status: implemented

## Problem

Q-N5 定了浏览器操作要做（路线 §10 Q-N5a–Q-N5n），硬要求是：
- 不抢鼠标和前台；
- 接管由用户发起；
- 对外动作逐次批准，不看 Harness 的权限模式。

P0 spike（任务 `12-03-bcu-browser-spike`，报告在它的 `research/p0-browser-spike.md`）测下来，有三件事决定了实现方式：

- 无头 Chromium 全程不改变 macOS 前台、窗口、光标、Space（0 次）；但工作标签必须在浏览器内部处于激活状态，否则没有画面，滚轮会卡住；
- agent-browser 按角色和名字重新解析旧 ref，会点中页面换上来的同名危险按钮；
- daemon 被杀后 Chromium 会遗留。

## Decision

完整设计在任务 `12-03-bcu-browser-v1` 的 `design.md`，这里只记跨文件的契约和不变量。提交：`9f4ea2e8`（功能）、`6c4ad5e3`（分块暂存修正）、`d07878e2`、`cb9540f0`（两轮目检的修复）。

- **分层**：
  - 协议 `aeroric-protocol/src/browser.rs`；
  - core `aeroric-core/src/browser/`：工作区、控制代次、站点授权、R1 规则、回执，都能单测；
  - 宿主 `aeroric-host/src/browser/`：CDP 引擎、守卫、进程管理、服务方法；
  - MCP 工具在 `aeroric-cli/src/mcp_context.rs` 的 Browser 组。
- **引擎**：自写 CDP，用已有的 `tokio-tungstenite` 0.24 直连 DevTools WebSocket，不加新 crate。快照的紧凑文本格式和“只列可交互元素”借 agent-browser（Apache-2.0），源文件里写明出处。
- **不变量**：
  1. Chromium 只以 `--headless=new` 由宿主直接 spawn，独立进程组；不经 `open` / `NSWorkspace`。
  2. ref 绑定 `backendNodeId`、快照 id 和控制代次；任何一次动作之后，旧快照的 ref 全部失效；节点不在了，或者角色、名字变了，返回 `Stale`。
  3. 对外动作只能走 `browser_act {action:"commit"}`。普通 `click` 落在 R1 认出的提交类控件上会被拒绝。commit 一律挂起等用户批准，不看 `LivePermission`。
  4. Aeroric 自己发起的审批用 `PermissionRequest`，id 前缀 `aeroric-browser:`；`session.respond` 见到这个前缀就交给浏览器服务，不交给 driver。
  5. 动作之后读回确认：页面稳定后比对 URL、DOM 变化计数、快照差异，没变化记“状态不明”。
  6. 每个动作一条回执；密码类字段只记 `redacted`。
- **项目开关**“浏览器操作”默认关（2026-12-08 改为默认开，见笔记 `2026-12-08-session-card-sprites-and-tools`）；不开时行为和以前完全一样。
- **实现时的取舍**：
  - **面板位置**：放在会话右侧辅助面板的“浏览器”标签，和“文件”“改动”并列，只在显示时拉画面。
  - **项目设置**：开关、授权列表、阻止清单放在面板里（项目没有单独的设置页）。
  - **浏览器来源**：用系统里已装的 Chromium 系浏览器的可执行文件（或 `AERORIC_CHROMIUM`），profile 是 `<data>/browser/profiles/<项目>`，不碰用户日常的数据。
  - **下载**：默认拒绝，只告诉 Agent、记回执。
  - **“总是允许”**：手机只有三个选项；Mac 的第四个选项走 `browser.decide`。
- **面板跟上页面**（两轮目检后补的）：
  - 面板的 store 由 `BrowserPanelHost` 用 `@State` 持有，同一个会话始终是同一个对象；工作区每秒刷新一次。原来在父视图 `body` 里现建，轮询的和显示的不是同一个对象（目检 1205a）。
  - 当前页的网址和标题由 `Engine::refresh_page_info` 现读：打开页面后、动作之后、面板拉画面时（每秒最多一次）。原来只在快照里记，Agent 没看快照时面板上方停在上一页（复检 1205b）。

## Alternatives considered

**agent-browser 做 sidecar。** 最强的理由：快照、iframe、shadow DOM 现成就有，工作量小。没选：
- ref 的重新解析是安全问题；
- 进程不归宿主管；
- 画面和接管本来就要直连 CDP。

这样会有两套状态来源（spike 报告“引擎选择”一节）。

**用 `chromiumoxide` crate。** 能省掉 CDP 类型定义。没选：
- 要加一个大依赖；
- v1 只用到十几个 CDP 方法，手写 JSON 更好控制，守卫也直接按方法名过滤。

**新开一条审批通道，不复用 `PermissionRequest`。** 没选：Mac 和手机的审批卡、Needs You、推送都已经认 `PermissionRequest`，复用才能一处改、两端都能批。

## Consequences

**已验证：**
- 宿主场景测试（假引擎，18 个）：
  - 站点授权四种选择；
  - commit 挂起 → 批准 → 已确认；
  - commit 被拒；
  - 过期 ref 被拒；
  - 接管让在途动作作废；
  - `full_access` 下 commit 仍然挂起；
  - 普通 click 点到提交按钮被拒；
  - 付款类不能在手机上批；
  - 密码不进回执；
  - 页面不经 Agent 打开就变了，面板也跟上。
- 真引擎回归（`aeroric-host/tests/browser_real.rs`，`#[ignore]`，只在 Mac mini 上手动跑）16 项全过，覆盖 iframe、shadow DOM、新标签、事件被吞、被遮挡的按钮、接管后输入中文。前台、焦点、光标、Space 变化 0 次。
- owner 目检 1205a 和复检 1205b，在真实界面上走通了：
  - Codex：站点授权、提交审批（带截图）、回执和关键帧、接管登录、停止、删除关键帧；
  - DSH：拒绝提交；
  - 两轮都没有出现无头实例的前台或窗口。

**已知缺口**：
- **Claude Code**：“总是允许 → 再访问不问 → 撤销 → 再问”只有单测，真实界面没走成。两轮都被模型网关挡住：模型名对不上，后来又报 503。
- **OMP**：没在真实界面跑通。第三方模型零步就失败，和浏览器无关。
- **手机**：手机审批和“付款类只能在 Mac 上批”没在模拟器或真机上测。
- **下载**：没有“请用户批准下载”的卡片。
- **Chromium**：不自带，依赖系统已装的 Chromium 系浏览器。

**风险**：
- 自写快照对复杂页面（大量 iframe、canvas 应用）的覆盖率不如成熟引擎。用 spike 的页面做回归；覆盖不了的页面，Agent 可以请用户接管。
- 页面内容可能夹带对 Agent 的指令：进上下文前加边界标记；对外动作要批准。
- 关键帧和回执占盘：30 天清理，宿主启动时执行。
