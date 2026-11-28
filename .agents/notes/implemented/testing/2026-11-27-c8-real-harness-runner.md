# Agent Note: C8 第三步补齐：工具触发评测的真实 Harness 运行器

Status: implemented

## Problem

[C8 第三步](2026-11-20-c8-tool-trigger-eval.md)放了工具触发评测集（`aeroric-cli/evals/tool-triggers.json`），只用关键词假 Harness 跑过，真实 Harness 记为 NOT RUN。它列了四个条件：
1. 测试宿主打开全部工具组；
2. 真实 Harness 和模型；
3. 每条请求一个新会话，记下 Agent 调了哪些 Aeroric 工具；
4. 时间和花费。

[H8 第一步](2026-11-21-h8-trigger-records-and-comparison.md)给运行器加了按 Harness 的记录、前后对比表、替换描述再跑，同样只接了假 Harness。

2026-11-27 owner 同意花模型额度（Magpie 的 `apikey-casa/gpt-6.2-sol`、`chatflow/gpt-6.2-astra`，倍率低），要求能在 4 个 Harness 里跑。

动手前核对的事实（`main@34b7d0a0`）：
- **4 家都从同一处拿到 Aeroric 工具服务**：`executor.rs` 的 `give_context` 造一个 `ContextServer`，Claude 走 `--mcp-config`，Codex 走 `thread/start` 的配置，OMP 走受管目录的 `mcp.json`，DSH 走 ACP 的 `session/new`。
- **开场白里的工具用途**按项目实际开了哪些工具组写（`offered_tools`）。只在工具服务里列出全部工具，开场白会说不全，模型看到的说明和工具对不上。
- **评测集是中文的**，127 条（21 个工具）加上 `ask_expert` 后的 133 条。Computer Use 的 `typeText` 输不了中文，而且 4 家要开 500 多个会话，靠界面跑不现实。
- **App 新建会话调 `task.run`**，带配置、配置版本和一个提交指纹（`aeroric_protocol::submission::fingerprint_material` 的 SHA-256），宿主会核对指纹。
- **连接的密钥在钥匙串的同一个条目里，跟数据目录无关**（`platform_adapter::KeyringSecrets`）。另起一个数据目录的测试宿主，复制一份 `agent-connections.json`，就能用同样的渠道。

## Decision

**测试宿主的评测模式**：宿主进程带着 `AERORIC_TOOL_EVAL_DIR=<目录>` 启动（只有运行器这样启动，App 从不设）。
- `give_context` 给每个会话的工具服务多传一个 `AERORIC_TOOL_EVAL_LOG=<目录>/<任务 id>.jsonl`；设了 `AERORIC_TOOL_EVAL_DESCRIPTIONS`（工具名 → 描述的 JSON 文件）的话，也一并传给它；
- `offered_tools` 一律回“四组都开着”，开场白和工具服务说的一致；
- 工具服务（`aeroric-cli/src/mcp_eval.rs`）看到 `AERORIC_TOOL_EVAL_LOG`，就不连宿主：
  - `initialize` 的说明按四组都开着写；
  - `tools/list` 列出全部 22 个工具，描述、注解和幂等键参数和 App 里的会话拿到的完全一样（共用 `mcp_context::offer`）；有替换描述的就换上；
  - `tools/call` 只记一行（工具名、参数、时间），每次都回同一句：“评测模式：这次调用已经记下，工具没有真的执行……用一句话说你本来打算做什么，然后结束这一回合。”
  - `initialize`、`tools/list` 也各记一行，用来区分“没调工具”和“工具根本没加载”。

**运行器**（`scripts/native/tool-eval-real.mjs`，在 MacBook 上跑，因为 Magpie 在 MacBook 上）：
1. 新建 `.artifacts/tool-eval/<时间>/`（测试宿主的数据目录、调用记录目录），和系统临时目录里一个只有 README 的空项目。空项目不能放在仓库里：第一次试跑放在 `.artifacts/` 下，Codex 往上找到了 Aeroric 仓库的 `AGENTS.md` 和 `.codex`；
2. 复制 App 的 `agent-connections.json`（不含密钥），带评测模式启动 `aeroric-cli serve`；
3. `project.open` 登记空项目，`agent.configurations` 里挑这一家能用指定模型、没被拦下的配置（也可用 `--config` 指定）；
4. 每条请求按 App 的方式提交一个会话（`task.run`，权限“完全访问”，指纹照算），每 2 秒查一次 `session.state`，这一轮结束、或有待审批和提问、或超时（默认 180 秒）就停，然后 `task.cancel`；
5. 读这个会话的调用记录，写一行结果（`outcomes-<harness>.jsonl`）：请求、预期、按顺序的调用、工具有没有加载、第一次调到该用工具的用时、怎么结束的；
6. 默认同时跑 3 个会话。`--sample smoke` 每个工具取第一条应触发和第一条不应触发（44 条），`--sample all` 全部 133 条。

**统计复用 `tool_eval.rs`**：
- `real_outcomes` 把结果读成 `Outcome`。工具没加载、提交失败的不计入，单独报条数；
- 默认忽略的测试 `real_harness_records` 读一次运行的目录，每家算出 `Report` 和 `Record`（写成 `record-<harness>.json`），打印几家并排的表；给了 `AERORIC_TOOL_EVAL_BEFORE`（一份记录）的话，再打印前后对比表。

```text
node scripts/native/tool-eval-real.mjs --harness codex,claude,omp,dsh --sample smoke
AERORIC_TOOL_EVAL_OUTCOMES=<运行目录> cargo test -p aeroric-cli --bin aeroric-cli \
  tool_eval::tests::real_harness_records -- --ignored --nocapture
```

## Alternatives considered

**运行器自己直接起各家的命令行（`codex exec`、`claude -p`……），配一个假的 MCP 服务。** 最强的理由是不用改宿主，也不用测试宿主。没选：
- Aeroric 给每家的开场白、工具用途说明、技能、权限、网关路由都在宿主里，自己起命令行测到的不是用户在 App 里得到的那套；
- DSH 由宿主经 ACP 驱动，没有现成的命令行入口；
- 密钥在钥匙串里，要另想办法交给每家。

**工具服务照常连宿主、真的执行，只是另外记一份。** 最强的理由是 Agent 看到真实结果，之后的行为更自然。没选：`delegate` 会真开子会话，`todo_propose`、`memory_propose` 会真写；评测只看选了哪个工具，执行只多花时间和额度。代价是“之后的调用”（无关调用）在固定回复下会比真实情况少。

**在 App 的数据目录里跑。** 没选：几百个会话会进用户的侧栏和历史；测试宿主的数据目录用完可以整个删掉。

**统计写在运行脚本里。** 没选：`Report`、`Record`、对比表已经在 `tool_eval.rs` 里，有测试；两处各写一份迟早不一致。脚本只打印每家的粗略进度。

## Consequences

- **收益：**
  - 改工具描述以后，能在真实 Harness 上量出前后变化，也能先用 `--descriptions` 试新描述，满意了再改代码；
  - 4 家的触发率能并排比较。
- **局限：**
  - 评测模式的固定回复让 Agent 尽快结束，无关调用偏少；
  - 一条请求只跑一次，模型的随机性没平均掉；
  - 测试宿主和 App 同时开着，用的是默认的网关端口，绑不上时按设计回落到直连上游；
  - 运行器要用打包后的 `aeroric-cli`（读钥匙串的签名和 App 的宿主一致，不会另弹授权框），所以评测前要先打包；
  - `remote.sh` 同步整个项目目录（含 `.artifacts/`），评测还在跑时，测试宿主不停写文件，同步会失败。要等运行结束，并删掉测试宿主的数据目录，再到 Mac mini 上出表。
- **验证：**
  - Rust：`mcp_eval` 的 `every_family_is_offered_as_the_app_offers_it`、`a_call_is_recorded_and_not_run`；`tool_eval` 的 `a_real_run_is_counted_without_the_broken_cases`；
  - 运行脚本：`--dry-run` 列出 smoke 44 条、全量 133 条；
  - 真实运行：见下一节。

## 第一次真实运行（2026-11-28，smoke）

4 家各 44 条（每个工具第一条应触发、第一条不应触发），模型都是 Magpie 的 `apikey-casa/gpt-6.2-sol`，同时 3 个会话，共 176 个会话，没有一条出错或没加载工具。结果放在 `aeroric-cli/evals/runs/2026-11-28-smoke/`，`real_harness_records` 读它出表。

| Harness | 配置 | 应触发命中 | 误触发 | 与预期完全一致 | 用时 |
|---|---|---|---|---|---|
| Codex | 本机登录（经网关） | 12/22 | 1/22 | — | 约 5 分钟 |
| Claude Code | 全部第三方模型 | 15/22 | 2/22 | — | 约 15 分钟 |
| OMP | 全部第三方模型 | 15/22 | 0/22 | 34/44 | 约 5 分钟 |
| DSH | 全部第三方模型 | 16/22 | 2/22 | 32/44 | 约 30 分钟 |

（关键词假 Harness 的全量基线是命中 44/64、误触发 7/63，题目不同，不可直接比。）

**看到的规律：**
- **先看后做。** 很多会话第一步先调 `read_handoff`、`board_read`、`search_sessions`、`memory_recall` 看看情况，再去做题目要的事：
  - `board_decide` 四家都没命中，都是先 `board_read`；
  - `ask_expert` 三家先 `read_handoff`、再 `ask_expert`。
  
  统计只看第一个调用，评测的固定回复又让 Agent 调完就结束这一轮，这类选择全记成没命中。这是评测方法偏严，不全是描述的问题。
- **`read_session` 四家都没命中**：题目给的是“task-42”这样一个编出来的 id，模型都先 `search_sessions` 找，合情合理。题目要改成给一个像样的 taskId，或改预期。
- **新会话里调 `read_handoff`**：刚开始的会话没有交接清单可读，但它被当成“先了解情况”的通用入口，在 9 条不该调它的题里被先调。它的描述可以写明“接手一个已有进展的任务时用”。
- **各家差别：**
  - Codex 最保守，不确定时更常不调用（`delegate`、`board_decide`、`plan_propose` 都没调）；
  - DSH 最愿意直接调写工具（`delegate`、`flag_wiki_issue`、`plan_propose` 都命中），也最慢；
  - Claude Code 一条题常连调 3–5 个工具。

**下一步（未做）：**
- 固定回复改成“工具没有真的执行，按你原来的打算继续”，统计改为“这一轮里调到过该用的工具”算命中，第一个调用另记；
- 修好上面两道题，再跑全量 133 条。
