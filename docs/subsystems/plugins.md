# 安装插件

扩展 → 插件能装 Claude Code 格式的插件：一个本机文件夹，或 Git 上的一个提交。装好以后它就是一个[能力包](agent-capabilities.md)（§7），四家的新会话都按各自的形式拿到它的内容。界面见 [macOS App](macos-app.md) 的“扩展页”，为什么这样做见笔记 `2026-12-23-install-claude-plugins`。

代码在 `core/crates/aeroric-core/src/extensions/`：

| 文件 | 做什么 |
|---|---|
| `plugin_tree.rs` | 文件夹和 Git 提交都先读成内存里的一份文件：链接在插件里面解开，指向外面的不要；最多 5000 个文件、50 MB；内容摘要 |
| `plugin_git.rs` | 问远端是哪个提交，只取这一个提交，用 `git cat-file` 读，从不检出 |
| `plugin_import.rs` | 翻译成能力包，加一张“没带进来的”清单 |
| `plugin_changes.rs` | 更新和现在装的相比变了什么，原来的确认还算不算 |
| `plugin_store.rs` | 预览、安装、更新、换回另一版、取消 |

## 带什么

| 插件里的 | 怎么带 |
|---|---|
| 技能、命令 | 原样，正文里的 `${CLAUDE_PLUGIN_ROOT}`、`${CLAUDE_PLUGIN_DATA}` 换成实际路径；头部重写一遍，`hooks`、`allowed-tools` 去掉并列出；技能文件夹里的 `.claude-plugin` 不带。会在模型看到之前运行命令的（`` !`命令` ``）不带 |
| 子代理 | 没限制工具的，或只有读的，成为角色；别的限制不带，免得权限比作者写的大 |
| MCP 服务器 | 命令和网址；变量换成实际路径，还剩 `${…}` 的不带。请求头的值进凭据库，留在盘上的副本里抹掉 |
| Hook | 运行命令的，带 matcher 和超时；命令前面加上插件的两个变量。别的设置（`if`、`asyncRewake` 等）原样交给 Claude，Codex 不认识，这条就不给它；只和 Windows 有关的（`powershell`）忽略。它的版本不在了，命令什么也不做 |
| 其余 | LSP、输出样式、主题、监视器、工作流、`bin/`、依赖、要填写的选项不带，逐项写原因 |

Hook 的设置有这几种情况时，整条不带并写明原因：Claude 不认的值或名字；合计超过 4 KB；带指数或超过 32 个字符的数；里面写了插件的变量、要填的选项或它自己的工具名；`shell: "powershell"`。所有能力包的 Hook 写在同一份 `hooks.json` 里，有一个值 Claude 不认，整份都可能不收。能力包文件夹里的 Hook 也这样查，有一条不行就不导入。

## 什么时候会运行

**装就是确认。** 确认记的是要运行的内容的摘要（`confirmed_runs`），Hook 的设置也算；和现在的对不上，就等于没确认，技能、命令、子代理也一样都不给。能力包自己带的 `version`、`confirmedRuns` 导入时去掉，文件夹不能自称已经确认过。

更新时，只改了技能、命令、子代理的文字，沿用原来的确认；其他任何文件变了都要重新确认，页面写明是哪些。变量的值在确认之前原样显示，确认之后打码；请求头的值一直打码。

## 从 Git 拿

- 收 `https://`、`ssh://`、`git@主机:路径` 和 `owner/repo`；`http`、`git`、`file`、`ext::`、本地路径、`-` 开头的、带账号密码的不收。
- 不运行仓库的钩子、过滤器，不拿子模块；用户自己的 Git 设置只用在连接上（代理、SSH 命令、存好的登录）。不弹窗要密码。
- 仓库最多 500 MB，有时限，能取消；每个 Git 进程自成一组，停的时候一起停。
- macOS 的系统代理不会用上，要写在 Git 设置或登录 shell 里。

一个仓库里有几个插件时（`.claude-plugin/marketplace.json`），先返回 `choices`，选中的用它的 `subdir` 再问一次；几个插件共用一个文件夹时，`subdir` 是 `<文件夹>#<名字>`，不一定是路径。取到的提交留着给选中的那个用，不用再下载；`plugins.cancel` 放掉它。

## 放在哪里

`packs/<id>/versions/<摘要前 12 位>/` 放一版的内容，写好以后保持原样；`packs/<id>/pack.json` 指向在用的那一版，换版本只改这一个文件，正在跑的会话还用旧路径。

预览时的文件放在 `packs/.importing-plugin-*`，安装、取消、关掉窗口或一小时后清掉，宿主启动时也清。

## 接口

| 方法 | 参数 → 结果 |
|---|---|
| `plugins.preview` | `{source, runId}` → 来源、提交、要运行和连接的、带来的、没带的、更新的差别；`source` 是 `folder`、`git` 或 `update` |
| `plugins.install` | `{previewId, contentHash, scope?}` → `{pack}`。文件夹在预览之后变过就拒绝 |
| `plugins.rollBack` | `{id}` → `{pack}`，用的是那一版自己的确认 |
| `plugins.cancel` | `{runId}`，停掉预览，或放掉它找到的东西 |

停用、删除、换项目、确认来源用 `packs.*`。
