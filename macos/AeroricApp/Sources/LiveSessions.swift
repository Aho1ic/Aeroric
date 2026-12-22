import AeroricClient
import AeroricProtocol
import AeroricUI

/// R2-2: the changes page talks to the host through the sessions client.
extension SessionsClient: ChangesActions {}
/// B6: so does the 交付物 section.
extension SessionsClient: ArtifactActions {}

/// 项目首页 (2026-12-22).
extension AppServices: ProjectHomeActions {
    func projectDeliverables(projectID: String) async throws -> LiveProjectDeliverables {
        guard let client = sessionsClient else { throw ProjectError.notConnected }
        return try await client.projectDeliverables(projectId: projectID)
    }

    func exportDeliverable(_ file: LiveDeliveredFile) async throws -> LiveArtifactExport {
        guard let client = sessionsClient else { throw ProjectError.notConnected }
        return try await client.exportArtifact(taskId: file.taskId, artifactId: file.artifactId, version: file.version)
    }

    func setProjectGoal(projectID: String, goal: String?) async throws {
        guard let client = workspaceClient else { throw ProjectError.notConnected }
        try await client.updateProjectMeta(projectId: projectID, ["goal": goal.map { .string($0) } ?? .null])
        await refreshWorkspace()
    }
}
extension SessionsClient: MemoryUseActions {}
/// 浏览器操作 v1：浏览器面板。
extension SessionsClient: BrowserActions {}
/// 桌面操作 v1：“电脑”面板。
extension SessionsClient: ComputerActions {}
import AppKit
import Foundation
import UserNotifications

/// N4 宿主接线：原生结构化会话页走 `session.*`（SessionsClient），视图只拿
/// `LiveSessionActions`，不持有连接（INV-02）。
@MainActor
struct HostLiveSessionActions: LiveSessionActions {
    let services: AppServices

    private func client() throws -> SessionsClient {
        guard let client = services.sessionsClient else { throw AppServices.ProjectError.notConnected }
        return client
    }

    func state(taskID: String) async throws -> LiveSessionState {
        let state = try await client().state(taskId: taskID)
        services.liveStructured[taskID] = state.structured
        return state
    }

    func updates(taskID: String, after: UInt64) async throws -> LiveUpdatesBatch {
        try await client().updates(taskId: taskID, after: after)
    }

    func history(taskID: String) async throws -> [AeroricUI.SessionMessage] {
        try await historyWithStats(taskID: taskID).messages
    }

    func historyWithStats(taskID: String) async throws
        -> (messages: [AeroricUI.SessionMessage], stats: SessionTranscriptStats?) {
        let page = try await client().fullHistory(taskId: taskID)
        return (page.messages.map(SessionBlockMapping.message), page.stats)
    }

    func history(taskID: String, pages: Int) async throws -> LiveHistory {
        let page = try await client().fullHistory(taskId: taskID, maxPages: pages)
        return LiveHistory(messages: page.messages.map(SessionBlockMapping.message), stats: page.stats,
                           hasEarlier: page.hasMore && page.nextCursor != nil, unreadable: page.unreadable)
    }

    func prompt(taskID: String, text: String, afterTurn: Bool, references: [String]) async throws -> LivePromptReceipt {
        try await client().prompt(taskId: taskID, text: text, afterTurn: afterTurn, references: references)
    }
    func interrupt(taskID: String) async throws { try await client().interrupt(taskId: taskID) }

    func respond(taskID: String, requestID: String, decision: LiveDecision, reason: String?) async throws {
        try await client().respond(taskId: taskID, requestId: requestID, decision: decision, reason: reason)
    }

    func answer(taskID: String, questionID: String, value: String?, confirmed: Bool?, cancelled: Bool) async throws {
        try await client().answer(taskId: taskID, questionId: questionID, value: value, confirmed: confirmed,
                                  cancelled: cancelled)
    }

    func revokeGrant(taskID: String, subject: String) async throws {
        try await client().revokeGrant(taskId: taskID, subject: subject)
    }

    func configure(taskID: String, model: String?, permission: LivePermission?, effort: String?) async throws {
        try await client().configure(taskId: taskID, model: model, permission: permission, effort: effort)
    }

    func planSwitch(taskID: String, model: String, configID: String?) async throws -> LiveSwitchPlan {
        let plan = try await client().planSwitch(taskId: taskID, model: model, configId: configID)
        return LiveSwitchPlan(inPlace: plan.inPlace, configID: plan.configId, handoff: plan.handoff, confirm: plan.confirm)
    }

    func moveSource(taskID: String, configID: String?, model: String) async throws -> String {
        let mode = try await client().moveSource(taskId: taskID, configId: configID, model: model)
        await services.refreshWorkspace()
        return mode
    }

    func command(taskID: String, command: LiveCommand) async throws {
        try await client().command(taskId: taskID, command: command)
    }

    func close(taskID: String) async throws { try await client().close(taskId: taskID) }

    func export(taskID: String) async throws {
        guard let out = services.chooseSessionExportPath(taskID: taskID) else { return }
        try await client().exportSession(taskId: taskID, out: out)
        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: out)])
    }

    func startNewSession(like taskID: String) { services.requestedNewSessionLike = taskID }

    func lastAutoCheck(taskID: String) async throws -> LiveSessionUpdate? {
        try await client().lastAutoCheck(taskId: taskID)
    }

    func autoCheck(taskID: String) async throws -> LiveAutoCheckSelection? {
        let choice = try await client().autoCheck(taskId: taskID)
        return LiveAutoCheckSelection(tests: choice.tests, diagnostics: choice.diagnostics)
    }

    func setAutoCheck(taskID: String, _ selection: LiveAutoCheckSelection) async throws {
        try await client().setAutoCheck(taskId: taskID, tests: selection.tests, diagnostics: selection.diagnostics)
    }

    func checkpoint(taskID: String) async throws -> LiveCheckpoint? {
        try await client().checkpoint(taskId: taskID).checkpoint
    }

    func acceptClarification(taskID: String, acceptance: [LiveAcceptance], constraints: [String]) async throws {
        try await client().acceptClarification(taskId: taskID, acceptance: acceptance, constraints: constraints)
    }

    func reviewCard(taskID: String) async throws -> LiveReviewCard? {
        try await client().review(taskId: taskID).card
    }

    func reviewPaused(taskID: String) async throws -> Bool {
        try await client().review(taskId: taskID).settings?.paused ?? false
    }

    func setReviewPaused(taskID: String, _ paused: Bool) async throws {
        try await client().setReview(taskId: taskID, paused: paused)
    }

    func requestReview(taskID: String) async throws {
        try await client().reviewAction("review.request", taskId: taskID)
    }

    func sendReview(taskID: String) async throws {
        try await client().reviewAction("review.send", taskId: taskID)
    }

    func retryReview(taskID: String) async throws {
        try await client().reviewAction("review.retry", taskId: taskID)
    }

    func delegate(taskID: String, contract: LiveDelegationContract) async throws {
        try await client().startDelegation(taskId: taskID, contract: contract)
        await services.refreshWorkspace()
    }

    func stopDelegation(taskID: String, delegationID: String) async throws {
        try await client().delegationAction("delegation.stop", taskId: taskID, delegationId: delegationID)
    }

    func sendDelegation(taskID: String, delegationID: String) async throws {
        try await client().delegationAction("delegation.send", taskId: taskID, delegationId: delegationID)
    }

    func redoDelegation(taskID: String, delegationID: String, note: String) async throws {
        try await client().delegationAction("delegation.redo", taskId: taskID, delegationId: delegationID, note: note)
    }

    func deliveries(taskID: String) async throws -> [LiveDelivery] {
        try await client().deliveryList(taskId: taskID)
    }

    func deliveryAction(_ method: String, id: String) async throws {
        try await client().deliveryAction(method, id: id)
    }

    func capabilities(family: String) async throws -> LiveCapabilities {
        try await client().capabilities(family: family)
    }

    /// B2-4: an SSH project's session asks for the remote table.
    func capabilities(taskID: String, family: String) async throws -> LiveCapabilities {
        let project = services.taskStore.tasks.first { $0.id == taskID }?.projectID
        let remote = CapabilityPlace.isRemote(projectPath: services.projectPath(project))
        return try await client().capabilities(family: family, remote: remote)
    }

    func expiredLogin(taskID: String) async throws -> ExpiredLogin? {
        try await client().loginState(taskId: taskID).first
    }

    func turns(taskID: String) async throws -> [LiveTurnRecord] {
        try await client().turns(taskId: taskID)
    }

    func startRerun(taskID: String, turnID: String, message: String, original: String?, brief: Bool,
                    choices: [LiveRerunChoice]) async throws -> LiveRerunStarted {
        try await client().startRerun(taskId: taskID, turnId: turnID, message: message, original: original,
                                      brief: brief,
                                      choices: choices)
    }

    func reruns(taskID: String) async throws -> [LiveRerunGroup] {
        try await client().reruns(taskId: taskID)
    }

    func refreshConfigurations(taskID: String) async {
        guard let project = services.taskStore.tasks.first(where: { $0.id == taskID })?.projectID else { return }
        await services.loadSessionConfigurations(projectID: project)
    }

    func bringAll(taskID: String) async throws -> (applied: Int, conflicts: Int) {
        try await client().bringAll(taskId: taskID)
    }

    func removeCopy(taskID: String) async throws -> Int {
        try await client().removeCopy(taskId: taskID)
    }

    func turnPlan(taskID: String, turnID: String, action: String, apply: Bool) async throws -> LiveTurnPlan {
        try await client().turnPlan(taskId: taskID, turnId: turnID, action: action, apply: apply)
    }

    func acceptTurn(taskID: String, turnID: String) async throws {
        try await client().acceptTurn(taskId: taskID, turnId: turnID)
    }

    func delegationRoles() async throws -> [LiveDelegationRole] {
        try await client().delegationRoles()
    }

    func ackDelegationProbes(taskID: String, delegationID: String) async throws {
        try await client().delegationAction("delegation.ackProbes", taskId: taskID, delegationId: delegationID)
    }

    func setObligation(taskID: String, id: String, state: String) async throws {
        try await client().setObligation(taskId: taskID, id: id, state: state)
    }

    func exportArtifact(taskID: String, artifactID: String, version: Int?) async throws -> LiveArtifactExport {
        try await client().exportArtifact(taskId: taskID, artifactId: artifactID, version: version)
    }

    func delegationCards(taskID: String) async throws -> [LiveDelegationCard] {
        try await client().delegations(taskId: taskID).cards
    }

    func remember(taskID: String, text: String, kind: String) async throws -> LiveMemoryItem {
        let project = services.taskStore.tasks.first { $0.id == taskID }?.projectID
        let item = try await client().remember(projectId: project, kind: kind, text: text,
                                               taskId: taskID, source: "/记住 \(text)")
        await services.memoryStore.reload()
        return item
    }

    func makeMemoryGlobal(id: String) async throws {
        try await client().memoryAction("memory.move", id: id)
    }

    func undoMemory(id: String) async throws {
        try await client().memoryAction("memory.undo", id: id)
    }

    func openTask(_ taskID: String) {
        services.requestedSelection = SessionNavigation.task(taskID)
    }

    func browserDecide(taskID: String, requestID: String, scope: String) async throws {
        try await client().browserDecide(taskId: taskID, requestId: requestID, scope: scope)
    }

    func browserApprovalFrame(taskID: String, requestID: String) async -> Data? {
        try? await client().browserReceiptFrame(taskId: taskID, receiptId: LiveBrowserApproval.receiptID(requestID),
                                                after: false)
    }

    func computerDecide(taskID: String, requestID: String, scope: String) async throws {
        try await client().computerDecide(taskId: taskID, requestId: requestID, scope: scope)
    }

    func computerApprovalFrame(taskID: String, requestID: String) async -> Data? {
        try? await client().computerReceiptFrame(taskId: taskID, receiptId: LiveComputerApproval.receiptID(requestID),
                                                 after: false)
    }

    func memoryUses(taskID: String) async throws -> [LiveMemoryUse] {
        try await client().memoryUses(taskId: taskID)
    }

    func openMemory(_ item: LiveMemoryItem) {
        services.openMemory(item: item)
    }
}

extension AppServices {
    /// Where to save a session's Markdown export; nil when the user cancels.
    /// The export used to land in a temporary directory nobody was told about.
    func chooseSessionExportPath(taskID: String) -> String? {
        let title = taskStore.tasks.first { $0.id == taskID }?.title ?? "session"
        let safe = title.components(separatedBy: CharacterSet(charactersIn: "/:\\\n\r\t")).joined(separator: " ")
            .trimmingCharacters(in: .whitespaces)
        let panel = NSSavePanel()
        panel.nameFieldStringValue = String((safe.isEmpty ? "session" : safe).prefix(60)) + ".md"
        panel.canCreateDirectories = true
        panel.isExtensionHidden = false
        guard panel.runModal() == .OK, let url = panel.url else { return nil }
        return url.pathExtension.lowercased() == "md" ? url.path : url.path + ".md"
    }

    /// Asks the host whether this task runs as a structured session.
    /// A failed read is retried before the page falls back to the terminal: a
    /// task the App sees right after submitting may not be committed yet, and
    /// the connection may still be attaching. One failure used to pin the
    /// terminal page for the App's lifetime (N6a).
    func resolveLive(taskID: String) async {
        guard liveCapability, liveStructured[taskID] == nil else { return }
        for attempt in 0..<5 {
            if let client = sessionsClient, let state = try? await client.state(taskId: taskID) {
                if liveStructured[taskID] == nil { liveStructured[taskID] = state.structured }
                return
            }
            try? await Task.sleep(nanoseconds: 300_000_000 << UInt64(attempt))
            if Task.isCancelled || liveStructured[taskID] != nil { return }
        }
        liveStructured[taskID] = false
    }

    func liveStore(for taskID: String) -> LiveSessionStore {
        if let store = liveStores[taskID] { return store }
        let store = LiveSessionStore(taskID: taskID, actions: HostLiveSessionActions(services: self))
        liveStores[taskID] = store
        return store
    }

    func liveFacts(for task: TaskStore.TaskEntry) -> LiveSessionFacts {
        let configurations = sessionConfigurations(projectID: task.projectID).filter { $0.agent == task.agent }
        // 2026-10-28: the task's own configuration offers the models. A task
        // pinned to an Agent configuration stores its bare id (`ds`) while the
        // catalog lists `agent-config:ds`, so the pin never matched and every
        // configuration's models were offered — an Agent configuration's
        // model then ran on the CLI's own login (401). Unpinned tasks offer
        // the built-in entries only.
        let pinned = task.agentConfigID.flatMap { id in
            configurations.first { $0.id == AgentConfigCatalog.catalogID(id) || $0.id == id }
        }
        let offered = pinned.map { [$0] } ?? configurations.filter { !AgentConfigCatalog.isCatalogID($0.id) }
        var models: [String] = []
        var efforts: [String] = []
        for configuration in offered {
            for model in configuration.options.models where !models.contains(model) { models.append(model) }
            for effort in configuration.options.efforts where !efforts.contains(effort) { efforts.append(effort) }
        }
        let projectPath = taskStore.projects.first { $0.id == task.projectID }?.path
        var facts = LiveSessionFacts(
            agent: task.agent, configurationTitle: pinned?.title ?? configurations.first?.title,
            presetTitle: pinned?.title,
            workingDirectory: task.worktreePath ?? projectPath,
            // A session in the project folder works on the folder's branch.
            branch: task.worktreeBranch ?? (task.worktreePath == nil ? branchLists[task.projectID]?.current : nil),
            startedAt: task.createdAtMs.map { Date(timeIntervalSince1970: Double($0) / 1000) },
            additions: task.additions, deletions: task.deletions, models: models, efforts: efforts,
            downgradeBadge: downgrades[task.id].map(AgentConfigText.downgradeBadge),
            downgradeHelp: downgrades[task.id].map(AgentConfigText.downgradeHelp),
            initialPrompt: task.prompt
        )
        facts.linkedFolders = linkedFolderBook.folders(of: task.projectID).filter(\.exists).map(\.path)
        // R5-2: a rerun may use any configuration of the project that can start.
        facts.rerunTargets = RerunText.ordered(
            sessionConfigurations(projectID: task.projectID)
                .filter { $0.blockedReasons.isEmpty }
                .map { RerunTarget(id: $0.id, title: $0.title, agent: $0.agent, models: $0.options.models) },
            agent: task.agent)
        // 2026-10-29: other sources the session can move to.
        let login = configurations.first { !AgentConfigCatalog.isCatalogID($0.id) }
        let allThirdParty = configurations.first { $0.id == AgentConfigCatalog.catalogID("via-\(task.agent ?? "")-all") }
        facts.onLogin = pinned == nil
        facts.loginOnGateway = task.agentConfigID == "via-\(task.agent ?? "")-login"
        facts.lastTurnFailed = task.status == "failed"
        facts.copyPath = task.isCopy ? task.worktreePath : nil
        // E12: the project's other tasks, for "@" in the composer.
        facts.referableTasks = TaskMention.options(taskStore.tasks, for: task)
        if let allThirdParty, pinned?.id != allThirdParty.id {
            facts.modelSources.append(LiveModelSource(
                configID: String(allThirdParty.id.dropFirst(AgentConfigCatalog.prefix.count)),
                title: allThirdParty.title, configuration: allThirdParty))
        }
        if pinned != nil, let login {
            facts.modelSources.append(LiveModelSource(configID: nil, title: login.title, configuration: login))
        }
        return facts
    }

    // MARK: - D4 task status pump

    /// Polls `events.since` once a second so background tasks' status reaches the
    /// sidebar and the board, and approvals can notify (N4 D4/D5).
    func startStatusPump() {
        statusPumpTask?.cancel()
        statusCursor = nil
        statusPumpTask = Task { @MainActor [weak self] in
            var tick = 0
            while !Task.isCancelled {
                await self?.pumpStatusOnce()
                // A14: the keep-awake indicator changes on the host's 2s watch; 5s is enough.
                if tick % 5 == 0 { await self?.keepAwakeStore.refresh() }
                // R8: which running tasks the gateway answers with a fallback model.
                if tick % 10 == 0 { await self?.refreshDowngrades() }
                // A05 → A19: failed auto-checks join the attention queue.
                if tick % 5 == 0 { await self?.refreshCheckFailures() }
                tick += 1
                try? await Task.sleep(for: .seconds(1))
            }
        }
    }

    func refreshCheckFailures() async {
        guard let client = sessionsClient, let list = try? await client.autoCheckFailures() else { return }
        let next = list.mapValues { AttentionQueue.CheckFailure(summary: $0.summary, atMs: $0.atMs) }
        if next != checkFailures { checkFailures = next }
        // M4: the host's 有事要你决定 — the same list the phone gets. Its
        // acceptances join the delegations below; its reviews are the
        // review rows (with findings held for 发出, not only escalations).
        let waiting = try? await client.attention()
        // B4-2: delegations that need the user, under their parent.
        if let stuck = try? await client.delegationAttention() {
            let now = UInt64(Date().timeIntervalSince1970 * 1000)
            var next: [String: AttentionQueue.CheckFailure] = [:]
            for card in stuck where next[card.parentTaskId] == nil {
                next[card.parentTaskId] = AttentionQueue.CheckFailure(
                    summary: DelegationText.summary(card), atMs: delegationNeeds[card.parentTaskId]?.atMs ?? now)
            }
            for item in waiting ?? [] where item.kind == "acceptance" && next[item.taskId] == nil {
                next[item.taskId] = AttentionQueue.CheckFailure(
                    summary: item.summary, atMs: delegationNeeds[item.taskId]?.atMs ?? now)
            }
            if next != delegationNeeds { delegationNeeds = next }
        }
        // R1-2: deliveries that may or may not have arrived and cannot be checked.
        if let unknown = try? await client.deliveryAttention() {
            var next: [String: AttentionQueue.CheckFailure] = [:]
            for item in unknown where next[item.taskId] == nil {
                next[item.taskId] = AttentionQueue.CheckFailure(
                    summary: "\(item.label.isEmpty ? "一条消息" : item.label) 不确定是否送达", atMs: item.updatedMs)
            }
            if next != deliveryNeeds { deliveryNeeds = next }
        }
        // R3-2: agents failing the same call the same way.
        if let retries = try? await client.retryAttention() {
            var next: [String: AttentionQueue.CheckFailure] = [:]
            for (taskId, retry) in retries where next[taskId] == nil {
                next[taskId] = AttentionQueue.CheckFailure(summary: LiveRunaway.retryText(retry), atMs: retry.at)
            }
            if next != retryNeeds { retryNeeds = next }
        }
        // R1-3a: logins the agents refused, and (once) each family's table.
        if let expired = try? await client.loginState(), expired != expiredLogins { expiredLogins = expired }
        if capabilityTables.isEmpty || remoteCapabilityTables.isEmpty {
            var tables: [String: LiveCapabilities] = [:]
            var remote: [String: LiveCapabilities] = [:]
            for family in ["codex", "claude", "dsh", "omp"] {
                if let table = try? await client.capabilities(family: family), !table.isEmpty { tables[family] = table }
                // B2-4: what the host says for an SSH project.
                if let table = try? await client.capabilities(family: family, remote: true), !table.isEmpty {
                    remote[family] = table
                }
            }
            if !tables.isEmpty { capabilityTables = tables }
            if !remote.isEmpty { remoteCapabilityTables = remote }
        }
        // B4-3: board decisions waiting for the user and stale claims, under the board's owner.
        if let items = try? await client.boardAttention() {
            let now = UInt64(Date().timeIntervalSince1970 * 1000)
            var next: [String: AttentionQueue.CheckFailure] = [:]
            for item in items where next[item.ownerTaskId] == nil {
                next[item.ownerTaskId] = AttentionQueue.CheckFailure(
                    summary: BoardText.attention(item), atMs: boardNeeds[item.ownerTaskId]?.atMs ?? now)
            }
            if next != boardNeeds { boardNeeds = next }
        }
        // B6 second batch: dream proposals belong to no session; they get
        // rows of their own and count on the 记忆 badge.
        var dreamCount = dreamNeeds.reduce(0) { $0 + $1.count }
        if let reply = try? await client.memoryCall("memory.dreamPending", [:]) {
            let rows = AttentionQueue.dreamRows((reply["proposals"]?.arrayValue ?? []).compactMap(LiveDreamProposal.decode))
            if rows != dreamNeeds { dreamNeeds = rows }
            dreamCount = rows.reduce(0) { $0 + $1.count }
        }
        // 2026-11-15 → 2026-12-10: todos, for the 任务 badge (要你处理).
        if let reply = try? await client.memoryCall("todo.list", [:]) {
            let todos = (reply["todos"]?.arrayValue ?? []).compactMap(LiveTodo.decode)
            if todos != todoList { todoList = todos }
        }
        // B5-1: memory proposals, under the session that proposed them;
        // B5-3b skill proposals, under the session their experience came
        // from; C2 Wikis a withdrawal has not reached yet. One call.
        if let reply = try? await client.memoryAttentionAll() {
            let items = reply.items
            let now = UInt64(Date().timeIntervalSince1970 * 1000)
            var next: [String: AttentionQueue.CheckFailure] = [:]
            for item in items {
                guard let task = item.evidence.first?.taskId, next[task] == nil else { continue }
                next[task] = AttentionQueue.CheckFailure(summary: MemoryText.attention(item),
                                                         atMs: memoryNeeds[task]?.atMs ?? now)
            }
            if next != memoryNeeds { memoryNeeds = next }
            if items.count + dreamCount != memoryPendingCount { memoryPendingCount = items.count + dreamCount }
            await memoryStore.refreshPending()
            var skills: [String: AttentionQueue.CheckFailure] = [:]
            for proposal in reply.proposals {
                guard let task = proposal.taskId, skills[task] == nil else { continue }
                skills[task] = AttentionQueue.CheckFailure(summary: MemoryText.skillAttention(proposal),
                                                           atMs: skillNeeds[task]?.atMs ?? now)
            }
            if skills != skillNeeds { skillNeeds = skills }
            if reply.wikiBacklog != wikiBacklog { wikiBacklog = reply.wikiBacklog }
        }
        // B4-1: review loops that need the user join the same queue; a loop
        // keeps the time it was first seen so the queue order holds still.
        // M4: from the host's list (an older host: its review.attention).
        var reviews: [String: LiveReviewCard] = [:]
        if let waiting {
            for item in waiting where item.kind == "review" {
                if let card = item.review { reviews[item.taskId] = card }
            }
        } else if let old = try? await client.reviewAttention() {
            reviews = old
        } else {
            return
        }
        let now = UInt64(Date().timeIntervalSince1970 * 1000)
        var nextReviews: [String: AttentionQueue.CheckFailure] = [:]
        for (task, card) in reviews {
            nextReviews[task] = AttentionQueue.CheckFailure(summary: ReviewText.attention(card),
                                                            atMs: reviewNeeds[task]?.atMs ?? now)
        }
        if nextReviews != reviewNeeds { reviewNeeds = nextReviews }
    }

    func refreshDowngrades() async {
        guard taskStore.tasks.contains(where: { $0.status == "running" }),
              let client = agentConnectionsClient,
              let list = try? await client.downgrades() else {
            if !downgrades.isEmpty, !taskStore.tasks.contains(where: { $0.status == "running" }) { downgrades = [:] }
            return
        }
        let next = Dictionary(list.map { ($0.taskId, $0) }, uniquingKeysWith: { _, last in last })
        if next != downgrades { downgrades = next }
    }

    func pumpStatusOnce() async {
        guard let connection = attachedConnection else { return }
        let after = statusCursor ?? 0
        guard let reply = try? await connection.request("events.since", params: .object(["after": .number(String(after))])),
              let batch = ReplayBatch.decode(reply.result) else { return }
        let latest = UInt64(batch.latestSeq.text) ?? after
        // First read only sets the cursor: the snapshot already came from task.list.
        guard statusCursor != nil, !batch.reset else {
            statusCursor = latest
            if batch.reset { await refreshWorkspace() }
            return
        }
        statusCursor = latest
        for event in batch.events where event.event == "task-status" {
            applyStatus(event.data)
        }
        // 1210g: a project opened, removed or changed by another client
        // (the CLI, a second window) reaches this sidebar too.
        if batch.events.contains(where: { $0.event == "workspace-changed" }) {
            await refreshWorkspace()
        }
    }

    private func applyStatus(_ data: JSONValue) {
        guard let taskID = data["task_id"]?.stringValue, let status = data["status"]?.stringValue else { return }
        guard var task = taskStore.tasks.first(where: { $0.id == taskID }) else {
            Task { await refreshWorkspace() }
            return
        }
        let previous = task.status
        guard previous != status else { return }
        task.status = status
        // 2026-11-17: a status change is activity; the sidebar sorts by it.
        task.updatedAtMs = UInt64(Date().timeIntervalSince1970 * 1000)
        taskStore.upsertTask(task)
        if notificationGate.shouldNotify(taskID: taskID, previous: previous, current: status,
                                         appActive: NSApp.isActive), NotificationPreferences.approval {
            notifyApproval(task)
        }
        // 1124: Settings › 通知 › 会话做完或失败时 (off by default).
        if NotificationPreferences.finished,
           FinishedNotificationGate.shouldNotify(previous: previous, current: status, appActive: NSApp.isActive) {
            notifier.post(taskID: task.id, title: status == "done" ? "\(task.title) 做完了" : "\(task.title) 失败了",
                          body: status == "done" ? "这一轮已完成" : "这一轮没有成功，点开看原因", kind: "finished")
        }
    }

    // MARK: - D5 notifications

    private func notifyApproval(_ task: TaskStore.TaskEntry) {
        Task { @MainActor in
            let summary = try? await sessionsClient?.state(taskId: task.id).pending.first?.summary
            notifier.post(taskID: task.id, title: "\(task.title) 需要你批准", body: summary ?? "Agent 在等待你的回应")
        }
    }

    /// A clicked notification: bring the window forward on that task's approval card.
    func openFromNotification(taskID: String) {
        NSApp.activate(ignoringOtherApps: true)
        requestedSelection = SessionNavigation.task(taskID)
        Task { @MainActor in
            if let id = try? await sessionsClient?.state(taskId: taskID).pending.first?.id {
                approvalFocus[taskID] = id
            }
        }
    }
}

/// UNUserNotificationCenter for "needs your approval" (N4 D5). Authorization is
/// requested the first time one is needed; once declined it never asks again.
final class SessionNotifier: NSObject, UNUserNotificationCenterDelegate, @unchecked Sendable {
    static let taskKey = "taskID"
    @MainActor var onOpen: ((String) -> Void)?

    func install() {
        UNUserNotificationCenter.current().delegate = self
    }

    @MainActor
    func post(taskID: String, title: String, body: String, kind: String = "approval") {
        let sound = NotificationPreferences.sound
        let center = UNUserNotificationCenter.current()
        center.getNotificationSettings { settings in
            let deliver = {
                let content = UNMutableNotificationContent()
                content.title = title
                content.body = body
                content.sound = sound ? .default : nil
                content.userInfo = [Self.taskKey: taskID]
                center.add(UNNotificationRequest(identifier: "\(kind).\(taskID)", content: content, trigger: nil))
            }
            switch settings.authorizationStatus {
            case .authorized, .provisional:
                deliver()
            case .notDetermined:
                center.requestAuthorization(options: [.alert, .sound]) { granted, _ in if granted { deliver() } }
            default:
                break
            }
        }
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
                                withCompletionHandler completionHandler: @escaping () -> Void) {
        let taskID = response.notification.request.content.userInfo[Self.taskKey] as? String
        completionHandler()
        guard let taskID else { return }
        Task { @MainActor in self.onOpen?(taskID) }
    }
}

/// How the session catalog names an Agent configuration (`agent-config:<id>`,
/// `config_id_from_catalog` on the host side).
enum AgentConfigCatalog {
    static let prefix = "agent-config:"
    static func catalogID(_ configID: String) -> String { prefix + configID }
    static func isCatalogID(_ id: String) -> Bool { id.hasPrefix(prefix) }
}


/// B5-1 (2026-10-31): the memory page's host calls, over `SessionsClient`.
@MainActor
struct HostMemoryService: MemoryService {
    weak var services: AppServices?

    private func client() throws -> SessionsClient {
        guard let client = services?.sessionsClient else { throw AppServices.ProjectError.notConnected }
        return client
    }

    func load(projectID: String?) async throws -> LiveMemoryLoad? {
        try await client().memoryLoad(projectId: projectID)
    }

    func list(projectID: String?, query: String?) async throws -> (items: [LiveMemoryItem], enabled: Bool?) {
        try await client().memoryList(projectId: projectID, query: query)
    }

    func remember(projectID: String?, kind: String, category: String?, text: String,
                  supersedes: String?) async throws -> LiveMemoryItem {
        try await client().remember(projectId: projectID, kind: kind, category: category, text: text,
                                    supersedes: supersedes)
    }

    func confirm(id: String, accept: Bool) async throws {
        try await client().memoryAction("memory.confirm", id: id, ["accept": .bool(accept)])
    }

    func confirmMany(ids: [String], accept: Bool) async throws -> Int {
        let reply = try await client().memoryCall("memory.confirmMany",
                                                  ["ids": .array(ids.map { .string($0) }), "accept": .bool(accept)])
        return reply["decided"]?.numberText.flatMap { Int($0) } ?? 0
    }

    func archive(id: String, archived: Bool) async throws -> LiveMemoryWithdrawal? {
        let reply = try await client().memoryCall("memory.archive", ["id": .string(id), "archived": .bool(archived)])
        return LiveMemoryWithdrawal.decode(reply["withdrawal"])
    }

    func pin(id: String, pinned: Bool) async throws {
        try await client().memoryAction("memory.pin", id: id, ["pinned": .bool(pinned)])
    }

    func move(id: String, projectID: String?) async throws {
        try await client().memoryAction("memory.move", id: id, projectID.map { ["projectId": .string($0)] } ?? [:])
    }

    func forget(id: String) async throws -> LiveMemoryWithdrawal? {
        let reply = try await client().memoryCall("memory.forget", ["id": .string(id)])
        return LiveMemoryWithdrawal.decode(reply["withdrawal"])
    }

    func setEnabled(projectID: String, enabled: Bool) async throws {
        _ = try await client().memoryProject(projectId: projectID, enabled: enabled)
    }

    func native(projectID: String?) async throws -> [LiveNativeMemory] {
        try await client().memoryNative(projectId: projectID)
    }

    func attention() async throws -> [LiveMemoryItem] {
        try await client().memoryAttention()
    }

    func settings() async throws -> LiveMemorySettings {
        try await client().memorySettings()
    }

    func saveSettings(_ settings: LiveMemorySettings) async throws -> LiveMemorySettings {
        try await client().memorySettings(settings)
    }

    func runs() async throws -> LiveMemoryRunsPage {
        try await client().memoryRuns()
    }

    func models() async throws -> [LiveMemoryModelChoice] {
        try await client().memoryModels()
    }

    func extract(taskID: String) async throws -> LiveMemoryRun? {
        try await client().memoryExtract(taskId: taskID)
    }

    func cancelRun(id: String) async throws -> LiveMemoryRun? {
        let reply = try await client().memoryCall("memory.runCancel", ["runId": .string(id)])
        return LiveMemoryRun.decode(reply["run"])
    }

    func reindex() async throws -> LiveMemoryRun? {
        let reply = try await client().memoryCall("memory.reindex", [:], timeout: .seconds(120))
        return LiveMemoryRun.decode(reply["run"])
    }

    func retryRun(_ run: LiveMemoryRun) async throws -> LiveMemoryRun? {
        let reply = try await client().memoryCall("memory.runRetry", ["runId": .string(run.id)],
                                                  timeout: .seconds(180))
        return LiveMemoryRun.decode(reply["run"])
    }

    func importNative(path: String, projectID: String?) async throws -> (imported: Int, skipped: Int) {
        try await client().memoryImportNative(path: path, projectId: projectID)
    }

    func historyPlan(projectID: String, sinceMs: UInt64?) async throws -> LiveMemoryHistoryPlan {
        try await client().memoryHistoryPlan(projectId: projectID, sinceMs: sinceMs)
    }

    func extractImported(id: String) async throws -> LiveMemoryRun? {
        try await client().memoryExtractImported(id: id)
    }

    func feedback(id: String, helpful: Bool) async throws {
        try await client().memoryAction("memory.feedback", id: id, ["helpful": .bool(helpful)])
    }

    func proposals() async throws -> [LiveSkillProposal] {
        try await client().skillProposals()
    }

    func editProposal(id: String, edit: LiveSkillEdit) async throws {
        try await client().skillAction("memory.proposalEdit", id: id, ["edit": edit.json])
    }

    func decideProposal(id: String, accept: Bool) async throws {
        try await client().skillAction("memory.proposalDecide", id: id, ["accept": .bool(accept)])
    }

    func useSkillVersion(id: String, version: Int) async throws {
        try await client().skillAction("memory.skillVersion", id: id, ["version": .number(String(version))])
    }

    func disableSkill(id: String, disabled: Bool) async throws {
        try await client().skillAction("memory.skillDisable", id: id, ["disabled": .bool(disabled)])
    }

    func dream(projectID: String?) async throws -> LiveMemoryRun? {
        // A dream asks the analysis model, often for longer than 30 s.
        let reply = try await client().memoryCall("memory.dream", projectID.map { ["projectId": .string($0)] } ?? [:],
                                                  timeout: .seconds(600))
        return LiveMemoryRun.decode(reply["run"])
    }

    func dreamProposals(projectID: String?) async throws -> [LiveDreamProposal] {
        let reply = try await client().memoryCall("memory.dreamProposals",
                                                  projectID.map { ["projectId": .string($0)] } ?? [:])
        return (reply["proposals"]?.arrayValue ?? []).compactMap(LiveDreamProposal.decode)
    }

    func decideDream(id: String, accept: Bool, keep: String?) async throws {
        var params: [String: JSONValue] = ["id": .string(id), "accept": .bool(accept)]
        if let keep { params["keep"] = .string(keep) }
        _ = try await client().memoryCall("memory.dreamDecide", params)
    }

    func undoDream(runID: String) async throws {
        _ = try await client().memoryCall("memory.dreamUndo", ["runId": .string(runID)])
    }

    func revertDream(id: String) async throws {
        _ = try await client().memoryCall("memory.dreamRevert", ["id": .string(id)])
    }

    func semanticStatus() async throws -> LiveSemanticStatus {
        LiveSemanticStatus.decode(try await client().memoryCall("memory.semanticStatus", [:]))
    }

    func chain(id: String) async throws -> [LiveCodeChange] {
        let reply = try await client().memoryCall("memory.chain", ["id": .string(id)])
        return (reply["changes"]?.arrayValue ?? []).compactMap(LiveCodeChange.decode)
    }

    func evidenceLocate(itemID: String, index: Int) async throws -> LiveEvidenceLookup {
        LiveEvidenceLookup.decode(try await client().memoryCall(
            "memory.evidenceLocate", ["itemId": .string(itemID), "index": .number("\(index)")]))
    }
}

/// A12 (2026-11-14): the 定时任务 page's host calls, over `SessionsClient`.
@MainActor
struct HostScheduleService: ScheduleService {
    weak var services: AppServices?

    private func call(_ method: String, _ params: [String: JSONValue] = [:]) async throws -> JSONValue {
        guard let client = services?.sessionsClient else { throw AppServices.ProjectError.notConnected }
        return try await client.memoryCall(method, params)
    }

    func list() async throws -> [LiveScheduleRule] {
        (try await call("schedule.list")["rules"]?.arrayValue ?? []).compactMap(LiveScheduleRule.decode)
    }

    func save(_ rule: LiveScheduleRule) async throws -> LiveScheduleRule {
        let reply = try await call("schedule.save", ["rule": rule.json])
        return reply["rule"].flatMap(LiveScheduleRule.decode) ?? rule
    }

    func delete(id: String) async throws {
        _ = try await call("schedule.delete", ["id": .string(id)])
    }

    func runNow(id: String) async throws -> LiveScheduleRun {
        let reply = try await call("schedule.runNow", ["id": .string(id)])
        return reply["run"].flatMap(LiveScheduleRun.decode) ?? LiveScheduleRun(id: "", ruleId: id, outcome: "failed")
    }

    func runs(id: String) async throws -> [LiveScheduleRun] {
        (try await call("schedule.runs", ["id": .string(id)])["runs"]?.arrayValue ?? []).compactMap(LiveScheduleRun.decode)
    }
}

/// 2026-11-15 工作安排第一批: the 待办 page's host calls, over `SessionsClient`.
@MainActor
struct HostTodoService: TodoService {
    weak var services: AppServices?

    private func call(_ method: String, _ params: [String: JSONValue] = [:]) async throws -> JSONValue {
        guard let client = services?.sessionsClient else { throw AppServices.ProjectError.notConnected }
        return try await client.memoryCall(method, params)
    }

    func list() async throws -> [LiveTodo] {
        (try await call("todo.list")["todos"]?.arrayValue ?? []).compactMap(LiveTodo.decode)
    }

    func save(_ todo: LiveTodo) async throws -> LiveTodo {
        let reply = try await call("todo.save", ["todo": todo.json])
        return reply["todo"].flatMap(LiveTodo.decode) ?? todo
    }

    func delete(id: String) async throws {
        _ = try await call("todo.delete", ["id": .string(id)])
    }

    func assign(id: String, to runner: LiveTodoRunner) async throws -> (LiveTodo, String) {
        var params = runner.params
        params["id"] = .string(id)
        let reply = try await call("todo.assign", params)
        guard let todo = reply["todo"].flatMap(LiveTodo.decode), let task = reply["taskId"]?.stringValue else {
            throw Incomplete()
        }
        return (todo, task)
    }

    func decide(id: String, decision: String) async throws -> LiveTodo {
        let reply = try await call("todo.decide", ["id": .string(id), "decision": .string(decision)])
        guard let todo = reply["todo"].flatMap(LiveTodo.decode) else { throw Incomplete() }
        return todo
    }

    func check(id: String) async throws -> LiveTodo {
        let reply = try await call("todo.check", ["id": .string(id)])
        guard let todo = reply["todo"].flatMap(LiveTodo.decode) else { throw Incomplete() }
        return todo
    }

    func isNotReady(_ error: Error) -> Bool {
        if case .notConnected? = error as? AppServices.ProjectError { return true }
        return false
    }

    private struct Incomplete: LocalizedError {
        var errorDescription: String? { "宿主的回复不完整" }
    }
}

/// B5.5-1 (2026-10-31): the Wiki page's host calls, over `SessionsClient`.
@MainActor
struct HostWikiService: WikiService {
    weak var services: AppServices?

    private func call(_ method: String, _ projectID: String, _ extra: [String: JSONValue] = [:]) async throws -> JSONValue {
        guard let client = services?.sessionsClient else { throw AppServices.ProjectError.notConnected }
        return try await client.wiki(method, projectId: projectID, extra)
    }

    func pages(projectID: String) async throws -> LiveWikiPageList {
        let reply = try await call("wiki.pages", projectID)
        return LiveWikiPageList(pages: (reply["pages"]?.arrayValue ?? []).compactMap(LiveWikiPageSummary.decode),
                                gaps: LiveWikiSourceGaps.decode(reply["sourcesUnavailable"]))
    }

    func page(projectID: String, slug: String) async throws -> LiveWikiPage? {
        let reply = try await call("wiki.page", projectID, ["slug": .string(slug)])
        var page = LiveWikiPage.decode(reply["page"])
        // H4: the files a session changed since its compile.
        page?.changed = (reply["changed"]?.arrayValue ?? []).compactMap { $0["path"]?.stringValue }
        return page
    }

    func compile(projectID: String) async throws -> LiveWikiReport {
        LiveWikiReport.decode(try await call("wiki.compile", projectID)["report"])
    }

    func explain(projectID: String, slug: String) async throws -> Int {
        try await call("wiki.explain", projectID, ["slug": .string(slug)])["queued"]?.numberText.flatMap { Int($0) } ?? 0
    }

    func explainAll(projectID: String) async throws -> Int {
        try await call("wiki.explainAll", projectID)["queued"]?.numberText.flatMap { Int($0) } ?? 0
    }

    func agentAccess(projectID: String, set: Bool?) async throws -> Bool {
        let extra: [String: JSONValue] = set.map { ["enabled": .bool($0)] } ?? [:]
        return try await call("wiki.agentAccess", projectID, extra)["enabled"]?.boolValue ?? true
    }

    func explainState(projectID: String) async throws -> LiveWikiExplainState {
        LiveWikiExplainState.decode(try await call("wiki.explainState", projectID))
    }

    func edit(projectID: String, slug: String, markdown: String) async throws -> LiveWikiPage? {
        LiveWikiPage.decode(try await call("wiki.edit", projectID,
                                           ["slug": .string(slug), "markdown": .string(markdown)])["page"])
    }

    func revisions(projectID: String, slug: String) async throws -> [LiveWikiRevision] {
        (try await call("wiki.revisions", projectID, ["slug": .string(slug)])["revisions"]?.arrayValue ?? [])
            .compactMap(LiveWikiRevision.decode)
    }

    func revert(projectID: String, slug: String, n: Int) async throws -> LiveWikiPage? {
        LiveWikiPage.decode(try await call("wiki.revert", projectID,
                                           ["slug": .string(slug), "n": .number(String(n))])["page"])
    }

    func issues(projectID: String) async throws -> [LiveWikiIssue] {
        (try await call("wiki.issues", projectID)["issues"]?.arrayValue ?? []).compactMap(LiveWikiIssue.decode)
    }

    func issueAction(projectID: String, id: String, accept: Bool) async throws {
        _ = try await call("wiki.issueAction", projectID, ["id": .string(id), "accept": .bool(accept)])
    }

    func exportPlan(projectID: String, dir: String) async throws -> LiveWikiExportPlan {
        let reply = try await call("wiki.exportPlan", projectID, ["dir": .string(dir)])
        return LiveWikiExportPlan(files: (reply["files"]?.arrayValue ?? []).compactMap(\.stringValue),
                                  overwrites: (reply["overwrites"]?.arrayValue ?? []).compactMap(\.stringValue))
    }

    func export(projectID: String, dir: String) async throws -> [String] {
        (try await call("wiki.export", projectID, ["dir": .string(dir)])["files"]?.arrayValue ?? [])
            .compactMap(\.stringValue)
    }
}
