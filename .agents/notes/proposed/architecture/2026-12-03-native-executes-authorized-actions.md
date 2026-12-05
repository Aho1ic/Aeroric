# Agent Note: 原生端从“不代上游执行”改为“在用户授权下执行浏览器和桌面动作”

Status: proposed

## Problem

`core/crates/aeroric-core/src/adapters/external_protocols.rs`（AP7 / P9-04）的模块注释写着：browser/media 的工具，原生端只显示请求、权限和进度，不代上游执行。`ToolActivityNotice` 的注释也写着“执行者永远是外部 Agent，原生端不是执行者”。

2026-12-03 owner 定了 Q-N5l（路线 §10）：浏览器操作和桌面操作由 Aeroric 自己执行。Agent 经 `aeroric_context` 的 Browser / Computer 工具组发出动作，宿主执行。这两句注释在这类工具上不再成立。如果不写清改了什么、没改什么，后来的人会碰到两种误读：一种是以为 Aeroric 仍然不能执行任何外部动作，于是把浏览器操作做回“只转交”；另一种是以为原生端可以替上游 Harness 执行它自己的工具，连 Harness 的审批也一起代办了。

## Proposal

原则改成两半：

- **Aeroric 自己的工具，Aeroric 执行。** 包括 `aeroric_context` 里的 Browser 组（浏览器 v1，任务 `12-03-bcu-browser-v1`）和以后的 Computer 组。执行条件：
  - 用户已经按站点或 App 授权；
  - 对外动作已逐次批准，不看 Harness 的权限模式（Q-N5i）；
  - 每个动作留回执。
- **上游 Harness 自己的工具，仍然不代执行。** Claude in Chrome、Claude computer-use、OMP 的 `browser`、Codex 桌面 App 的插件，以及各家 Harness 的 shell 和文件工具，审批照原样转交给用户。Aeroric 只显示请求、权限和进度，不替它执行，也不替它批准。`ToolActivityNotice` 描述的就是这类工具，那句注释保留，限定在“上游工具”上。

代码注释在浏览器 v1 的切片 7 里改，改的时候引用这份笔记。

## Alternatives considered

**保留“原生端不执行”，浏览器能力走能力包里的现成 MCP（Playwright MCP 等）。** 最强的理由：执行者仍是外部进程，原则不用动。没选：

- 审批和回执都绕开了 Aeroric；
- “对外动作逐次确认、`full_access` 下也确认”做不到（调研报告 §5.2 选项 P）。

**让 Harness 自带的浏览器和 computer use 执行，Aeroric 只做审批。** 没选：

- 四家接口不一致；
- Codex 的这两项不随 `codex app-server` 出来；
- Claude 的 computer-use 要交互会话（Q-N5j）。

## Acceptance criteria

- 浏览器 v1 落地时，`external_protocols.rs` 的模块注释和 `ToolActivityNotice` 的注释按本笔记改写，并指向本笔记；改完这份笔记改为 implemented。
- 不出现替上游 Harness 批准它自己工具调用的代码路径。现有的审批转交逻辑（`session.respond` 交给 driver）不变；只有 `aeroric-browser:` 前缀的请求由宿主自己处理。

## Risks

- “Aeroric 自己执行”扩大了原生端的攻击面：页面内容可能夹带对 Agent 的指令。缓解：页面内容进上下文前加边界标记；对外动作要用户批准；站点要授权。
- 以后加 Computer 组时，同一原则要覆盖 helper App 的执行。到时候在桌面任务的笔记里引用本笔记，不另立原则。
