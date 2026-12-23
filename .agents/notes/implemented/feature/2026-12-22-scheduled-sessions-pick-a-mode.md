# Agent Note: 定时会话能选权限；MCP 的入口写对

Status: implemented

## Problem

[自动化、MCP、Hook、插件的排期](../../proposed/feature/2026-12-22-automation-mcp-hooks-plugins.md)第 2、3 步。

- 定时任务开的会话总是“每次询问”。要改文件的任务，到点后停在第一次审批上，等人来点。
- 扩展页和设置写着 MCP 服务器“尚未提供”，而 2026-11-21 起它就在 Agent 配置 → 能力包里；侧栏另有一行点不动的“自动化 · 即将支持”，定时任务页就在它旁边。
- 能力包带的技能会挂给会话，技能目录和会话的挂载记录里却没有，换模型重跑比较输入时也看不出差别。

## Decision

**定时规则多一项 `permissionMode`**：每次询问（默认，不存）或自动编辑。宿主只收这两种，`task.run` 照着开会话。待办的交办不变。

**入口：**
- 侧栏去掉点不动的“自动化”。规则能按事件触发之后，定时任务页再改叫自动化（排期第 4 步）。
- 扩展页写明 MCP 服务器在哪加，右上有“打开能力包”；设置 › 技能与扩展的 MCP 一行也能跳过去。Hook、插件写明现在只能怎样进来。

**技能目录多一个来源“能力包”**（`SkillSource::Pack`、`MountReason::Pack`），列出技能和命令，不能用的写原因；挂载记录和重跑的指纹都算上它。优先级和真正挂载时一样：用户自己的同名技能优先，其次内置，再是能力包，最后是学到的。

## Alternatives considered

**也给“完全权限”。** 最强的理由是有些任务要跑构建、装依赖，自动编辑仍会停在命令上。没选：没人看着的时候，一条错的提示词就能做任何事。真要跑命令，可以写进规则的检查命令，那是用户自己写的。

**也给“只读”。** 最强的理由是定时检查大多只看不改。没选：宿主把 `plan` 留给审查和讨论，会替用户拒绝所有要批准的命令，这样的会话几乎做不了事。

**侧栏的“自动化”改成打开定时任务页，两行都留。** 最强的理由是用户找“自动化”时能找到。没选：两行通向同一页，看着像两件事。

## Consequences

- 选了自动编辑的规则会在没人看着时改文件。改动照常有快照，可以按轮撤销。
- 旧版本读到带 `permissionMode` 的规则时会忽略它，按每次询问跑；在旧版本里保存这条规则会丢掉这一项。

## Verification

- Rust：`schedule::tests::a_rule_picks_from_the_modes_fit_for_nobody_watching`；宿主 `a_session_is_opened_with_its_model_and_configuration` 多查权限；`catalog::tests::a_packs_skills_and_commands_are_listed_and_recorded`。
- Swift：`ScheduleTests.testTheModeARulesSessionsRunInRoundTrips`、`SkillCatalogTests`。
- 真实界面没有看过，已列进路线图的待目检清单。
