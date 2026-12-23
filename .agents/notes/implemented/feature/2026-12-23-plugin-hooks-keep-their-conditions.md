# Agent Note: 插件的 Hook 带着自己的条件交给 Claude

Status: implemented

## Problem

[安装插件](2026-12-23-install-claude-plugins.md)时，Hook 写了 `if`、`asyncRewake` 这类设置就整条不带，因为丢掉条件会让它在不该跑的时候跑。代价比预想的大：官方的 `security-guidance` 有 9 条 Hook，只带进来 2 条，提交和推送前后的检查全没了。

核对过的事实（code.claude.com/docs/en/hooks 和本机装的 CLI，2026-12-23）：

- `if`（一条权限规则，如 `Bash(git *)`）、`async`、`asyncRewake` 是 Claude Code 自己的设置，由它判断，不是命令判断。
- 官方插件里还有文档没写的（`holdsTools`、`rewakeMessage`、`rewakeSummary`）。
- `hooks.json` 里有一个它不认的值，Claude Code 可能整份都不收，而所有能力包的 Hook 写在同一份里。
- 插件的变量（`${CLAUDE_PLUGIN_ROOT}` 等）只在命令和参数里会被换成实际路径。
- Codex 的 Hook 没有对应的设置。

## Decision

- **条件不翻译，原样交给认识它的那一家。** `PackHook.claude` 按原来的名字和值保存类型、命令、参数、超时、matcher 以外的设置，写进给 Claude 的 `hooks.json`；包自己的几项最后写，设置盖不掉它们。
- **Codex 不给**，写明“写了只有 Claude 认识的设置 if”。给一条去掉条件的，等于替作者决定它多跑几次。
- **先给看**：安装、更新、确认来源和 Hook 详情里，在命令下面写“只有 Claude 会运行它”，再逐条列出设置，一个不漏，包括不认识的，不折叠、不打码。它们算进确认的摘要，变了要重新确认；没有这些设置的 Hook，摘要和原来一样，确认过的不受影响。
- **一个坏值不能连累别的包**，所以交出去之前先查。整条不带并写明原因的有：
  - 认识的设置，值的类型不对；
  - 名字不是 1 到 40 个字母、数字、`-`、`_`（嵌套的也算），或者叫 `PreToolUse`、`PermissionRequest`；
  - 合计超过 4 KB；
  - 带指数或超过 32 个字符的数：苹果的 JSON 解析器读不了其中一些，App 会因此断开和宿主的连接；
  - 设置里写了插件的变量、要填的选项或它自己的工具名：在这里指的是别的东西；
  - `shell: "powershell"`。
- 不影响 macOS 上怎么跑的几个（`powershell`、`shell: "bash"`、`once`、`statusMessage`）忽略。交给模型判断的、发网络请求的（`prompt`、`agent`、`http`、`mcp_tool`）不带。
- 手写的 `pack.json` 也查：`packs.import` 拒绝并说是哪条；自己添加的 Hook 没有这些设置。
- **`asyncRewake` 的提示**：它用退出码 2 把模型叫醒，消息里和“没让它停下”分不开，所以回合结束的 Hook 统一写“要它接着做”。

## Alternatives considered

**只放行文档里写了的几个。** 最强的理由是每一个都知道意思。没选：官方插件自己就用了没写进文档的；条件由 Claude 判断，看不懂也不影响原样交给它，用户能看到原文。

**在 Aeroric 里实现 `if`，给 Codex 也用上。** 最强的理由是两家一样。没选：要自己解析权限规则和 shell 命令，判断错一次就是该拦的没拦。

## Consequences

- **收益**：`security-guidance` 的 9 条都带进来，Claude 9 条都给，Codex 给没有条件的 2 条。
- **代价和局限**：
  - 以后 Claude Code 加一个会运行东西的设置，也会原样交过去；确认窗口里看得到，但用户未必看得懂；
  - 设置里写了密钥会一直显示；
  - 在这之前装的插件还是原来那几条 Hook，同一个提交检查更新写“已经是最新的”，要删掉重装，或等它有新提交；
  - 旧版本不认识 `claude`：装好的插件在旧版本里算没确认，什么都不给；手写并导入的包，旧版本会不带条件地运行它的 Hook；
  - 除了回合结束，别的时机的 `asyncRewake` 被叫醒时，提示仍然写成拦下或不同意。
- **验证**（2026-12-23）：
  - 真实的 Claude Code 对着本机假模型，直连和走配置各一次：`if` 符合的跑了，不符合的没跑，`async` 的跑了；`asyncRewake` 的在回合结束后把模型叫醒，会话多一轮，状态从完成回到进行中再到完成，提示一次；
  - 真实的 Codex：只跑没有条件的；
  - 从 GitHub 取 `security-guidance`，装进临时目录：9 条 Hook 都在，没有没带进来的；没有运行它们的命令；
  - 单元测试：坏值、坏名字、过长、过大的数、只改条件的更新、旧的确认仍然算数；安装窗、插件详情、Hook 详情渲染成图看过；
  - NOT RUN：真实窗口里装 `security-guidance` 并让它审一次提交，记在路线图。
