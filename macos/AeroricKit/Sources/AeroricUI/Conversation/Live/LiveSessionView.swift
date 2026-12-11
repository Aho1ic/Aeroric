import AppKit
import SwiftUI
import QuickLook
import Observation
import AeroricProtocol

/// Session page for a structured (native) Agent session (ADR-043, N4): the
/// whole page is the conversation — history, the live turn on top of it,
/// inline approvals, a composer that can change model / permission / effort
/// for the next turn, and the usage line. No terminal below (Q25).
public struct LiveSessionView: View {
    @State private var store: LiveSessionStore
    let facts: LiveSessionFacts
    /// Scroll to this approval card when it changes (a clicked notification).
    let focusApproval: String?
    /// 2026-12-09: what is being typed lives in its own observable object,
    /// read only inside `ComposerScope`: typing redraws the composer and its
    /// suggestion lists, never the transcript above.
    @State private var typing = LiveComposerDraft()
    private var draft: String {
        get { typing.text }
        nonmutating set { typing.text = newValue }
    }
    /// 浏览器操作 v1：对外动作审批卡的“动作前”截图，按卡片 id。
    @State private var browserPreviews: [String: NSImage] = [:]
    /// E12: tasks picked with "@" for the next message.
    private var references: [TaskMention.Option] {
        get { typing.references }
        nonmutating set { typing.references = newValue }
    }
    @Environment(AgentUpgradeBook.self) private var upgrades: AgentUpgradeBook?
    @Environment(BuiltinSkillBook.self) private var skillBook: BuiltinSkillBook?
    /// Q-R4: PDF excerpts handed over while the preview covered this page.
    @Environment(ComposerInbox.self) private var inbox: ComposerInbox?
    /// 2026-12-08: 会话信息 is a card, closed until asked for in each session.
    @State private var showsInfo = false
    @State private var confirmEnd = false
    @State private var confirmFullAccess = false
    @State private var modelPickerRequest = 0
    /// A move across login types waiting for its confirmation, and the note
    /// after a move (2026-10-29).
    @State private var pendingMove: PendingMove?
    @State private var moveNotice: String?
    @State private var permissionPickerRequest = 0
    /// 目检 1202a: the capsules floating over the conversation's top; the
    /// transcript starts below them, so the first message is not covered.
    @State private var topCapsulesHeight: CGFloat = 0
    /// R1-3a: the "去登录" sheet.
    @State private var loginHelp: ExpiredLogin?
    /// R2-1: an undo waiting for the user's yes; where the pending capsule scrolls to.
    @State private var turnRequest: TurnUndoRequest?
    /// R5-2: the turn being run again with other models.
    @State private var rerunRequest: RerunRequest?
    @State private var turnScroll: String?
    @State private var atBottom = true
    /// Finished turns whose work the person unfolded.
    @State private var expandedTurns: Set<String> = []
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private static let bottomID = "live.bottom"

    public init(store: LiveSessionStore, facts: LiveSessionFacts, focusApproval: String? = nil) {
        _store = State(initialValue: store)
        self.facts = facts
        self.focusApproval = focusApproval
    }

    private var historyItems: [TranscriptItem] { store.historyItems }

    /// 2026-10-29: history as turns, each with its timing from the transcript.
    /// Built by the store once per history read, never per body.
    private var historyTurns: [TranscriptTurn] { store.historyTurns }

    /// 2026-10-29: Codex's "no metadata for this model" notice is dropped —
    /// it fires for every third-party model and asks nothing of the user.
    private var liveItems: [LiveItem] {
        (store.model?.items ?? []).filter { item in
            if case let .notice(_, message, _) = item { return LiveNoticeRow.fallbackModel(in: message) == nil }
            return true
        }
    }

    /// The whole session's turns (the person's own messages) and tool steps:
    /// history plus the live rows history has not taken over yet.
    private var turnAndStepCounts: (turns: Int, steps: Int) {
        var (turns, steps) = SessionStatsBar.counts(store.history)
        for item in liveItems {
            switch item {
            case .userEcho: turns += 1
            case .tool: steps += 1
            default: break
            }
        }
        // 1123: a session's first turn, started with its opening prompt,
        // read "0 轮" for as long as it ran (an hour) — the prompt shows as
        // a bubble but is in neither history nor the live echoes yet.
        if turns == 0, openingPrompt != nil || store.turnActive { turns = 1 }
        return (turns, steps)
    }

    /// 2026-10-27: the prompt the task was started with, shown as the first
    /// user bubble until history or a live echo carries a user message.
    private var openingPrompt: String? {
        guard let prompt = facts.initialPrompt?.trimmingCharacters(in: .whitespacesAndNewlines),
              !prompt.isEmpty else { return nil }
        let historyHasUser = historyItems.contains {
            if case let .message(_, role, _) = $0 { return role == "user" }
            return false
        }
        let liveHasUser = liveItems.contains { if case .userEcho = $0 { return true }; return false }
        return historyHasUser || liveHasUser ? nil : prompt
    }
    private var codex: Bool { store.family == "codex" }

    /// R2-1 目检: the latest finished turn of a failed task failed.
    private func markingFailure(_ turn: TranscriptTurn, last: Bool) -> TranscriptTurn {
        // 1126c: the last turn is unfinished because it is still running.
        if last, store.turnActive || !liveItems.isEmpty, var stat = turn.stat, stat.unfinished {
            stat.unfinished = false
            var running = turn
            running.stat = stat
            return running
        }
        guard last, facts.lastTurnFailed, liveItems.isEmpty, !store.turnActive, var stat = turn.stat,
              !stat.interrupted else { return turn }
        stat.failed = true
        var marked = turn
        marked.stat = stat
        return marked
    }

    /// R2-1: the transcript turn holding the earliest pending record.
    private var earliestPendingTurn: String? {
        historyTurns.first { TurnLedgerText.record(for: $0.stat, in: store.turnRecords)?.state == "pending" }?.id
    }

    /// R2-1: a finished turn's header controls, when its changes were recorded.
    private func ledgerControls(for turn: TranscriptTurn) -> TurnLedgerControls? {
        guard let record = TurnLedgerText.record(for: turn.stat, in: store.turnRecords) else { return nil }
        let words = turn.user.map(TranscriptTurns.text(of:))
        let turns = historyTurns
        func ask(_ action: String, redo: Bool) {
            Task {
                let plan = await store.planTurn(record.turnId, action: action)
                // R2-3a: the transcript's turn numbers of the turns it covers.
                let numbers = plan.turns.compactMap { id in
                    turns.firstIndex { TurnLedgerText.record(for: $0.stat, in: store.turnRecords)?.turnId == id }
                        .map { $0 + 1 }
                }
                turnRequest = TurnUndoRequest(turnId: record.turnId, action: action, plan: plan,
                                              redoText: redo ? words : nil,
                                              span: plan.turns.count > 1 ? TurnLedgerText.span(numbers) : nil)
            }
        }
        let later = store.turnRecords.filter { $0.startedMs > record.startedMs && $0.state != "undone" }.count
        return TurnLedgerControls(
            record: record, running: store.turnActive,
            onAccept: { Task { await store.acceptTurn(record.turnId) } },
            onUndo: { ask("undo", redo: false) },
            onRedo: { ask("undo", redo: true) },
            onRestore: { ask("restore", redo: false) },
            onView: {
                NotificationCenter.default.post(name: .aeroricShowChanges, object: nil,
                                                userInfo: ["taskID": store.taskID, "turnID": record.turnId])
            },
            onUndoFrom: later > 0 ? { ask("undoFrom", redo: false) } : nil,
            later: later,
            onRerun: facts.rerunTargets.isEmpty ? nil : {
                rerunRequest = RerunRequest(turnID: record.turnId, message: words ?? "",
                                            originalKept: record.state != "undone")
            })
    }

    public var body: some View {
            conversation
                    .overlay(alignment: .top) {
                        VStack(spacing: AeroricSpace.xs) {
                            if let upgrades { AgentUpdateCapsule(book: upgrades, family: store.family) }
                        }
                        .background(GeometryReader { geometry in
                            Color.clear.preference(key: TopCapsulesHeightKey.self, value: geometry.size.height)
                        })
                    }
                    .onPreferenceChange(TopCapsulesHeightKey.self) { height in
                        if topCapsulesHeight != height { topCapsulesHeight = height }
                    }
            .overlay(alignment: .topTrailing) { infoCorner }
            .overlay(alignment: .topLeading) {
                VStack(alignment: .leading, spacing: 0) {
                    copyBadge
                    gatewayBadge
                    downgradeBadge
                }
            }
        .task(id: store.taskID) { await store.run() }
        .onChange(of: inbox?.count(for: store.taskID) ?? 0, initial: true) { _, count in
            guard count > 0, let inbox else { return }
            draft = ComposerInbox.appending(inbox.take(store.taskID), to: draft)
        }
        .sheet(item: $loginHelp) { LoginHelpSheet(login: $0) }
        .quickLookPreview($store.previewURL)
        .sheet(item: $rerunRequest) { request in
            RerunSheet(request: request, targets: facts.rerunTargets) { message, brief, choices in
                await store.startRerun(turnID: request.turnID, message: message, original: request.message,
                                       brief: brief, choices: choices)
            }
            // 目检 2026-11-12: right after a restart the built-in Codex had not
            // answered yet, so the catalog read then left it out of the list.
            .task { await store.refreshConfigurations() }
        }
        .sheet(item: $turnRequest) { request in
            TurnUndoSheet(request: request) {
                Task {
                    if await store.applyTurn(request.turnId, action: request.action), let text = request.redoText {
                        draft = text
                    }
                }
            }
        }
        .modifier(SessionDialogs(store: store, confirmEnd: $confirmEnd, confirmFullAccess: $confirmFullAccess,
                                 configure: { configure(permission: $0) }))
        .accessibilityIdentifier("session.live.view")
    }

    /// R2-3b: the session runs in an isolated copy of its project's directory.
    @ViewBuilder private var copyBadge: some View {
        if let path = facts.copyPath {
            Label("独立副本", systemImage: "square.on.square")
                .font(.system(size: AeroricType.caption, weight: .semibold))
                .foregroundStyle(AeroricColor.accent)
                .padding(.horizontal, AeroricSpace.m)
                .padding(.vertical, 3)
                .background(Capsule(style: .continuous).fill(AeroricColor.accent.opacity(0.12)))
                .background(Capsule(style: .continuous).fill(AeroricColor.canvas))
                .help("这个会话在独立副本里运行：\(path)\n改动在右侧“改动 · 相对原目录”里带回原目录")
                .padding([.horizontal, .top], AeroricSpace.m)
                .accessibilityIdentifier("session.copy")
        }
    }

    /// G4: a remote session talking to an Agent preset through this Mac's gateway.
    @ViewBuilder private var gatewayBadge: some View {
        if let badge = facts.remoteGatewayBadge {
            Label(badge, systemImage: "arrow.left.arrow.right")
                .font(.system(size: AeroricType.caption, weight: .semibold))
                .foregroundStyle(AeroricColor.accent)
                .padding(.horizontal, AeroricSpace.m)
                .padding(.vertical, 3)
                .background(AeroricColor.accent.opacity(0.12), in: Capsule(style: .continuous))
                .help("这个远程会话经 SSH 反向转发使用本机网关和 Agent 预设")
                .padding([.horizontal, .top], AeroricSpace.m)
                .accessibilityIdentifier("session.remote-gateway")
        }
    }

    /// R8: the gateway is answering with a fallback model.
    @ViewBuilder private var downgradeBadge: some View {
        if let badge = facts.downgradeBadge {
            Label(badge, systemImage: "arrow.down.circle")
                .font(.system(size: AeroricType.caption, weight: .semibold))
                .foregroundStyle(AeroricColor.warning)
                .padding(.horizontal, AeroricSpace.m)
                .padding(.vertical, 3)
                .background(AeroricColor.warning.opacity(0.14), in: Capsule(style: .continuous))
                .help(facts.downgradeHelp ?? badge)
                .padding(AeroricSpace.m)
                .accessibilityIdentifier("session.downgrade")
        }
    }

    private var mood: SpriteMood {
        if !store.pending.isEmpty || store.model?.questions.isEmpty == false { return .asking }
        if store.turnActive { return .thinking }
        return facts.lastTurnFailed ? .worried : historyTurns.isEmpty ? .calm : .happy
    }

    /// The 会话信息 button and 更多, and the card they open.
    private var infoCorner: some View {
        VStack(alignment: .trailing, spacing: 0) {
            HStack(spacing: AeroricSpace.s) {
                Button { withAnimation(infoMotion) { showsInfo.toggle() } } label: {
                    HStack(spacing: AeroricSpace.s) {
                        Sprite(SpriteKind(agent: facts.agent), mood, size: 20)
                        Text("会话信息").font(.system(size: AeroricType.secondary, weight: .medium))
                    }
                }
                .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                .accessibilityAddTraits(showsInfo ? .isSelected : [])
                .accessibilityIdentifier("session.info.open")
                moreMenu
            }
            // They float over the conversation: an opaque capsule keeps the text
            // scrolling under them out of sight (2026-11-05).
            .padding(.horizontal, AeroricSpace.xs)
            .background(Capsule(style: .continuous).fill(AeroricColor.canvas)
                .shadow(color: AeroricColor.shadow, radius: 4, y: 1))
            if showsInfo {
                SessionInfoCard(state: store.state, model: store.model, facts: facts, mood: mood, taskID: store.taskID) {
                    withAnimation(infoMotion) { showsInfo = false }
                }
                .padding(.top, AeroricSpace.m)
                // Clear of the composer.
                .padding(.bottom, 130)
                .transition(reduceMotion ? .opacity : .scale(scale: 0.92, anchor: .topTrailing).combined(with: .opacity))
            }
        }
        .padding(AeroricSpace.m)
        // 目检 1209a: the card covered a new approval's buttons; it steps aside.
        .onChange(of: store.pending.map(\.id)) { old, new in
            guard showsInfo, new.contains(where: { !old.contains($0) }) else { return }
            withAnimation(infoMotion) { showsInfo = false }
        }
    }

    private var infoMotion: Animation? {
        reduceMotion ? nil : .spring(response: 0.32, dampingFraction: 0.82)
    }

    private var conversation: some View {
        GeometryReader { proxy in
            let column = TranscriptGeometry.columnWidth(for: proxy.size.width)
            ScrollViewReader { scroller in
                ScrollView {
                    // 2026-10-29: finished turns are spaced apart; the live
                    // turn below keeps the tighter row rhythm.
                    LazyVStack(alignment: .leading, spacing: 40) {
                        if let error = store.historyError {
                            CapsuleErrorLine(error, identifier: "session.history-error",
                                             action: ("重试", { Task { await store.retryHistory() } })) {
                                store.dismissHistoryError()
                            }
                        }
                        if store.hasEarlierHistory || store.historyUnreadable != nil {
                            EarlierHistoryBar(hasEarlier: store.hasEarlierHistory, loading: store.loadingEarlier,
                                              unreadable: store.historyUnreadable) {
                                Task { await store.loadEarlierHistory() }
                            }
                        }
                        if historyItems.isEmpty && liveItems.isEmpty && store.pending.isEmpty && openingPrompt == nil
                            && store.historyError == nil {
                            VStack(spacing: AeroricSpace.l) {
                                if store.loading {
                                    RibbonLoader(size: 64)
                                } else {
                                    Sprite(SpriteKind(agent: facts.agent), .calm, size: 96, lively: true)
                                }
                                Text(store.loading ? "正在打开会话…" : "发一条消息开始")
                                    .font(.system(size: AeroricType.headline, weight: .semibold))
                                    .foregroundStyle(AeroricColor.textSecondary)
                            }
                            .frame(maxWidth: .infinity)
                            .padding(.top, 60)
                        }
                        let turns = historyTurns
                        ForEach(turns) { turn in
                            TranscriptTurnView(
                                turn: markingFailure(turn, last: turn.id == turns.last?.id), column: column,
                                isLatest: turn.id == turns.last?.id && liveItems.isEmpty,
                                expanded: Binding(get: { expandedTurns.contains(turn.id) },
                                                  set: { if $0 { expandedTurns.insert(turn.id) } else { expandedTurns.remove(turn.id) } }),
                                row: { item in historyRow(item, offset: 0, column: column) },
                                sprite: SpriteKind(agent: facts.agent),
                                ledger: ledgerControls(for: turn))
                            .id(turn.id)
                            // R5-2: the turn's reruns, side by side under it.
                            if let record = TurnLedgerText.record(for: turn.stat, in: store.turnRecords) {
                                ForEach(store.rerunGroups.filter { $0.turnId == record.turnId }) { group in
                                    RerunCompareCard(
                                        group: group,
                                        originalKept: record.state != "undone",
                                        onOpen: { store.openTask($0) },
                                        onBringBack: { run, undo in
                                            Task { await store.bringBackRerun(run, undoOriginal: undo ? record.turnId : nil) }
                                        },
                                        onDrop: { runs in Task { await store.dropReruns(runs) } })
                                }
                            }
                        }
                        VStack(alignment: .leading, spacing: AeroricSpace.l) {
                        if let opening = openingPrompt {
                            MessageBubble(role: "user", content: [.text(text: opening)], columnWidth: column)
                        }
                        let rows = LiveRowGrouping.rows(liveItems)
                        ForEach(rows) { row in
                            switch row {
                            case let .item(item): liveRow(item, column: column)
                            case let .tools(id, tools): LiveToolGroup(id: id, tools: tools)
                            case let .work(id, items):
                                LiveWorkRow(id: id, items: items,
                                            active: store.turnActive && row.id == rows.last?.id,
                                            agent: facts.agent)
                            }
                        }
                        ForEach(store.pending, id: \.id) { request in
                            approvalCard(request).id("approval.\(request.id)")
                        }
                        ForEach(store.model?.questions ?? []) { question in
                            LiveQuestionCard(question: question, submitting: store.answering.contains(question.id)) {
                                value, confirmed, cancelled in
                                Task { await store.answer(question.id, value: value, confirmed: confirmed, cancelled: cancelled) }
                            }
                            .id("question.\(question.id)")
                        }
                        if store.turnActive {
                            WorkingLine(kind: SpriteKind(agent: facts.agent), items: liveItems)
                        }
                        }
                        Color.clear.frame(height: 1).id(Self.bottomID)
                            .onAppear { atBottom = true }
                            .onDisappear { atBottom = false }
                    }
                    .frame(width: column)
                    .padding(.vertical, AeroricSpace.xxxl)
                    .padding(.top, topCapsulesHeight)
                    .frame(maxWidth: .infinity)
                }
                // 2026-10-29: no scroll bar; opens at the latest message, and
                // lands there again once history arrives (a reload used to
                // leave the page part-way up).
                .scrollIndicators(.hidden)
                .modifier(OpensAtLatest())
                // 1126b: a resync (停止 in the title bar closes the session)
                // swaps the tall live rows for history. Scrolling to the
                // bottom was not enough: the offset stayed past the shorter
                // content and the page stayed blank, even after scrolling a
                // little. A new scroll view starts at the latest message, as
                // when the session is opened.
                .onAppear { scroller.scrollTo(Self.bottomID, anchor: .bottom) }
                .id(store.resyncs)
                .safeAreaInset(edge: .bottom, spacing: 0) {
                    footer.frame(width: column).padding(.bottom, AeroricSpace.xs).frame(maxWidth: .infinity)
                        .background(alignment: .top) { FooterFade() }
                }
                .onChange(of: liveItems) { _, _ in if atBottom { scroll(scroller, to: Self.bottomID) } }
                .onChange(of: store.history.count) { old, _ in
                    if old == 0 || atBottom { scroller.scrollTo(Self.bottomID, anchor: .bottom) }
                }
                .onChange(of: store.pending.count) { _, count in if count > 0 { scroll(scroller, to: Self.bottomID) } }
                .onChange(of: focusApproval) { _, id in if let id { scroll(scroller, to: "approval.\(id)") } }
                .onReceive(NotificationCenter.default.publisher(for: .aeroricTurnsChanged)) { note in
                    guard note.userInfo?["taskID"] as? String == store.taskID else { return }
                    Task { await store.refreshTurns(again: false) }
                }
                // R2-3b: 交给 Agent 处理 fills the composer; the user sends it.
                .onReceive(NotificationCenter.default.publisher(for: .aeroricPrefillComposer)) { note in
                    guard note.userInfo?["taskID"] as? String == store.taskID,
                          let text = note.userInfo?["text"] as? String, !text.isEmpty else { return }
                    draft = text
                }
                .onChange(of: turnScroll) { _, id in
                    if let id { scroll(scroller, to: id) }
                    turnScroll = nil
                }
            }
        }
        .background(AeroricColor.canvas)
    }

    // MARK: - Rows

    @ViewBuilder private func historyRow(_ item: TranscriptItem, offset: Int, column: CGFloat) -> some View {
        switch item {
        case let .message(_, role, content):
            if role == "user", let delivery = store.model?.landedDelivery(forHistoryText: TranscriptTurns.text(of: item)) {
                VStack(alignment: .trailing, spacing: AeroricSpace.xs) {
                    MessageBubble(role: role, content: content, columnWidth: column)
                    UserEchoLabel(delivery: delivery, steer: .none, withdraw: { _ in }, edit: { _ in })
                        .padding(.trailing, AeroricSpace.s)
                }
                .frame(maxWidth: .infinity, alignment: .trailing)
            } else {
                MessageBubble(role: role, content: content, columnWidth: column)
            }
        case let .tool(call):
            ToolCallLine(call: call, index: offset)
        case let .toolGroup(_, calls):
            ToolGroupLine(calls: calls, firstIndex: offset)
        }
    }

    @ViewBuilder private func liveRow(_ item: LiveItem, column: CGFloat) -> some View {
        switch item {
        case let .userEcho(id, text, steer):
            let delivery = store.model?.delivery(forEcho: id)
            VStack(alignment: .trailing, spacing: AeroricSpace.xs) {
                MessageBubble(role: "user", content: [.text(text: text)], columnWidth: column)
                    .opacity(delivery.flatMap(DeliveryText.userState) == nil ? 1 : 0.6)
                UserEchoLabel(delivery: delivery, steer: steer,
                              withdraw: { target in Task { await store.withdraw(target) } },
                              edit: { target in Task { if let text = await store.takeBack(target) { draft = text } } })
                    .padding(.trailing, AeroricSpace.s)
            }
            .frame(maxWidth: .infinity, alignment: .trailing)
        case let .message(_, text):
            MessageBubble(role: "assistant", content: [.text(text: text)], columnWidth: column)
        case let .thought(id, text, summary):
            LiveThoughtRow(id: id, text: text, summary: summary)
        case let .tool(tool):
            LiveToolLine(tool: tool)
        case let .notice(_, message, recoverable):
            LiveNoticeRow(message: message, recoverable: recoverable)
            if facts.loginOnGateway, let trouble = LiveNoticeRow.loginTrouble(in: message) {
                HStack(spacing: AeroricSpace.m) {
                    Text(trouble)
                        .font(.system(size: AeroricType.secondary))
                        .foregroundStyle(AeroricColor.textSecondary)
                        .lineLimit(1)
                    Button("换个模型") { modelPickerRequest += 1 }
                        .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                        .fixedSize()
                        .accessibilityIdentifier("session.live.login-trouble.switch")
                }
            }
        case let .info(_, level, message):
            LiveInfoRow(level: level, message: message)
        case let .autoApproved(_, kind, summary, subject):
            LiveAutoApprovedRow(kind: kind, summary: summary, revoked: store.revokedGrants.contains(subject)) {
                Task { await store.revokeGrant(subject) }
            }
        case let .handoff(_, reason, checkpoint):
            HandoffCard(reason: reason, checkpoint: checkpoint)
        case let .clarification(_, clarification):
            ClarificationCard(clarification: clarification, onAccept: { accepted, constraints in
                Task { await store.acceptClarification(accepted, constraints: constraints) }
            })
        case let .branchReturned(_, result):
            BranchResultCard(result: result, onSend: { text in Task { _ = try? await store.send(text) } })
        case let .review(_, card):
            ReviewCard(card: card, paused: store.reviewPaused,
                       onSend: { Task { await store.sendReview() } },
                       onRetry: { Task { await store.retryReview() } },
                       onPause: { paused in Task { await store.setReviewPaused(paused) } },
                       onOpen: { store.openTask($0) })
        case let .delegation(_, card):
            DelegationCard(card: card, onOpen: { store.openTask($0) },
                           onSend: { Task { await store.sendDelegation(card.delegationId) } },
                           onStop: { Task { await store.stopDelegation(card.delegationId) } },
                           onRedo: { note in Task { await store.redoDelegation(card.delegationId, note: note) } },
                           onAck: { Task { await store.ackDelegationProbes(card.delegationId) } },
                           onSettle: { id, state in Task { await store.settleDelegationAcceptance(card, id: id, state: state) } },
                           onOpenArtifact: { ref in Task { await store.openDeliverable(card, ref) } },
                           loadMemoryUses: { await store.memoryUses(card) },
                           onOpenMemory: { store.openMemory($0) })
        case let .unknown(_, kind):
            LiveNoticeRow(message: "未识别的内容：\(kind)", recoverable: true)
        }
    }

    private func approvalCard(_ request: LivePendingPermission) -> some View {
        LiveApprovalCard(
            request: request, phase: store.approvals.phase(request.id), enabled: true,
            agentLabel: store.family == "omp" ? "omp · \(request.kind)" : nil,
            onAlways: request.kind == LiveBrowserApproval.siteKind
                ? { Task { await store.browserAlways(request.id) } }
                : request.kind == LiveComputerApproval.appKind
                ? { Task { await store.computerAlways(request.id) } } : nil,
            preview: browserPreviews[request.id],
            onDecide: { decision in Task { await store.respond(request.id, decision) } },
            onBeginDeny: { store.beginDeny(request.id) },
            onReason: { store.editReason(request.id, $0) },
            onCancelDeny: { store.cancelDeny(request.id) }
        )
        .task(id: request.id) {
            guard browserPreviews[request.id] == nil else { return }
            // 浏览器 / 桌面的对外动作卡：附上动作前的截图。
            let data: Data? = switch request.kind {
            case LiveBrowserApproval.commitKind: await store.browserApprovalFrame(request.id)
            case LiveComputerApproval.commitKind: await store.computerApprovalFrame(request.id)
            default: nil
            }
            guard let data, let image = NSImage(data: data) else { return }
            browserPreviews[request.id] = image
        }
    }

    // MARK: - Footer

    private var suggestions: [SlashCommand.Suggestion] {
        SlashCommand.suggestions(for: draft, family: store.family, capabilities: store.capabilities)
    }

    private var footer: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            if let notice = store.rerunNotice {
                Label(notice, systemImage: "arrow.triangle.branch")
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .lineLimit(2)
                    .padding(.horizontal, AeroricSpace.l)
                    .onTapGesture { store.rerunNotice = nil }
                    .accessibilityIdentifier("session.live.rerun-notice")
            }
            if let notice = moveNotice {
                Label(notice, systemImage: "arrow.triangle.swap")
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .padding(.horizontal, AeroricSpace.l)
                    .accessibilityIdentifier("session.live.move-notice")
            }
            if let problem = store.connectionProblem {
                Label(problem, systemImage: "wifi.exclamationmark")
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.warning)
            }
            if store.turnActive, let text = LiveLoop.of(store.model?.turnToolSignatures ?? []).text {
                Label(text, systemImage: "arrow.triangle.2.circlepath")
                    .font(.system(size: AeroricType.secondary))
                    .foregroundStyle(AeroricColor.warning)
                    .padding(.horizontal, AeroricSpace.l)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityIdentifier("session.live.loop")
            }
            TimelineView(.periodic(from: .now, by: 30)) { context in
                let stall = LiveStall.of(turnActive: store.turnActive, waitingOnUser: !store.pending.isEmpty,
                                         lastActivityAtMs: store.model?.lastActivityAtMs, since: store.openedAtMs,
                                         nowMs: UInt64(context.date.timeIntervalSince1970 * 1000))
                if let text = stall.text {
                    Label(text, systemImage: "hourglass")
                        .font(.system(size: AeroricType.secondary))
                        .foregroundStyle(stall.isSevere ? AeroricColor.danger : AeroricColor.warning)
                        .padding(.horizontal, AeroricSpace.l)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityIdentifier("session.live.stall")
                }
            }
            // 目检 1211d: "N 轮待验收" floated over the conversation and hid
            // the card headers under it; it sits in the bar above the composer.
            let pending = TurnLedgerText.pending(store.turnRecords)
            if !store.turnActive, let changes = store.model?.lastTurnChanges {
                HStack(alignment: .firstTextBaseline, spacing: AeroricSpace.s) {
                    LiveTurnChangesRow(changes: changes)
                    if pending > 0 {
                        TurnPendingCapsule(count: pending) { turnScroll = earliestPendingTurn }
                    }
                    Button {
                        Task { await store.requestReview() }
                    } label: {
                        Label("请人审查", systemImage: "eye")
                    }
                    .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                    .fixedSize()
                    .disabled(store.model?.reviewOpen == true)
                    .help("让另一族的 Agent 只读审查上一轮改动")
                    .accessibilityIdentifier("session.live.review.request")
                    if let selection = store.autoCheck {
                        LiveAutoCheckMenu(selection: selection) { next in
                            Task { await store.setAutoCheck(next) }
                        }
                        .padding(.trailing, AeroricSpace.l)
                    }
                }
            }
            else if pending > 0 || (!store.turnActive && store.model?.hasReview == true) {
                // 目检 1211f: after a reopen there is no 上一轮改动, but 请人审查
                // stays where it was (the host reviews the last round's turn).
                // 目检 1211g: both on the right, side by side, as in the row
                // with 上一轮改动 — apart they did not read as one bar.
                HStack(spacing: AeroricSpace.s) {
                    Spacer(minLength: 0)
                    if pending > 0 {
                        TurnPendingCapsule(count: pending) { turnScroll = earliestPendingTurn }
                    }
                    if !store.turnActive, store.model?.hasReview == true {
                        Button {
                            Task { await store.requestReview() }
                        } label: {
                            Label("请人审查", systemImage: "eye")
                        }
                        .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                        .fixedSize()
                        .disabled(store.model?.reviewOpen == true)
                        .help("再审查上一轮审过的改动")
                        .accessibilityIdentifier("session.live.review.request")
                    }
                }
                .padding(.horizontal, AeroricSpace.l)
            }
            if let check = store.model?.lastAutoCheck {
                LiveAutoCheckRow(check: check, stale: check.isStale(given: store.model?.lastTurnChanges)) { report in
                    Task {
                        do { _ = try await store.send(report) } catch { store.errorText = "发送失败：\(error)" }
                    }
                }
            }
            // 2026-10-29: notices above, then the composer (or why it is
            // closed), and the 统计栏 always last, right under it — a session
            // that has ended keeps its figures.
            VStack(spacing: AeroricSpace.xs) {
                if let item = store.remembered { RememberedCard(item: item, store: store) }
                if let login = store.expiredLogin {
                    LoginBar(login: login) { loginHelp = login }
                }
                if let notice = store.deliveryNotice {
                    DeliveryBar(notice: notice) { action in
                        Task {
                            if action == .edit, let first = notice.ids.first {
                                if let text = await store.takeBack(first) { draft = text }
                            } else {
                                await store.actOnDeliveries(action, ids: notice.ids)
                            }
                        }
                    }
                }
                if let writer = store.sharedWriter {
                    HStack(spacing: AeroricSpace.s) {
                        Image(systemName: "person.2")
                        Text("「\(writer.title)」也在这个目录里写文件，可能互相覆盖")
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Spacer(minLength: 0)
                        Button { store.dismissSharedWriter() } label: { Image(systemName: "xmark") }
                            .buttonStyle(.plain)
                            .help("知道了")
                    }
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.warning)
                    .padding(.horizontal, AeroricSpace.l)
                    .frame(height: 30)
                    .background(Capsule(style: .continuous).fill(AeroricColor.warning.opacity(0.12)))
                    .accessibilityIdentifier("session.live.shared-writer")
                }
                LiveRunawayBar(alerts: store.runawayAlerts(),
                               summarize: { Task { await store.askForSummary() } },
                               dismiss: { store.dismissRunaway($0) })
                if let blocked = store.state?.resumeBlocked, store.state?.live == false {
                    Label(blocked, systemImage: "lock")
                        .font(.system(size: AeroricType.secondary))
                        .foregroundStyle(AeroricColor.textSecondary)
                        .textSelection(.enabled)
                        .padding(.horizontal, AeroricSpace.l)
                        .frame(maxWidth: .infinity, minHeight: 40, alignment: .leading)
                        .glassSurface(.floatingCard, in: AeroricRadius.shape(AeroricRadius.l))
                        .accessibilityIdentifier("session.live.resume-blocked")
                } else {
                    ComposerScope { composer }
                }
                statsBar
            }
        }
    }

    /// 1124: while a turn runs the bar ticks every second (time, speed,
    /// steps of the running turn); otherwise it redraws only on updates.
    @ViewBuilder private var statsBar: some View {
        if store.turnActive {
            TimelineView(.periodic(from: .now, by: 1)) { context in
                statsBar(nowMs: UInt64(context.date.timeIntervalSince1970 * 1000))
            }
        } else {
            statsBar(nowMs: nil)
        }
    }

    private func statsBar(nowMs: UInt64?) -> some View {
        let counts = turnAndStepCounts
        let usage = UsageSummary.merged(live: store.model?.usage, transcript: store.transcriptStats)
        let stats = store.transcriptStats.map(SessionStats.init(transcript:)) ?? store.model?.stats ?? SessionStats()
        let running = nowMs.flatMap {
            RunningTurn.make(live: store.model?.stats, transcript: store.transcriptStats,
                             turnActive: store.turnActive, nowMs: $0)
        }
        return SessionStatsBar(usage: usage, stats: stats, turns: counts.turns, steps: counts.steps, running: running)
    }

    /// B4-2: "#…" offers the roles and harnesses a delegation can go to.
    private var hashSuggestions: [String] { DelegationText.suggestions(draft, roles: store.delegationRoles) }

    private var hashList: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(hashSuggestions, id: \.self) { name in
                // B3-3: hover shows the capsule every list row uses.
                HoverCapsuleRow(selected: false, height: 26, action: { draft = "#\(name) " }) {
                    HStack {
                        Text("#\(name)").font(AeroricType.mono(AeroricType.code))
                        Text(store.delegationRoles.first { $0.name == name }?.description ?? "交给这个 Harness 做")
                            .foregroundStyle(AeroricColor.textTertiary)
                            .lineLimit(1)
                        Spacer()
                    }
                    .font(.system(size: AeroricType.secondary))
                }
            }
        }
        .padding(AeroricSpace.s)
        .glassSurface(.popover, in: AeroricRadius.shape(AeroricRadius.m))
        .accessibilityIdentifier("session.live.delegate")
    }

    /// E12: "@…" offers the project's other tasks.
    private var mentionSuggestions: [TaskMention.Option] {
        TaskMention.suggestions(draft, options: facts.referableTasks, picked: references)
    }

    private var mentionList: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(mentionSuggestions) { option in
                HoverCapsuleRow(selected: false, height: 26, action: {
                    references.append(option)
                    draft = TaskMention.removingQuery(draft)
                }) {
                    HStack(spacing: AeroricSpace.s) {
                        Image(systemName: "at").foregroundStyle(AeroricColor.textTertiary)
                        Text(option.title).lineLimit(1).truncationMode(.tail)
                        Spacer()
                    }
                    .font(.system(size: AeroricType.secondary))
                }
                .accessibilityIdentifier("session.live.mention.\(option.id)")
            }
        }
        .padding(AeroricSpace.s)
        .glassSurface(.popover, in: AeroricRadius.shape(AeroricRadius.m))
        .accessibilityIdentifier("session.live.mention")
    }

    /// E12: the picked tasks above the composer; × takes one out.
    private var referenceChips: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: AeroricSpace.s) {
                ForEach(references) { option in
                    HStack(spacing: AeroricSpace.xs) {
                        Image(systemName: "at")
                        Text(option.title).lineLimit(1).frame(maxWidth: 180, alignment: .leading)
                        Button {
                            references.removeAll { $0.id == option.id }
                        } label: {
                            Image(systemName: "xmark").font(.system(size: 9, weight: .semibold))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("不再引用\(option.title)")
                        .accessibilityIdentifier("session.live.unreference.\(option.id)")
                    }
                    .font(.system(size: AeroricType.secondary))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .padding(.horizontal, AeroricSpace.m)
                    .frame(height: 24)
                    .background(AeroricColor.layer2, in: Capsule(style: .continuous))
                }
            }
        }
        .scrollIndicators(.hidden)
        .help("这条消息引用的任务：Agent 这一轮会读它们")
        .accessibilityIdentifier("session.live.references")
    }

    @ViewBuilder private var composer: some View {
        if !suggestions.isEmpty { suggestionList }
        if !hashSuggestions.isEmpty { hashList }
        if !mentionSuggestions.isEmpty { mentionList }
        if !references.isEmpty { referenceChips }
        ComposerCard(
            text: Binding(get: { typing.text }, set: { typing.text = $0 }), placeholder: store.turnActive ? "补充说明会发给正在进行的这一轮…" : "继续对话，输入 / 使用命令，@ 引用任务",
            isEditable: store.state != nil, sendState: sendState, identifierPrefix: "session.live",
            onSend: { send() }, onStop: { Task { await store.interrupt() } },
            onSendAfterTurn: store.turnActive ? { send(afterTurn: true) } : nil,
            steerNote: store.capabilities.entry("steer").flatMap { $0.state == "degraded" ? $0.note : nil },
            builtins: skillBook?.callWords ?? []
        ) {
            HStack(spacing: AeroricSpace.xs) {
                modelPicker
                permissionPicker
                effortPicker
            }
        }
    }

    private var sendState: ComposerSendState {
        if store.state == nil { return .blocked("正在打开会话") }
        if store.stopping && store.turnActive { return .stopping }
        return store.turnActive && draft.isEmpty ? .running : .ready
    }

    private var suggestionList: some View {
        SlashSuggestionPopup(suggestions: suggestions, identifier: "session.live.slash") { suggestion in
            draft = suggestion.command
            send()
        }
    }

    private var modelPicker: some View {
        ComposerPicker(title: store.model?.config.model ?? "模型", systemImage: "cpu",
                       menu: LivePickerOptions.allModels(facts, current: store.model?.config.model),
                       identifier: "session.live.model") { id in
            guard let target = LivePickerOptions.moveTarget(id),
                  let source = facts.modelSources.first(where: { $0.key == target.source }) else {
                // 目检 1129a: an earlier move's notice named the model this replaces.
                moveNotice = nil
                return configure(model: id)
            }
            // 2026-10-30: the host decides — in place on the login's gateway
            // configuration, one move onto it, or the old move; it asks only
            // when the context needs a handoff or the move crosses logins.
            Task { @MainActor in
                do {
                    let plan = try await store.planSwitch(model: target.model, configID: source.configID)
                    if plan.inPlace {
                        configure(model: target.model)
                        moveNotice = "已换到 \(target.model)，下一条消息开始生效"
                        return
                    }
                    var destination = source
                    destination.configID = plan.configID
                    let move = PendingMove(source: destination, model: target.model, handoff: plan.handoff)
                    if plan.confirm { pendingMove = move } else { perform(move) }
                } catch {
                    store.errorText = "换模型失败：\(error)"
                }
            }
        }
            .id("model-\(modelPickerRequest)")
            .confirmationDialog(pendingMove.map { "换到\($0.source.isLogin ? "本机登录" : "第三方")的 \($0.model)？" } ?? "",
                                isPresented: Binding(get: { pendingMove != nil }, set: { if !$0 { pendingMove = nil } }),
                                presenting: pendingMove) { move in
                Button("换过去") { perform(move) }
                Button("取消", role: .cancel) {}
            } message: { move in
                Text(move.handoff
                     ? "当前上下文超出 \(move.model) 的窗口：完整记录会存为交接文件，下一条消息带上摘要和文件位置。"
                     : "当前会话会原样搬过去继续，原模型不再调用；新模型第一轮会读完整上下文。")
            }
    }

    private func perform(_ move: PendingMove) {
        Task { @MainActor in
            do {
                let mode = try await store.moveSource(configID: move.source.configID, model: move.model)
                moveNotice = mode == "handoff"
                    ? "已换到 \(move.model)：上下文超出新模型的窗口，完整记录已存为交接文件，下一条消息会带上"
                    : "已换到 \(move.model)，下一条消息开始生效"
            } catch {
                store.errorText = "换模型失败：\(error)"
            }
        }
    }

    @ViewBuilder private var permissionPicker: some View {
        let current = store.model?.config.permission
        if store.model?.permissionLocked == true {
            Label("\(current.map(ComposerPickerOptions.permissionTitle) ?? "权限") · 本会话固定", systemImage: "lock")
                .font(.system(size: AeroricType.secondary, weight: .medium))
                .foregroundStyle(AeroricColor.textSecondary)
                .padding(.horizontal, AeroricSpace.l)
                .frame(height: 28)
                .background(AeroricColor.layer2, in: Capsule(style: .continuous))
                .help("omp 的权限在会话开始时确定，想换档请新建会话。")
                .accessibilityIdentifier("session.live.permission.locked")
        } else {
            unlockedPermissionPicker(current)
        }
    }

    private func unlockedPermissionPicker(_ current: String?) -> some View {
        ComposerPicker(title: current.map(ComposerPickerOptions.permissionTitle) ?? "权限",
                              systemImage: "lock.shield", menu: LivePickerOptions.permissions(current: current, capabilities: store.capabilities),
                              identifier: "session.live.permission") { id in
            guard let permission = LivePermission(rawValue: id), id != current else { return }
            if permission == .fullAccess { confirmFullAccess = true } else { configure(permission: permission) }
        }
        .id("permission-\(permissionPickerRequest)")
    }

    @ViewBuilder private var effortPicker: some View {
        let current = store.model?.config.effort
        if let menu = LivePickerOptions.efforts(facts.efforts, current: current, editable: codex || store.family == "omp") {
            ComposerPicker(title: current.map(ComposerPickerOptions.effortTitle) ?? "推理强度", systemImage: "brain",
                           menu: menu, identifier: "session.live.effort") { configure(effort: $0) }
        }
    }

    private var moreMenu: some View {
        Menu {
            Button("导出 Markdown", systemImage: "square.and.arrow.up") { Task { await store.export() } }
            Button("重新读取", systemImage: "arrow.clockwise") { Task { await store.open() } }
            Divider()
            Button("结束会话…", systemImage: "stop.circle", role: .destructive) { confirmEnd = true }
        } label: {
            Image(systemName: "ellipsis").frame(width: 26, height: 26)
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .accessibilityLabel("会话操作")
        .accessibilityIdentifier("session.live.more")
    }

    // MARK: - Actions

    private func send(afterTurn: Bool = false) {
        let text = draft
        guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        // Below the native-session minimum the agent cannot run: keep the draft
        // and send it once the one-click upgrade succeeds.
        if let upgrades, let harness = upgrades.harness(forFamily: store.family), harness.status == .required {
            upgrades.whenUpgraded(harness.agent, key: store.taskID) { send(afterTurn: afterTurn) }
            store.errorText = "\(harness.title) 需要先升级，升级完成后会自动发送这条消息"
            return
        }
        let picked = references
        draft = ""
        references = []
        // "下一条消息开始生效" is said of this message.
        moveNotice = nil
        Task { @MainActor in
            do {
                switch try await store.send(text, afterTurn: afterTurn, references: picked.map(\.id)) {
                case .sent, .ranCommand, .clearedToNewSession: break
                case .openModelPicker: modelPickerRequest += 1
                case .openPermissionPicker: permissionPickerRequest += 1
                }
            } catch {
                draft = text
                references = picked
                store.errorText = "发送失败：\(error)"
            }
        }
    }

    private func configure(model: String? = nil, permission: LivePermission? = nil, effort: String? = nil) {
        Task { @MainActor in
            do { try await store.configure(model: model, permission: permission, effort: effort) } catch {
                store.errorText = "修改失败：\(error)"
            }
        }
    }

    private func scroll(_ scroller: ScrollViewProxy, to id: String) {
        withAnimation(AeroricMotion.animation(AeroricMotion.standard, reduceMotion: reduceMotion)) {
            scroller.scrollTo(id, anchor: id == Self.bottomID ? .bottom : .center)
        }
    }
}

/// The session page's confirmations and error alert, kept out of `body`.
private struct SessionDialogs: ViewModifier {
    let store: LiveSessionStore
    @Binding var confirmEnd: Bool
    @Binding var confirmFullAccess: Bool
    let configure: (LivePermission) -> Void

    func body(content: Content) -> some View {
        content
        .alert("结束这个会话？", isPresented: $confirmEnd) {
            Button("结束会话", role: .destructive) { Task { await store.endSession() } }
            Button("取消", role: .cancel) {}
        } message: {
            Text("会停止当前的一轮并释放 Agent 进程。任务和会话记录都会保留，之后发消息会接着这个会话继续。")
        }
        .alert("切换到完全访问？", isPresented: $confirmFullAccess) {
            Button("切换", role: .destructive) { configure(.fullAccess) }
            Button("取消", role: .cancel) {}
        } message: {
            Text("下一轮起 Agent 执行命令和改文件都不再询问你。")
        }
        .alert("操作失败", isPresented: Binding(get: { store.errorText != nil }, set: { if !$0 { store.errorText = nil } })) {
            Button("好", role: .cancel) {}
        } message: {
            Text(store.errorText ?? "")
        }
    }
}

/// A move across sources waiting for confirmation (2026-10-29).
struct PendingMove: Equatable {
    let source: LiveModelSource
    let model: String
    /// The context will not fit the new window (D9).
    var handoff = false
}

/// The height of the capsules over the conversation's top (目检 1202a).
private struct TopCapsulesHeightKey: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}

/// The page colour behind the composer and 统计栏, fading in just above
/// them (2026-10-29): text scrolling down slips out of sight instead of
/// showing through the glass composer.
struct FooterFade: View {
    static let height: CGFloat = 36

    var body: some View {
        VStack(spacing: 0) {
            LinearGradient(colors: [AeroricColor.canvas.opacity(0), AeroricColor.canvas],
                           startPoint: .top, endPoint: .bottom)
                .frame(height: Self.height)
            AeroricColor.canvas
        }
        .padding(.top, -Self.height)
        .allowsHitTesting(false)
    }
}

/// B5-1: what `/记住` kept — it did not go to the model, and sessions that
/// start or resume from now on carry it.
private struct RememberedCard: View {
    let item: LiveMemoryItem
    let store: LiveSessionStore

    var body: some View {
        HStack(spacing: AeroricSpace.m) {
            Image(systemName: "brain")
                .foregroundStyle(AeroricColor.accent)
            Text("已记住 · \(item.projectId == nil ? "全局" : "本项目")：\(item.text)")
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(maxWidth: .infinity, alignment: .leading)
                .help("没有发给模型；之后新开或恢复的会话会带上这条")
            if item.projectId != nil {
                Button("改为全局") { Task { await store.makeRememberedGlobal() } }
                    .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                    .fixedSize()
            }
            Button("撤销") { Task { await store.undoRemembered() } }
                .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                .fixedSize()
            Button {
                store.dismissRemembered()
            } label: {
                Image(systemName: "xmark").foregroundStyle(AeroricColor.textTertiary)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("关闭")
        }
        .font(.system(size: AeroricType.secondary))
        .padding(.horizontal, AeroricSpace.l)
        .frame(height: 34)
        .glassSurface(.floatingCard, in: Capsule(style: .continuous))
        .accessibilityIdentifier("session.live.remembered")
    }
}

/// 2026-12-09: the live page's draft and picked references.
@Observable @MainActor
final class LiveComposerDraft {
    var text = ""
    var references: [TaskMention.Option] = []
}

/// Evaluates `content` as its own view: what it reads (the draft) redraws
/// it alone, not the page that holds it.
struct ComposerScope<Content: View>: View {
    @ViewBuilder let content: () -> Content
    var body: some View { content() }
}
