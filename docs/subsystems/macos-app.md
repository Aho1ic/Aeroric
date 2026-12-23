# macOS App

SwiftUI 应用，Xcode 工程由 XcodeGen 从 `macos/project.yml` 生成（`.xcodeproj` 不入库）。最低部署 macOS 14.0；macOS 26 起的 Liquid Glass 用 `#available` 门控。

## 结构

| 路径 | 内容 |
|---|---|
| `macos/AeroricApp/Sources` | App 入口、菜单、`AppServices`（装配客户端与宿主监管）、任务工作区、结构化会话 |
| `macos/AeroricKit/Sources/AeroricProtocol` | 线协议的 Swift 类型（与 `contracts/native/v1` 对齐，`ProtocolGoldenTests` 核对） |
| `macos/AeroricKit/Sources/AeroricClient` | `HostConnection`（UDS）、`HostSupervisor`、`RequestRegistry`、`EventReducer`、各服务客户端 |
| `macos/AeroricKit/Sources/AeroricUI` | 各工作面界面；`Design/` 是设计原语（`NativeSelection.swift`、`GlassPanel.swift` 等） |
| `macos/AeroricUITests` | XCUITest（UI 自动化暂停中，不运行） |
| `macos/SandboxProbe` | 沙盒可行性探针 |

## 界面规则

- 导航：分组侧栏，见 [分组侧栏](../../.agents/notes/implemented/feature/2026-10-23-grouped-sidebar-navigation.md)。
- 项目首页：侧栏点项目名打开，写目标、要你处理、进行中、最近成果；中间两段是“任务”页的行（`WorkBoardView.Embed`），见 [项目首页](../../.agents/notes/implemented/feature/2026-12-22-project-home.md)。
- 相邻互斥选择用系统选择态或 `NativeSelection.swift` 的封装，新变体加在那里。
- 用语义色与既有设计原语；尊重减少透明度、增强对比度、减少动态效果。
- 颜色从 `AeroricColor`（以及 `AeroricHue`、`WorkLook`）取，取值都在 `AeroricPalette`：按外观设置里的对比度和配色变化，默认配色的取值由 `AeroricPaletteTests` 钉住。在 `body` 里读，不存进 `static let`，也不在 `Canvas` 闭包里才读；要不要按高对比度画用 `ColorSchemeContrast.isHigh`。见 [对比度和配色](../../.agents/notes/implemented/feature/2026-12-22-appearance-contrast-and-presets.md)。
- 多行输入框用 `SteadyTextEditor`，不用 `TextEditor`（后者会清掉输入法正在组的字）；按钮读它的文字去保存或提交前先调用 `finishComposing()`，见 [其余输入框里的组字](../../.agents/notes/implemented/bug-fix/2026-12-22-input-method-remaining-fields.md)。
- 界面不拼 Agent argv、不解析会话 JSONL、不直写共享数据；全部经 `AeroricClient` 调宿主。
- 新界面或大改的界面由用户在签名构建上审批，见 [逐屏审批](../../.agents/notes/implemented/process/2026-10-23-screen-approval-by-signed-build.md)。

## 扩展页

侧栏“扩展”（`ExtensionsPage`，`AeroricUI/Extensions/`）按种类分四个标签，选中的标签记在本机；设置 › 技能与扩展的四行各打开对应的标签，Agent 配置右上角有一个链接。一样东西只在一个标签里管。

四页共用 `ExtensionBoard`（灰底、卡片或胶囊行、右侧详情）、`ExtensionPanel`（详情）和 `ExtensionArt`（按名字选图标）。列表只写名字、一句话和状态，其余在详情里；规则在标题旁的 ⓘ。

- **技能**（`SkillWall.swift`，`skills.catalog`）：卡片墙，按内置、记忆沉淀、插件、用户目录、Claude Code 插件五种来源分架，可以只看一种。同一个技能、同样内容在几个目录里的合成一张。详情里写各家怎么叫它；某一家没有时写明原因。内置技能的开关在“Agent 配置 › 技能”。
- **MCP 服务器**（`ServersTab`，`packs.*`）：每个服务器一行，写用途（没写的写运行的程序，参数里可能有密钥，点开才列）、状态和四家 Agent 的 logo。读不了的文件夹在这里和“插件”里都写出来。用户自己的能编辑、停用、删除；插件带来的在“插件”里管。
  - 添加：填写（本机命令或网址）、粘贴 JSON、从 Claude、Codex 或项目带进来；“常用”（`ServerIdeas.swift`）点一下填好表单。带进来的共用一张勾选单，密钥打码，加不了的写明原因；粘贴的默认勾上，从文件读来的由用户勾。填写时名字不分大小写地查重，环境变量有读不懂的行、或打了码的值换了名字，都不保存并写明原因。
  - 测试：点了才跑，行上写几个工具或没连上，详情里写工具名、用了多久、停在哪一步和最后几行报错；能取消。结果只留在内存里，改过或撤销确认的服务器不留旧结果。
  - 网址类：密钥单独一格，其余请求头每行一个；值存在凭据库里，页面只说“已保存”，换了主机要重新填。
  - 在哪些项目里用（`ProjectScope.swift`）：所有项目，或勾选几个；服务器、Hook 和插件共用这个控件。只给部分项目的，行里写“只在 N 个项目”。
  - 没确认来源的不能测试，先看它要运行的全部命令、环境变量和要连的网址再确认。
- **Hook**（`HooksTab`，`extensions.hooks`）：一个文件里的一条命令一行（`HookLine`），画成从会话开始到结束的线，停在它运行的时机；空心是没有会话会跑，半满是有的时机跑。能力包的 Hook 宿主按 Claude、Codex 各列一次，合成一行。自己添加的（`HookForm`）能改、停用、删除；写在 Claude、Codex 设置里的只看，插件带来的在“插件”里管。
- **插件**（`PluginsTab`）：在这里装的插件和能力包，能确认来源、停用、更新、换回留着的那一版、删除；Claude Code 里装的（`extensions.plugins`）只看。
  - 安装（`PluginInstall` 是步骤，`PluginInstallSheet` 是界面，`plugins.*`）：填 Git 地址或选文件夹 → 仓库里有几个就选一个 → 看它要运行的全部命令、要连的网址、带来什么、没带什么 → 确认并安装。更新先写和现在装的相比变了什么。宿主拒绝之后要重新查看，不能直接再试。
  - 别人写的文字用 `Written` 处理：看不见的字符和改变阅读方向的字符写成 `\u{202E}`，名字里的换行去掉。宿主在插件命令前面加的两个变量不显示，写一句说明。Hook 的条件（只有 Claude 认识的设置）在命令下面逐条列出，安装、确认来源、插件和 Hook 详情里都一样。

Hook 和 Claude Code 插件只在它们的标签打开时读。`PackBook` 管服务器和能力包，`ExtensionsBook` 管标签、Hook 和插件；两者都丢掉迟到的答复。

## 测试

`swift test --package-path macos/AeroricKit [--filter <Suite>]`；App 编译检查用 `xcodebuild -scheme AeroricNative CODE_SIGNING_ALLOWED=NO build` 与 `build-for-testing`（只编译 UI 测试不运行）。
