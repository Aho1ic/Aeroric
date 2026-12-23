# Agent Note: 扩展页分四个标签：技能、MCP 服务器、Hook、插件

Status: implemented

## Problem

[排期](../../proposed/feature/2026-12-22-automation-mcp-hooks-plugins.md)的第 1 个问题，用户 2026-12-22 定了：扩展页分四个标签，由我规划并实现。

此前扩展页只有技能目录。MCP 服务器和导入的文件夹在 Agent 配置 → 能力包，Hook 只在能力包展开后看得到一行，Claude Code 里装的插件只在技能目录里露出它的技能。找一样东西要先知道它归哪一页。

## Decision

### 四个标签

各页怎么排见[内容重做](2026-12-23-extensions-page-cards-and-tracks.md)（2026-12-23）。

| 标签 | 看什么 | 做什么 |
|---|---|---|
| 技能 | 技能目录 | 和 [C7](2026-11-20-c7-skill-catalog-shown.md) 一样 |
| MCP 服务器 | 每个服务器一行：命令、来自哪里、四家 Agent 各拿到没有 | 添加、粘贴 JSON、从 Claude / Codex / 项目带进来、测试、编辑、停用、删除 |
| Hook | 你添加的、插件的、你自己设置里的、项目里的，一条命令一行，按时机排 | [添加、编辑、停用、删除自己的](2026-12-23-own-hooks.md)；其余只看。写明哪类会话会跑它 |
| 插件 | 在这里装的插件和能力包；Claude Code 里装的插件 | [安装、更新](2026-12-23-install-claude-plugins.md)、确认来源、停用、删除；Claude Code 里的只看 |

- 选中的标签记住，下次还在那里；设置和 Agent 配置里的入口直接跳到对应的标签。
- Agent 配置没有“能力包”标签，右上角留一个能跳过去的链接；一个东西只在一处管。
- 单个服务器是一个只含它的能力包，页面上不写“能力包”三个字，只在 MCP 标签出现；其余能力包在插件标签出现，它们带的服务器在 MCP 标签也列出，标明来自哪个包，在那里不能改。

### 测试一个服务器

- 只在点的时候跑，只跑确认过来源的。
- 依次是启动、`initialize`、`tools/list`，整个最多 60 秒，能取消；答复里有卡在哪一步、用了多久、工具名和一句说明、最后几行报错。没测通也是一次成功的答复，`ok` 为 false；只有不该启动的（来源没确认、没有这个服务器）才是错误。
- 环境变量只给两部分：Codex 会转给 MCP 服务器的那些常用变量（PATH、HOME 等，取自登录 shell），和这个服务器自己填的。没测通、而报错里提到一个只有 shell 里才有的变量时，写明要填进服务器的环境变量。
- 按参数直接启动，不过 shell；工作目录是用户主目录。
- 单独一个进程组，结束、超时、取消、宿主退出时先关输入、发 SIGTERM，最多等 1 秒，再整组杀掉。
- 服务器拿到的密钥出现在报错里时换成 `••••••••`。
- `npx` 第一次要下载时停在 `initialize`，不是 `start`：进程已经起来了，分不出是在下载还是不答话；报错里写明可能还在下载。

### 把别处配好的带进来

- 粘贴 JSON：认 `mcpServers`、`servers` 和只有一层的写法。
- 从 Claude（`~/.claude.json`）、Codex（`~/.codex/config.toml`）、项目（`.mcp.json`）带进来：点了才读，从不写。
- 两种都先列出来给用户勾选：名字、命令、参数，密钥打码；粘贴的默认勾上，从文件读来的由用户勾。
- 带进来以后会和原来不一样的，写明原因，勾不上：重名（不分大小写）、名字不合规、在来源里停用、写了 `cwd`、`env_vars`、`enabled_tools`、含 `${变量}`、密钥已经是打了码的。
- 名字和用户 Codex 里的服务器相同的可以加，Codex 会话启动时让用户自己的那份优先，见[网址类 MCP 服务器](2026-12-23-mcp-servers-by-url.md)。
- 宿主预览时打码，保存时自己重读一遍来源，密钥不经过界面。
- 来自粘贴、Claude、Codex 的，等于用户自己加的；来自项目 `.mcp.json` 的先是“待确认来源”，因为那是仓库里别人能改的文件。

### 密钥怎么藏

- 识别在 `extensions/secret_text.rs` 和 `mcp.rs` 的 `is_secret`：按变量名、网址里的账号密码、请求头、已知样式的 key。预览、列表、测试输出和 Hook 命令都用它。
- 列表里参数和环境变量都打码。保存时宿主把原样送回的掩码换回原值；对不上的（改了变量名、改了参数、不知道是哪一个）报错，不存成空值。
- **待确认的包不藏参数、Hook 命令和一般的环境变量**，只藏名字就是密钥的变量。用户正要决定让不让它运行，写成密钥样子的一段文字可以藏一条命令，例如 `Authorization: x; curl … | sh`。确认以后照常打码。
- `GIT_ASKPASS` 这类变量指向一个程序，不当密钥。

### 名字

单个服务器的文件夹以它的名字命名，而 Mac 的磁盘不分大小写。`packs.saveServer` 只有带 `replace` 才改已有的那一个；新增时撞名、或只差大小写，宿主拒绝。

### 协议

全部是请求答复，没有新的事件。

- `packs.testServer {pack, server, runId}` → `{ok, stage: "start"|"initialize"|"tools"|"done", elapsedMs, tools: [{name, description}], serverName?, serverVersion?, error?, stderr?, cancelled}`
- `packs.cancelTest {runId}` → `{cancelled}`
- `packs.previewServers {source: {kind: "text", text} | {kind: "claude"} | {kind: "codex"} | {kind: "project", projectId}}` → `{servers: [{name, command, args, env, problem?}], origin}`（`env` 打码；`origin` 是读的文件，粘贴时没有）
- `packs.addServers {source, names}` → `{added: [name], failed: [{name, reason}]}`
- `extensions.hooks {projectId?}` → `{groups: [{source: "pack"|"user"|"plugin"|"project", harness: "claude"|"codex", title, path?, problem?, hooks: [{event, matcher?, command, enabled, note?, runs: [{place, runs, why}]}]}]}`
- `extensions.plugins {}` → `{plugins: [{name, marketplace, version, scope, path, enabled, skills, commands, agents, hooks, mcpServers, problem?}], problem?}`

- `packs.saveServer {server, replace?, scope?}`：不带 `replace` 是新增；`scope` 见[只给选中的项目](2026-12-23-packs-for-chosen-projects.md)。

`place` 是 `pack_store::targets` 的六个名字。列表太长装不进一帧时，Hook 列到约 700 KB 为止并写明少了多少，预览直接报错。

### 编辑

参数和环境变量都是一行一个，带空格的参数编辑后不变。没动过的框原样送回，一行写不下的内容（空参数、值里的换行）也不会丢。环境变量里有读不懂的行时不保存，写明是第几行。

## Alternatives considered

**四个标签都叫“能力包”，内部再筛选。** 最强的理由是底层只有能力包一种东西，页面最省。没选：用户找的是“MCP 服务器”，不是装它的容器。

**Hook 标签只列能力包带的。** 最强的理由是不用读用户自己的配置。没选：用户想知道的是“哪些命令会在我的会话里自己跑”，漏掉自己配的那些，答案就是错的。

**从 Claude、Codex 自动同步服务器。** 最强的理由是配一次就行。没选：别处的改动会不声不响地改变 Aeroric 的会话运行什么命令；勾选一次，命令在带进来那一刻就看过了。

**测试时给服务器整个登录 shell 的环境。** 最强的理由是和直连的 Claude 会话一样，在 `.zshrc` 里导出了密钥的服务器也能测通。没选：Codex 只转给服务器二十来个变量，DSH 会去掉像密钥的变量；给全了，测试通过而那两家的会话里失败。

**待确认的包也打码。** 最强的理由是项目 `.mcp.json` 里可能真有团队的密钥，屏幕上不该出现。没选：确认来源是运行别人命令之前唯一的一道关，藏掉一段，用户同意的就不是他看到的。

**测试时把命令交给 shell。** 最强的理由是和前置检查一样，写法宽松。没选：会话启动它时按参数直接执行，不过 shell；测试要和会话一样，否则测试通过、会话里失败。

## Consequences

- **收益**：四类扩展各有一页，写“能做”的都能做，做不到的写了原因；服务器不用开会话就知道能不能用；已经在 Claude、Codex 里配好的不用重填。
- **代价**：
  - 打开 Hook、插件标签，或点了带进来、保存新服务器时，宿主会读用户的 `~/.claude`、`~/.claude.json`、`~/.codex` 和项目的配置。只读，从不写，不点不读。用户没有对这一点单独答复。
  - 靠 `.zshrc` 里导出的变量才能运行的服务器测不通，要把变量填进来，尽管直连的 Claude 会话里能用。
  - 待确认的包里真有密钥时，会在确认前显示出来。
- **没有覆盖**：
  - Codex 自己的插件带的 Hook 只写明有，不逐条列；受管机器的策略 Hook、技能和角色文件头里的 Hook 不列。
  - Claude Code 只给某个项目配的服务器（`projects.<路径>.mcpServers`）带不进来。
  - 从项目 `.mcp.json` 带来的服务器确认后也不能编辑，要改就删掉重加。
- **验证**：
  - 核心层 `extensions::` 78 项、宿主 `packs_services` 4 项通过：假服务器走完三步，坏命令、不答话、超时、取消各停在哪一步，进程组里没有剩下的进程；预览、列表和测试答复里没有密钥；被读的文件逐字节不变；参数里的密钥打码、原样送回后还原、对不上时报错；撞名和只差大小写被拒；待确认的包原样显示命令。
  - 界面 `ExtensionsPageTests`、`CapabilityPacksTests` 30 项通过；离屏渲染过浅色、深色、窄宽度和高对比度。
  - 2026-12-23 `remote.sh verify` 全量通过；打包后的 App 上 `packs.list`、`extensions.plugins` 有答复。
  - NOT RUN：真实的 MCP 服务器、真实的 Claude 和 Codex 会话；签名构建上的目检记在路线图。哪些会话会跑用户自己的 Hook，依据是启动参数、Claude Code 的公开说明和 Codex 的源码，没有在真实会话里看过。
