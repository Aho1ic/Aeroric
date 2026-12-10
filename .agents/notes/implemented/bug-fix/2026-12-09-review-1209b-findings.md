# Agent Note: 目检 1209b：换项目回来配置变成“已更新，需重选”；专家只有一个菜单、两个 Magpie 分不清；浏览器等批准时 Agent 拿错 id

Status: implemented

## Problem

目检 1209b（报告 `~/Documents/computer-use/2026-12-09-2112-aeroric-review-1209b/report.md`）看 1209a 那批改动的真实界面。27 项里 20 项已过、4 项没过、3 项没测成。

**已过：**
- 新建页标语上方没有角色，左下角没有暂停按钮；
- 内置功能词深浅两种外观都是紫色，`$hello`、`/plan` 不变色；
- 四张角色卡；
- 运行中插话一个字不少；`/`、`@` 候选马上出现；草稿切走再回来还在；
- Claude Code 会话不再出现“未识别的内容”，四条命令合成“已执行 4 个指令”；
- 授权卡出现时信息卡自动收起，“批准一次”后不再弹卡。

**没过 1：换到别的项目再换回来，配置写“Magpie（已更新，需重选）”（V2 c）。**
- 宿主给配置算的版本里含项目 id，同一个 Magpie 在每个项目的版本都不同；
- “最后一次手动选择”（1209a）把整组选择连同版本带到别的项目；
- 页面先按旧草稿对过一次版本，`open` 随后才把带着别的项目版本的选择放进来，页面没再对；
- 版本对上时会算成一次“新的选择”，于是另一个项目的版本又成了“最后一次选择”，来回换项目就一直是旧版本；
- 版本对不上时模型菜单是空的，只能重选配置。

**没过 2：求助专家只有一个“未设置”菜单，两个 Magpie 分不清（V4 b）。**
- 模型菜单只在选了配置后才出现；
- 配置菜单是平铺的，Codex 和 Claude Code 各有一个 Magpie，看不出是谁的。

**没过但不是代码问题：**
- V5 b “回合标题左边是绿色方块”：运行中的回合本来没有标题行，末行是彩带动画加“方糖正在…”（12-08 的设计），角色在回合结束后的标题上（V5 f 已过）。是提示词写错了预期；
- V7 e “主标题 Example Domain”：example.com 现在的页面没有主标题，只有标签页标题 `Example Domain` 和一段说明（按语言显示中文），Agent 的回答是对的。

**顺带查到：首轮 B 没等到批准就结束了。**
- Agent 说“没拿到浏览器的 operation ID，没法接着等”；
- MCP 回复里的 `operationId` 是这次工具调用自己的幂等键，要等的操作 id 在 `waitOperationId`；回复文字里只写了“请调用 browser_wait {for: "operation", operationId}”，没写出 id；
- Agent 拿幂等键去等，宿主回“没有这个操作”。

**没测成：** 翻转按钮的中间帧（截图要 0.57 秒以上才回来，动画已经落位）、悬停提示（通道没有悬停）。

## Decision

**每个项目的页面用自己的版本。**
- 比较“是不是新的选择”时不算版本：版本是同一个选择在这个项目的副本；
- 把最后一次选择放进一个页面时，页面原来就是同一个配置的，留它自己的版本；
- 新建页在草稿的配置或版本变了时也对一次版本（原来只在出现和配置列表变时对）。

**专家两个菜单都在。**
- 模型菜单一直显示，没选配置时写“先选配置”、不能点；
- 配置菜单按 Agent 分组（Codex、Claude Code……）；按钮上的名字和别的 Agent 的配置重名时带上是谁的（“Magpie · Claude Code”）。

**等批准的操作不靠 Agent 记 id。**
- 回复文字里写出要等的 id；
- `browser_wait`、`computer_wait` 的 `for: "operation"` 没给 id 或给的不是这个任务的操作时，等这个任务唯一一个还在等批准的操作；有几个在等时列出它们的 id；
- 工具说明改成“给返回里的 waitOperationId；不给就等这个会话里在等批准的那一个”。

## Alternatives considered

**宿主的版本不含项目。** 最强的理由是从根上让同一个配置各项目一样。没选：版本里含项目是为了项目路径变了也算配置变了（提交时核对），动它要改提交核对和一批测试；页面这边对一次版本已经够。

**最后一次选择不带版本，页面按 id 自己补。** 和现在的做法效果接近；但已有的“按版本判断已更新”逻辑要拆开，改动更大。

**MCP 层把 `operationId` 换成要等的 id。** 没选：`operationId` 是带副作用调用的幂等键（C8），别的工具和重试都靠它；宿主自己认得这个任务在等什么，兜底放在宿主更稳。

## Consequences

- 在任一项目选好的 Harness、配置、模型、推理强度、权限，换到别的项目、再换回来，都不再要重选配置。
- 专家行固定是“配置、模型”两个菜单；同名配置在菜单里按 Agent 分开。
- Agent 等批准时拿错或忘了 id 也能接着等；同一任务同时有几个在等时仍要给 id。
- 下一轮目检的提示词：运行中不查回合标题的角色；浏览器题改成问标签页标题和页面文字。

## Verification

- Swift：
  - `NewSessionMemoTests.testEachProjectKeepsItsOwnVersionOfTheSameChoice`：p1 选的配置到 p2 换成 p2 的版本，回 p1 还是 p1 的版本；在 p2 改模型，p1 跟着变、版本不变；
  - `ExpertStoreTests.testTheMenuSaysWhoseConfigurationItIs`：按 Agent 分组，重名的带 Agent 名。
- Rust：宿主 `the_wait_finds_the_pending_approval_without_its_id`：拿幂等键等也等到在等批准的操作，回复文字里有真正的 id；别的任务等不到；批准结束后再等是“没有在等的操作”。
- 复检 1209c（报告 `~/Documents/computer-use/2026-12-10-0919-aeroric-review-1209c/report.md`）15 项全过：三个项目来回换配置都不要求重选，专家两个菜单分组正确，浏览器等批准 30 秒后批准一次就完成，没有 id 错误。

## 复检 1209c 顺带发现

**发出一个会话后，新建页变回 Codex 的默认组合（配置 Codex、`auto/gpt-6.2-astra`）。**
- 发出成功后草稿本删掉这一页的草稿，跳到会话页前新建页还显示一下；
- 页面读不到草稿就拿占位草稿，按默认值选了 Codex，再整份写回草稿本；
- 草稿本当成一次新的手动选择，于是默认组合成了所有项目的“最后一次选择”。

**改法：** 一页本来没有草稿时，从占位草稿整份写回的只留输入框里的文字（CU 2026-10-31 要的），Harness、配置、模型这些不收。测试 `NewSessionMemoTests.testThePageLeftAfterASendDoesNotChooseForYou`：发出后占位写回 Codex，这一页和别的项目仍是刚才选的 Claude › glm-5。

**布局：分支名长时输入框上面那一行比输入框宽（Fylakie 的 `feat/composeops-migration`）。** “独立副本”“审查回环”和分支这一组放不下时，两个开关只显示图标（名字在悬停提示和读屏里），分支名最多 96 点宽。翻转按钮不在这一组里，切换时不会被重建、动画不断。

## 复检 1210a：发出会话后再换项目，Harness 变回之前的 oh-my-pi

复检 1210a（报告 `~/Documents/computer-use/2026-12-10-0949-aeroric-review-1210a/report.md`）11 项里 9 项已过：发出后第一次回到新建页保留 Codex › Magpie › gpt-6.2-sol › 高；Fylakie 那一行两端和输入框齐平，两个开关只显示图标，读屏名字对，点开点关正常。

**没过：之后换到 redbook、再换回来，都变成 oh-my-pi › Magpie › gpt-6.2-sol，推理强度没了（V1 d、e）。**
- 中途经过了没有项目的新建页（“选择项目”）。这一页早先打开过，草稿还是之前的 oh-my-pi；
- 它一出现就按自己手里的旧草稿对配置版本，再把整份写回；
- 写回时草稿本先给这一页套上最新的选择（Codex），接着又被整份旧草稿盖掉；
- 配置和最新的不一样，算成一次新的手动选择，oh-my-pi 又成了所有项目的“最后一次选择”。

**改法：** 草稿本刚给一页套上最新选择、紧接着写进来的值在 Harness、配置、模型、推理强度、权限上和这页原来的一样（只是带着旧的，不是新选的），就留最新的，只收其余改动（文字、版本以外的东西）。写进来的值在这些项上和原来不一样，仍算手动选择。测试 `NewSessionMemoTests.testAPageWritingBackWhatItHeldKeepsTheLatestChoice`。

**结论：** 1209c 修的是“发出后占位草稿写回默认值”，这次是同一类问题的另一条路：页面拿着旧的整份草稿写回。两处都在草稿本的 `edit` 里挡住，不依赖页面刷新的先后。


## 复检 1210b

复检 1210b（报告 `~/Documents/computer-use/2026-12-10-1019-aeroric-review-1210b/report.md`）：发出会话后经过“选择项目”页，再在测试项目、redbook、Fylakie 之间来回换，每一处都是 Codex › Magpie › gpt-6.2-sol › 高；在“选择项目”页手动改成 Claude Code，各项目也跟着变。Z2 的开关关态截图没测成，是截图工具从 V1 b 起只拍到窗口左上四分之一（其余白色），AX 读数正常，不是 App 的问题。

**顺带改：从 Claude Code 切回 Codex，推理强度是空的（菜单里指着“低”）。** Claude Code 没有推理强度，切过去时草稿的推理强度清空；切回 Codex 时补全只在推理强度“不被支持”时才补，空着不补。现在空着时补上这个配置记住的那个（上次在这个配置上选的“高”）。测试 `ConfigurationChoicesTests.testAnEmptyEffortTakesTheOneThisConfigurationRemembers`。
