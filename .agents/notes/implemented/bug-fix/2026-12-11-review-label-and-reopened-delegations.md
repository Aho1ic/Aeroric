# Agent Note: 审查者名字、重开后的委派卡、重启后的审查待办，审查卡和待验收的排版，以及第几次审查

Status: implemented

## Problem

目检 1211c 发现三处问题，1211d 又发现三处，1211e 再提了三处观感，1211f 又发现三处，1211h 再提两处观感。

### 复用的审查者用旧名字

审查卡头写“Magpie · gpt-6.2-sol（同族）”，缺了 Harness。1211b 已改为写“Magpie · Codex · gpt-6.2-sol”。

- 原因：同一会话的新一轮审查，会复用上一轮的审查会话，名字也一起沿用（`ReviewLoop::open`）。
- 这个审查会话是改动之前建的，所以名字一直停在旧写法。

### 重开页面后只剩失败的委派卡

重开作者会话后，正文里只看到一张更早的失败委派卡。后来成功、已送达的那张不见了，看上去这个任务只失败过一次。

- 原因：页面打开时只补回“还要用户处理”的卡（`wantsUser`）。
- 失败卡一直算要处理；已送达的卡不算，所以没有补回。

### 审查待办写不出拦了什么

“要你处理”里审查那一条只有两样：
- 标题：作者会话的长标题（一段旧提示）；
- 引用：“第 1 轮 · 已暂停，等你发出 · 1 条”。

要打开才知道拦的是哪个文件、什么问题。

### 重启后，被驳回的审查不在“要你处理”里（1211d）

1211d 前重启了宿主。“要你处理”里那条“阻断被驳回，请看一眼”的审查不见了，会话页右侧的审查卡却还在。

- 原因：宿主重启后，某个会话的审查记录要等有人问到这个会话时才从磁盘读回。
- 页面打开时会问，所以会话页能看到。
- “要你处理”的列表不针对哪个会话，所以一条都读不到。

### 观感（1211d）

- “N 轮待验收”浮在正文上方，滚动时会盖住卡片的标题。
- 审查意见和作者的驳回理由挤在同一行，驳回理由只留 12 个字，两段都被截断。

### 观感（1211e）

- 审查意见那一行只显示一行，长的意见在修复建议之前就被截断。
- 作者答复审查用的是一段 JSON（`{"responses":[…]}`）。它原样显示在正文里，比下面审查卡上的同一内容更显眼。
- 同一会话的两次审查都写“第 1 轮”，并排看像同一次审查。每次审查都从第 1 轮开始，这个问题 1211b、1211d 也提过。

### 从“进度”请人审查，结果不回正文（1211f）

在“进度 › 审查”点“请人审查”，审查跑完并通过了，但作者正文里没有出现结果卡。

- 原因：面板走的是另一个 store，会话页不知道审查已经开始。
- 会话页只在有审查进行中时才去补读，读到的卡也只补回还要用户处理的那些，而通过的卡不算。

另有两处：
- 重开会话后，输入框上方没有“上一轮改动”那一行，“请人审查”跟着不见了。
- 审查提示里给作者的 JSON 模板（`"decision": "adopt|reject|ask"`）也被当成答复，显示成了列表。

### 观感（1211h）

- 审查者菜单里，每个 Agent 配置按 Harness 各列一次，一共十几项，长到碰到窗口下沿。
- 跨族审查结论是“通过”，同时带一条次要意见。卡上只有一个绿色的“通过”，只看状态的话，这条意见很容易漏掉。

## Decision

- `ReviewHost::reviewer_label`：每次给复用的审查者发新一轮时，按当前设置重算名字，写到卡上。
  - 宿主沿用开新审查者时的 `pick` 规则。
  - 不提供这个方法的宿主返回 `None`，保留旧名字。
- `LiveDelegationCard.shownOnOpen`：页面打开时补回两类卡，按创建时间从早到晚排列：
  - 还要用户处理的卡；
  - 最新的一张，即使已经结束。
- `ReviewText.attention`：待办的引用分两行。
  - 第一行是最严重的一条意见：严重度、文件名、第一句话（最多 60 字）。
  - 第二行是原来的轮次和状态。
  - 没有意见时，写审了哪个文件，再接状态。
- `ReviewLoop::ensure_all_loaded`：`attention` 和 `waiting` 第一次被调用时，把 `<data>/reviews/` 下所有记录读回一遍，以后不再读。
- “N 轮待验收”挪到输入框上方那一行，排在“上一轮改动”后面；没有那一行时单独占一行。
- 审查意见那一行只放意见本身和“已驳回 / 已采纳”。作者的答复放在下面一行，最多两行，写成“作者答复：…”。
- 审查意见那一行最多显示两行，背景从胶囊改为圆角矩形。
- `ReviewText.readableAnswer`：正文里作者的 JSON 答复显示成列表，比如“答复审查意见：- r1 · 驳回：…”。
  - 整条消息是 JSON 或其中有一段 json 代码块都认；只认带 `decision` 的 `responses`。
  - 复制按钮复制的仍是原文。
- `ReviewCard.sequence`：记下这是这个会话的第几次审查，`ReviewLoop::open` 在上一次的基础上加 1。
  - 从第二次起，标题写“第 N 次审查 · 第 M 轮 · 文件”。
  - 这个字段加之前存下的审查记为 0，标题照旧。
- 会话页补读审查卡的间隔：有审查进行中时每 3 秒，否则每 8 秒。
- `LiveSessionModel.showReview`：页面还没显示过的审查卡，即使已经通过也补进正文。显示过、又在回合结束时清掉的不再补回。
  - 所以重开页面时，最新一次审查总会显示，不论状态。这改了目检 1208a 的规则：原来通过或已结束的卡重开后不再出现，结论只能去“进度”里找。
- 输入框上方没有“上一轮改动”时，如果这个会话审查过，就单独显示一行，“N 轮待验收”和“请人审查”挨着靠右，和有“上一轮改动”的那一行一样（1211g：分在两头时，看不出是同一行的控件）。
- `readableAnswer`：`decision` 里带 `|` 的是模板，不改写。
- 进度里的审查摘要，从第二次起也写“第 N 次审查”。
- 审查者菜单：先列“自动”和两个 Harness，再按 Harness 分成两个子菜单（“Claude Code 的 Agent 配置”“Codex（同族）的 Agent 配置”，不同族的在前）。子菜单里只写配置名。
- 通过但还带意见时，状态写“通过 · 有 N 条意见”；进度摘要里不再另写“N 条”。

## Alternatives considered

- **每轮都开新的审查会话**：审查者记得上一轮的意见，复查时用得上（B4-CU-02）。只换名字就够了。
- **页面打开时补回所有委派卡**：卡都排在正文最后，委派多了会盖住对话；而最新那一张最能说明当前进展。
- **宿主启动时就把所有审查记录读回**：读回时要用到存放目录，而启动时目录可能还没设好。在第一次列出时读，次序更简单。
- **给浮动的“待验收”加一条全宽的底色**：仍然会盖住正文顶部那一段。输入框上方本来就是放“这一轮之后要做的事”的地方。
- **让作者用自然语言答复审查**：宿主要从答复里读出每条意见是采纳还是驳回，结构化的答复最可靠；只改显示就够了。
- **轮次跨审查累加**：“轮”指同一次审查里来回的次数，到上限会交给你处理（B5）；跨审查累加会把两个意思混在一起。
- **把待办的标题换成审查标题**：其他原因的待办都用任务标题，那是在看板上找任务的依据。只换引用，不动标题。

## Consequences

- 复用的审查者换了配置名或模型，卡上的名字跟着变；还没开始的旧卡不变。
- 失败卡之后又有成功的委派，两张都会显示，先失败、后成功。

## Verification

- `review::tests::a_reused_reviewer_takes_the_label_it_has_now`。
- `DelegationTextTests.testAReopenedPageShowsTheNewestCardEvenWhenDone`。
- `ReviewTextTests.testTheAttentionQuoteLeadsWithTheGravestFinding`。
- `review::tests::a_rejected_blocker_is_listed_again_after_a_restart`。
- `ReviewTextTests.testAFindingReadsAsOneLine`：驳回理由用 `ReviewText.answer` 单独显示。
- `ReviewTextTests.testAWritersJSONAnswerReadsAsAList`。
- `ReviewTextTests.testTheTitleNamesWhatItReviewed`：第 N 次审查。
- `review::tests::a_reused_reviewer_takes_the_label_it_has_now`：第二次审查的 `sequence` 是 2。
- `DelegationTextTests.testANewReviewShowsEvenWhenItAlreadyPassed`。
- `LiveSessionStoreTests.testAReviewCardWithSomethingToPressSurvivesHistoryAndReopening`：重开时各状态都显示。
- `ReviewTextTests.testAWritersJSONAnswerReadsAsAList`：审查提示里的模板不改写。
- `ReviewTextTests.testAPassWithFindingsSaysSo`、`testReviewerConfigurationsAreGroupedByHarness`。
