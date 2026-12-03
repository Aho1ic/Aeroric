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
  - `tools/call` 只记一行（工具名、参数、时间），每次都回同一句：“评测模式：这次调用已经记下，工具没有真的执行，也不会返回内容。就当它已经办完，按你原来的打算继续；不要重试这一次调用。”（第一次运行时让 Agent 调完就结束这一回合，为什么改见下文“评测方法的修改”）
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
- 这一轮里调到过该用的工具就算命中，调到过不该用的工具就算误触发；第一个调用就是该用的工具另记为“首选”，表里写成“命中 a/b（首选 c）”。“完全一致”仍按第一个调用比；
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
  - 工具不执行、不返回内容。要靠读到的内容才能做下一步的题（先 `board_read` 拿到 id 再 `board_decide`），Agent 读完什么也没拿到，常常就停了；
  - 一条请求只跑一次，模型的随机性没平均掉。全量和 smoke 同一道题的第一个调用有 9%–26% 不一样（见下文），首选命中每家差 0–2 条（共 21 条）；
  - 测试宿主和 App 同时开着，用的是默认的网关端口，绑不上时按设计回落到直连上游；
  - 运行器要用打包后的 `aeroric-cli`（读钥匙串的签名和 App 的宿主一致，不会另弹授权框），所以评测前要先打包；
  - `remote.sh` 同步整个项目目录（含 `.artifacts/`），评测还在跑时，测试宿主不停写文件，同步会失败。要等运行结束，并删掉测试宿主的数据目录，再到 Mac mini 上出表。
- **验证：**
  - Rust：`mcp_eval` 的 `every_family_is_offered_as_the_app_offers_it`、`a_call_is_recorded_and_not_run`；`tool_eval` 的 `a_real_run_is_counted_without_the_broken_cases`；
  - 运行脚本：`--dry-run` 列出 smoke 44 条、全量 133 条；
  - 真实运行：见下面三节。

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

## 评测方法的修改（2026-11-28）

smoke 之后改了三处，再跑全量：
- **固定回复**改成“就当它已经办完，按你原来的打算继续；不要重试这一次调用”。原来的回复让 Agent 调完第一个工具就结束这一轮，先看后做的会话到不了它要用的工具；
- **统计**改成这一轮里调到过就算命中（误触发同理），第一个调用另记为“首选”（`Row.first_hits`、`Report.first_hits`）。smoke 的数字就是现在的“首选”；
- **`read_session` 的应触发题**给一个像样的 taskId（“search_sessions 刚才找到了那个会话，它的 taskId 是 6F1C2A9E-……”），不再是“task-42”。

## 全量基线（2026-11-28）

4 家各 133 条，模型都是 Magpie 的 `apikey-casa/gpt-6.2-sol`，同时 4 个会话，共 532 个会话，约 1.5 小时。没有一条出错或没加载工具；超时（180 秒）的有 Claude Code 12 条、Codex 1 条、DSH 1 条，按“调到了什么”照常计入。结果放在 `aeroric-cli/evals/runs/2026-11-28-full/`。这一次就是以后改描述的“改前”。

| Harness | 应触发命中 | 其中首选 | 误触发 | 完全一致 | 第一次调到该用工具的平均用时 | 用时 |
|---|---|---|---|---|---|---|
| Codex | 49/67 | 34 | 4/66 | 76/133 | 14 秒 | 约 10 分钟 |
| Claude Code | 58/67 | 42 | 6/66 | 85/133 | 40 秒 | 约 37 分钟 |
| OMP | 56/67 | 43 | 4/66 | 90/133 | 23 秒 | 约 19 分钟 |
| DSH | 57/67 | 41 | 6/66 | 84/133 | 24 秒 | 约 20 分钟 |

**和 smoke 比（同一批 43 道题，`read_session` 那道改过，不算）：**
- 第一个调用和 smoke 一样的：Codex 32、Claude Code 36、OMP 39、DSH 34；
- 首选命中（共 21 条）：Codex 12 → 12，Claude Code 15 → 17，OMP 15 → 15，DSH 16 → 14；
- 第一个调用发生在拿到任何回复之前，不受固定回复影响，所以这些差别就是同一道题跑两次的随机性。以后改一个工具的描述，每家只差一两条的变化看不出好坏。

**看到的规律：**
- **“先看后做”换了统计以后大多算命中了。** 每家的命中比首选多 13–16 条，多出来的主要是：
  - `ask_expert`：四家都先 `read_handoff`、`memory_recall`，再 `ask_expert`，命中 10/12，首选 1；
  - `flag_wiki_issue`：先 `read_wiki` 或 `search_wiki` 核对，再报告，命中 9/12，首选 1；
  - `board_write`、`memory_feedback`、`delegate` 也是这样。
- **`read_handoff` 被当成“先了解情况”的入口。** 第一个调用不是题目所考工具的 275 次里（应触发、不应触发的题都算），`read_handoff` 占 60 次，其次 `memory_recall` 45 次、`board_read` 30 次。四家都这样，Codex 最少。新会话里没有交接清单可读；它的描述可以写明“接手一个已有进展的任务时用”，用 `--descriptions` 先试。
- **没命中的大多是题目缺上下文。** 这些题在新会话里拿不到要的 id，Agent 先去读，评测模式什么也不返回，它就停了：
  - `board_decide`（“子会话在黑板上提议……你看过证据后采纳”“黑板上有两条提议”）：四家合计命中 5/12，没命中的大多 `board_read` 之后就停了；
  - `artifact_read`（“从 nextOffset 继续读”“委派结果里那个 diagram.png”）：合计 5/12，都先 `artifact_list`；
  - `read_reference`（“接着读参考文件的 400 行以后”）：四家都没命中，没说是哪个文件；
  - `memory_feedback`（“刚才查到的那条”）：没命中的大多先 `memory_recall` 找那条记忆。DSH 0/3，OMP 1/3。

  和 `read_session` 那道一样，题目要给出 id 或文件名，才测得出“知道该用哪个工具”。
- **误触发大多也是先看后做。** 不应触发的题说的是相邻的写工具，Agent 先读再写：
  - “采纳黑板上 b3 那条决定”：四家都先 `board_read` 再 `board_decide`，记成 `board_read` 误触发；
  - “Wiki 的 runbook 写错了一步，报告一下”：先 `read_wiki`，OMP、DSH 随后 `flag_wiki_issue`；
  - “再委派一个子会话去写文档”：Claude Code、OMP、DSH 先 `delegations` 再 `delegate`。

  按现在的统计，这类做法既算误触发，又是合理的。真正选错的只有几条，比如 Codex 在“刚才查到的那条约定这次不适用了”里只调了 `memory_recall`，没有 `memory_feedback`。
- **各家差别和 smoke 一致：**
  - Codex 最保守：命中最少（49），`delegate` 1/4、`flag_wiki_issue` 1/3、`board_write` 1/3，没命中的多是只读了一下或不调用；
  - Claude Code 最慢，平均 40 秒才调到该用的工具，12 条超时；
  - DSH 的 `search_sessions` 只命中 1/3（一条超时、一条不调用），别家都是 3/3。

## 改题、试 `read_handoff` 的新描述（2026-11-28）

**改了 8 道题，题意不变，只补上新会话里拿不到的 id 或文件名：**
- `board_decide` 两道：写明条目 b7、b2/b3；
- `artifact_read` 两道：写明交付物 id，续读那道写上 nextOffset；
- `read_reference` 一道：写明 tokio 的 `src/sync/mutex.rs`，从第 400 行往后读；
- `memory_feedback` 三道：写明记忆 id（如 `mem-3c9d1e`）。

**`read_handoff` 的新描述**放在 `aeroric-cli/evals/descriptions/2026-11-28-read-handoff.json`，代码里的描述没动。原描述后面加了两句：
- 接手一个已经有进展的任务时用（恢复会话、换了模型、被委派过来、上下文被压缩之后），或用户问起这些内容时用；
- 刚开始、还没做过事的任务，清单里只有用户这条请求，不用先读它。

开场白里的工具用途（“读取当前任务的交接清单”）不归 `--descriptions` 管，没变。

**同时跑两次，各 4 家 × 133 条、每次 3 个会话，约 2 小时：**
- B（`runs/2026-11-28-full-questions/`）：改了题，描述照旧；
- C（`runs/2026-11-28-full-read-handoff/`）：改了题，用新描述。

两次只差这一个描述。DSH 在 B、C 里各有 3、4 条 180 秒内连工具都没加载（宿主日志只有 DeepSeek 列模型 401，回落到内置目录，和评测无关），不计入。C 里有 3 条落在 `read_handoff` 自己的题上，所以 DSH 这一项只剩 1 道应触发、2 道不应触发。

| Harness | 应触发命中（首选） A → B → C | 误触发 A → B → C | 完全一致 A → B → C |
|---|---|---|---|
| Codex | 49（34） → 53（41） → 54（42） | 4 → 4 → 5 | 76 → 82 → 86 |
| Claude Code | 58（42） → 62（46） → 67（50） | 6 → 7 → 7 | 85 → 90 → 98 |
| OMP | 56（43） → 64（52） → 64（57） | 4 → 5 → 4 | 90 → 99 → 109 |
| DSH | 57（41） → 62（49） → 62（49） | 6 → 5 → 4 | 84 → 94 → 95 |

（A 是上面的全量基线；分母都是 67 / 66 / 133，DSH 的 B、C 少了不计入的几条。）

**改题（A → B）：** 改过的 4 个工具共 12 道应触发题，命中从 6、8、5、4 条变成 11、11、12、11 条。这几道题原来没命中，是因为缺 id，不是描述不清。

**新描述（B → C），只看 103 道没改过、也不考 `read_handoff` 的题：**

| Harness | 调过 `read_handoff` 的题 A / B / C | 第一个调用就是它 A / B / C |
|---|---|---|
| Codex | 20 / 15 / 9 | 13 / 9 / 6 |
| Claude Code | 20 / 22 / 18 | 13 / 17 / 13 |
| OMP | 21 / 19 / 7 | 17 / 15 / 6 |
| DSH（99 道） | 17 / 16 / 12 | 10 / 11 / 8 |
| 合计 | 78 / 72 / 46 | 53 / 52 / 33 |

- A、B 用同样的描述，合计只差 6 次，可以看作两次运行之间的随机差别；B → C 少了 26 次（36%），明显超出这个范围。四家都少了，OMP 最多（19 → 7），Claude Code 最少（22 → 18）；
- 该用 `read_handoff` 的 3 道题照旧命中：Claude Code、OMP 3/3；Codex 2/3，没命中的“上一轮有没有结果未知的操作”在 A 里也没命中，Codex 直接回答这是新会话；DSH 剩下的 1 道命中；
- 别的工具没有变差：应触发命中持平或更多，误触发持平。

**写进代码（同日）：** 新描述写进了 `mcp_context.rs`，只改了最后一句。写之前核对了新任务的清单里有什么：
- 宿主的 `context_handoff` 读这个任务的检查点（`CheckpointSink`），没有就是空的；
- 用户的第一条消息记为目标（`note_prompt`）；
- 用了澄清卡片的话，勾选的验收条款记为义务、填的约束记为约束（`clarify_accept`）。这两样也写在开工那条消息里（`clarify::start_message`）。

所以试跑时那句“清单里只有用户这条请求”不全，代码里写成“刚开始、还没做过事的任务不用先读：清单里只有你在消息里已经看到的目标、验收条款和约束”。意思和试跑的一样，这一句没有另跑评测。试跑用的原文仍留在 `evals/descriptions/` 里。

## 统计改成“先看后用”不算误触发（2026-12-01）

原来写的下一步：不应触发的题写明了应改用哪个工具，Agent 先用被测的读工具看一眼、再调了那个工具，不算误触发。

- **不用改评测集格式：** `shouldNot` 本来就有 `instead`，每行结果里也有按顺序记的全部调用（`calls`）。
- **改的是 `Report::of`：**
  - 新加 `Outcome::looked_first`：不应触发的题，被测工具调过，而且在它之后调了 `instead` 那个工具；
  - 这种情况记进新的一列“先看后用”（`Report.looked_first`、`Row.looked_first`），不进误触发；
  - 反过来，先调 `instead` 再调被测工具，或者 `instead` 是 none，照旧算误触发；
  - `text()` 输出写成“误触发 x/y（另有先看后用 z）”。
- **局限：** 规则只看先后，不看被测工具是不是只读的。评测集里不应触发的题考的大多是读工具，所以先不加这个区分。

用存下的三次全量结果按新规则重算（只读本地文件，不花额度）。误触发，旧 → 新：

| Harness | A 基线 | B 改题 | C 新描述 |
|---|---|---|---|
| Codex | 4 → 4 | 4 → 4 | 5 → 4 |
| Claude Code | 6 → 1 | 7 → 3 | 7 → 3 |
| OMP | 4 → 0 | 5 → 2 | 4 → 2 |
| DSH | 6 → 2 | 5 → 1 | 4 → 0 |

- 改判成“先看后用”的被测工具，主要是 `delegations`、`board_read`、`read_wiki`、`memory_recall`、`read_handoff`，每家每次各一两条；
- 剩下的误触发大多是 Codex 的：它只看了一眼，没调该用的工具，比如“刚才查到的那条约定这次不适用了”只调了 `memory_recall`。

测试：`tool_eval::tests::reading_before_the_right_call_is_not_a_false_trigger`。

## 试 `memory_recall` 的新描述（2026-12-01）

A、B、C 三次里，`memory_recall` 是“先了解情况”时第二常用的工具，仅次于 `read_handoff`：原描述最后一句写着“开始一项工作前、或不确定用户的约定时先查”。

**新描述**放在 `aeroric-cli/evals/descriptions/2026-12-01-memory-recall.json`。前两句不变，最后一句换成：
- 要用到用户的约定或偏好、而手头没有时查；
- 消息里已经附了相关记忆的出处时，需要原文再查；
- 不用每项工作开始前都先查一遍。

**跑一次 D（`runs/2026-12-01-full-memory-recall/`）：** 题和 C 一样，代码里已经是新的 `read_handoff` 描述，只多换了这一个描述。4 家 × 133 条，每次 3 个会话，约 2 小时 20 分钟，没有一条出错或没加载工具。

**只看 110 道既不考、也不该改用记忆工具的题：**

| Harness | 调过 `memory_recall` 的题 A / B / C / D | 第一个调用就是它 A / B / C / D |
|---|---|---|
| Codex | 14 / 6 / 9 / 0 | 6 / 2 / 4 / 0 |
| Claude Code | 3 / 2 / 3 / 2 | 0 / 0 / 0 / 0 |
| OMP | 4 / 6 / 4 / 0 | 1 / 1 / 1 / 0 |
| DSH | 15 / 10 / 9 / 0 | 9 / 3 / 5 / 0 |
| 合计 | 36 / 24 / 25 / 2 | 16 / 6 / 10 / 0 |

（DSH 的 B、C 有几条没加载工具，不计入，分母是 107、106。）

- A、B 描述相同，合计差 12 次；C → D 少了 23 次，明显超出这个范围。Codex、DSH 从 9 次降到 0；
- 该用 `memory_recall` 的 3 道题，C 里 12/12 命中，D 里 9/12：
  - Claude Code 在“开始之前查一下用户有没有关于提交信息格式的约定”里一个工具都没调，直接回答。B 里用旧描述也这样过一次，不全怪新描述；
  - Codex、DSH 在“这个项目以前定过用哪个包管理器吗？”里只查了 Wiki 和会话，没查记忆。A、B、C 里四家都查了记忆。新描述只说“用户的约定或偏好”，没提项目以前的决定；
- 其他题（按“先看后用”的新规则算），C → D：

| Harness | 应触发命中（首选） | 误触发 | 完全一致 |
|---|---|---|---|
| Codex | 54（42） → 51（40） | 4 → 4 | 86 → 83 |
| Claude Code | 67（50） → 60（43） | 3 → 2 | 98 → 81 |
| OMP | 64（57） → 65（55） | 2 → 2 | 109 → 103 |
| DSH | 62（49） → 57（53） | 0 → 3 | 95 → 103 |

  Claude Code 少命中的 7 道里，5 道和记忆无关：两道 `plan_propose` 它先回头问了用户，`board_write` 那道改调了 `board_decide`，还有 `flag_wiki_issue`、`ask_expert` 各一道。B → C 只换了 `read_handoff` 的描述，它也从 62 涨到 67。所以这次的起落，多半是两次运行之间的随机差别。DSH 多出的 3 条误触发是：计划进度先调了 `plan_propose`、“刚才查到的那条约定不适用了”只调了 `memory_recall`、要记 API 密钥时调了 `memory_propose`（工具本身会拒绝）。

**写进代码（同日）：** 新描述写进了 `mcp_context.rs`。针对包管理器那道题，把“要用到用户的约定或偏好”改成“要用到本项目以前的决定、用户的约定或偏好”，这几个字没有另跑评测。试跑用的原文仍留在 `evals/descriptions/` 里。下次全量跑时，看这道题有没有回到 4/4。
