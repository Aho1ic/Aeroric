# Agent Note: 桌面操作 v1：嵌入的 Cua Driver，授权给稳定签名的 helper App，经 aeroric_context 给四族

Status: implemented

## Problem

Q-N5 定了桌面操作要做（路线 §10 Q-N5a–Q-N5n），硬要求和浏览器一样：
- 不抢鼠标和前台；
- 接管由用户发起；
- 对外动作逐次批准，不看 Harness 的权限模式。

桌面比浏览器多两道坎：
- **系统授权**：辅助功能和屏幕录制要给一个稳定的身份。主 App 默认 ad-hoc 签名，每次构建都会变。
- **后台投递**：只用公开 API 时，投给非前台进程的事件会被丢弃，而调用照样报成功。

P0 桌面 spike（任务 `12-05-bcu-desktop-spike`，报告在它的 `research/p0-desktop-spike.md`）在 Mac mini 上实测了嵌入模式的 Cua Driver（MIT，commit `687d1b6`）：
- 原生 App（计算器、文本编辑、Safari、AppKit、SwiftUI、WKWebView）的点击、输入、选择、滚动、菜单，后台 72 步全部成功并读回确认；前台 App、光标、Space 变化 0 次。
- Electron 的输入和滚动、只有画布的 Tk App 的点击：driver 结构化拒绝（`background_unavailable`），不会悄悄置前。
- 授权认“bundle id + 证书”：自签证书签的 helper 重建后授权仍在；ad-hoc 签名立即失效。
- bounded 模式加能力清单，能在 driver 层拒掉硬拒 App、全屏截图、`bring_to_front`、CDP、剪贴板。
- 后台快捷键（⌘H、⌘M）会报成功但没生效。

## Decision

完整设计在任务 `12-05-bcu-desktop-v1` 的 `design.md`，这里只记跨文件的契约和不变量。

- **分层**：
  - 协议 `aeroric-protocol/src/computer.rs`；回执等通用类型挪到 `actions.rs`，`browser.rs` 改成 re-export；
  - core `aeroric-core/src/computer/`：硬拒清单、R1 规则、代次和引用、能力清单生成、存储；
  - 宿主 `aeroric-host/src/computer/`：helper 客户端、cua-driver 的 MCP 客户端、引擎端口、服务；
  - MCP 工具在 `aeroric-cli/src/mcp_context.rs` 的 Computer 组；
  - helper App 在 `macos/AeroricComputerUse/`。
- **不变量**：
  1. 系统授权只给 helper App “Aeroric Computer Use”（`com.aeroric.computeruse`）。它用构建机上的长期证书 `Aeroric Local Signing` 签名，随包放在 `Aeroric.app/Contents/Helpers/`，但**启动的是宿主装到 `<data>/computer/` 的副本**：嵌在外层包里启动时，系统把屏幕录制算到 ad-hoc 签名的 Aeroric.app 头上，读出来永远是 false（2026-12-06 Mac mini 实测；同一个包拷到外面就是 true，辅助功能两边都是 true）。副本按签名清单和主程序判断是否换新，换新前先让旧 helper 退出；授权按 bundle id + 证书认，换副本不丢。cua-driver 由 helper 直接拉起（嵌入模式），这样才在 helper 的负责进程链里。
  2. 宿主用 `open -g -j` 启动 helper：全仓只有这一处允许 `open`，源码扫描测试钉住。目标 App 只用 driver 的 `launch_app`，它在后台启动、不激活。
  3. driver 一律 bounded 模式，能力清单由 core 按本任务已授权的 App 生成：
     - 不开 `desktop.display`；
     - 不列 `bring_to_front`、`get_desktop_state`、`clipboard_*`、`browser_*`、`agent_display`、`run_script`、`kill_app`；
     - 硬拒 App 永远不进清单。
  4. 投递一律后台。前台投递在 Cua 里归为“整个桌面的输入”，只认 `desktop.display`，按窗口放行做不到（切片 0 验证）。所以“需要置前”只在用户批准卡片后，另起一个临时 driver，执行一次那个动作就停掉。
  5. 对外动作只能走 `computer_act {action:"commit"}`：普通点击落在 R1 认出的提交类控件上会被拒，commit 一律挂起等用户批准；审批 id 前缀 `aeroric-computer:`，登记在 `HostApprovals`，回答交给桌面服务，不交给 driver（原则见 [原生端在用户授权下执行](../architecture/2026-12-03-native-executes-authorized-actions.md)）。
  6. 每个动作前后读树确认，没确认的记“状态不明”。
  7. 每次拉起 cua-driver 都关遥测和更新检查（`DO_NOT_TRACK=1`、`CUA_TELEMETRY=0`、`CUA_DRIVER_RS_UPDATE_CHECK=0`），状态目录放 Aeroric 数据目录。
  8. 目标 App 在前台（用户在用）时不发动作；锁屏时暂停。
- **构建**：cua-driver 按 `scripts/cua-driver-ref.txt` 钉死的 commit 在构建机上编好缓存（`scripts/native/build-cua-driver.sh`），`native:build` 只拷贝；证书由 `scripts/native/make-signing-cert.sh` 建在专用钥匙串文件里。
- **项目开关**“桌面操作”默认关（2026-12-08 改为默认开，见笔记 `2026-12-08-session-card-sprites-and-tools`）；不开时不启动 helper，不出工具。
- **光标浮层**（owner 2026-12-05：默认留着，能关）：全机一个开关，关掉时 `<data>/computer/no-overlay` 存在；宿主每次启动 driver 时读，“电脑”面板里切换（`computer.overlaySet`），环境变量 `AERORIC_COMPUTER_NO_OVERLAY=1` 强制关。用标记文件而不是数据库，是因为 `HelperPort` 在存储打开之前就建好了，读文件不用多一条接线。
- **“电脑”面板只看不操作**：画面是目标窗口每两秒一张的截图。用户要动手直接切到那个 App（这时 Agent 自动暂停，不变量 8），不在面板里转发输入；这和浏览器不同，浏览器是无头的，用户只能在面板里操作。
- **截图给 Agent**：`computer_observe` 的截图和浏览器一样以 base64 字符串放在结果的 `image` 字段，MCP 一侧统一附成 image 内容。
- **调 driver 的三条规矩**（2026-12-06 Mac mini 真 driver 回归里踩到，单元测试的假引擎没覆盖，已让假引擎照真 driver 的规矩拒绝）：
  - 后台动作不传 `delivery_mode`：driver 默认就是后台；bounded 模式下显式传，会被当成整个桌面的输入拒掉，`set_value` 也不认这个参数。只有置前临时引擎传 `"foreground"`。
  - 元素动作也带 `pid` 和 `window_id`：driver 按这两个参数认定输入范围，都不带就算整个桌面的输入。
  - 元素动作前不再读树：每读一次 driver 就换新快照，Agent 手里的引用当场作废。比较用的“动作前”取 Agent 最近一次 `computer_observe` 的树，读回时用同样的 `query`。

## Alternatives considered

**授权给 Aeroric.app 本身（嵌入在主 App 的负责进程链里）。** 最强的理由：少一个 App，用户只授权一次。没选：主 App 默认 ad-hoc 签名，每次构建授权都失效（spike 实测）；而且主 App 授权后，主 App 里所有代码都拿到了辅助功能。

**只用公开 AX 自建（AXorcist，MIT）。** 最强的理由：没有私有接口随系统升级失效的风险。没选：Electron 和网页里的点击大多做不到后台，用户要频繁放行置前；Cua 已经实测能覆盖原生 App，并对做不到的情况结构化拒绝。保留作退路（报告 Q4）。

**把 Cua 的独立 `CuaDriver.app` 装给用户，Aeroric 连它的 MCP。** 没选：授权身份是 Cua 的，不归 Aeroric 管；版本和遥测不受控。

**按窗口放行前台投递。** 想做，但 Cua 的能力清单表达不了（见不变量 4）。

## Consequences

**已验证：**
- 单元和场景测试（假引擎；假引擎照真 driver 的规矩拒绝不带 `pid`/`window_id` 的元素动作和过期的 `element_token`）：
  - core：硬拒清单、R1 规则、能力清单（不含 `display`、禁用工具、硬拒 App）、代次和存储；
  - 宿主服务 12 个场景（`service_tests.rs`）：项目没开时不出工具、硬拒不出卡片、App 授权四种选择、缺系统授权时不出卡片、普通点击落在发送上被拒而 commit 挂起 → 批准 → 已确认、commit 被拒、任何动作后旧引用失效、密码框只记不含内容的回执、目标 App 在前台或锁屏时暂停、置前卡片只在 Mac 上出且只执行一次、停止撤掉等待中的卡片并停掉 driver、源码扫描钉住前台和 `open` 只有那两处；
  - commit 的挂起不看会话的权限模式：服务里没有读权限模式的路径，不需要单独的 `full_access` 场景；
  - helper：副本只在新构建时替换（`install_helper`）；拉起 driver 时一定设上遥测和更新检查的环境变量（`HelperProtocolTests`）。
- 真 driver 回归（`aeroric-host/tests/computer_real.rs`，`#[ignore]`，只在 Mac mini 上手动跑）：spike 任务集加最小化，20 项全过；spike 的 `watch` 全程开着，前台 App、光标、Space 变化 0 次。SwiftUI 窗口级滚动没有生效，spike 里也一样，记为已知限制。
- owner 目检四轮（1205c–1205f，任务 `research/` 里有任务书，报告在仓库外的 `~/Documents/computer-use/`）。1205c 没测成：用户长期记忆里一条 10 月的旧规则让 Agent 拒绝动手，记忆替换后照常测。1205d 卡在测试环境：往轮留下了两个同名窗口。1205e、1205f 在真实界面上走通了（Codex 会话）：
  - 后台输入、按菜单保存、文件真的写进磁盘；
  - App 授权卡：本任务允许、总是允许（同会话不再问）、在设置里撤销后新会话重新问、拒绝；
  - 对外动作卡：批准一次和拒绝，卡上带动作前的截图，回执里的关键帧能看大图；
  - Terminal 硬拒不出卡片；
  - 用户在用目标 App 时，工具返回“用户正在用 TextEdit（它在前台），这一步先没发”，切走后重试成功；
  - 光标浮层开关、停止后 driver 全部退出、关闭项目开关后授权清空；
  - 前台采样里，文本编辑、计算器、helper、driver 只在测试主动切换的时段出现。

**已知缺口：**
- Claude Code、OMP、DSH 三族没有在真实界面上走成：目检时 Claude 上游返回 503 “No available accounts”，OMP 和 DSH 的第三方模型一发就失败。三族用的是同一个 `aeroric_context` 工具组，宿主一侧没有分族的代码，但没有实测。
- 手机审批没测；Electron 的置前卡片没在真实界面上走过（真 driver 回归里验证过拒绝和临时前台引擎）。
- 同名窗口分不清：窗口清单只有标题，`list_windows` 不给文稿路径。要分清得在 helper 里读辅助功能的 `AXDocument`，留到以后。
- 宿主拉 MCP 代理用的是包里那份 cua-driver（代理只转发，不执行工具），执行工具的 driver 是副本 helper 拉起的那份；进程列表里两份路径都会出现。

**风险：**
- **私有接口**：Cua 依赖 SkyLight，系统大版本升级后先跑 spike 套件再放行（Q4）。
- **Cua 只发 nightly**：固定 commit，升级当一次回归。
- **证书只在构建机上**：换构建机要迁移签名目录，否则用户要重新授权。
- **临时开 `desktop.display` 的置前 driver**：它在那几秒里能做全屏观察。宿主侧不给它全屏截图工具，只连一次，执行完立即停掉。
- **页面和 App 内容可能夹带对 Agent 的指令**：进上下文前加边界标记；对外动作要批准。
