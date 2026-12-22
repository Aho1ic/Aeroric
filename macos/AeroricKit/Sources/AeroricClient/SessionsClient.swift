import AeroricProtocol
import Foundation

/// P5-04 Action 5：会话/审批的类型化客户端（宿主 `session.list`/
/// `session.history`/`session.export`/`approval.list`/`approval.respond`，
/// 复用 HostConnection.request——INV-02 归属：wire 解析只在 AeroricClient）。
public struct SessionsClient: Sendable {
    let connection: HostConnection

    public init(connection: HostConnection) {
        self.connection = connection
    }

    // MARK: - session.list

    public struct SessionSummary: Sendable, Equatable {
        public var taskId: String
        public var projectId: String
        public var sessionPath: String
        public var sessionId: String?
        public var agent: String?

        public init(
            taskId: String, projectId: String, sessionPath: String,
            sessionId: String?, agent: String?
        ) {
            self.taskId = taskId
            self.projectId = projectId
            self.sessionPath = sessionPath
            self.sessionId = sessionId
            self.agent = agent
        }
    }

    /// session.list：宽容镜像解析（无 taskId 丢弃；空可选不上 store）。
    public func listSessions() async throws -> [SessionSummary] {
        let frame = try await connection.request("session.list", params: .null)
        guard case let .array(items)? = frame.result["sessions"] else { return [] }
        return items.compactMap { item in
            guard case let .object(object) = item,
                  case let .string(taskId)? = object["taskId"],
                  case let .string(projectId)? = object["projectId"],
                  case let .string(path)? = object["sessionPath"]
            else { return nil }
            let sessionId: String?
            if case let .string(value)? = object["sessionId"] { sessionId = value } else { sessionId = nil }
            let agent: String?
            if case let .string(value)? = object["agent"] { agent = value } else { agent = nil }
            return SessionSummary(
                taskId: taskId, projectId: projectId, sessionPath: path,
                sessionId: sessionId, agent: agent
            )
        }
    }

    // MARK: - session.history（消息分页；与 read_session_message_page 兼容）

    public enum MalformedReply: Error, Equatable {
        case malformedReply(String)
    }

    /// session.history（taskId 寻址）：返回 v1 契约的 SessionPage（协议层
    /// 解码）。G13：宿主按 task 持久化的 agent id 精确取根，客户端只传
    /// taskId，不做全量放行。
    public func historyPage(taskId: String, cursor: String?, subagent: String? = nil) async throws -> SessionPage {
        var params: [String: JSONValue] = ["taskId": .string(taskId)]
        if let subagent { params["subagent"] = .string(subagent) }
        if let cursor {
            params["cursor"] = .string(cursor)
        }
        let frame = try await connection.request("session.history", params: .object(params))
        guard let page = SessionPage.decode(frame.result) else {
            throw MalformedReply.malformedReply("session.history reply is not a SessionPage")
        }
        return page
    }

    /// Pages of history a session first opens with; "加载更早的消息" asks for
    /// this many more each time (A6).
    public static let historyPageStep = 24

    /// Every page of `session.history`, oldest first (the host pages to fit one
    /// frame). Stops after `maxPages`, keeping the newest; then `hasMore` and
    /// `nextCursor` say older messages remain (A6: the page offers them).
    /// `stats` and `unreadable` are the first page's.
    public func fullHistory(taskId: String, maxPages: Int = historyPageStep,
                            subagent: String? = nil) async throws -> SessionPage {
        var page = try await historyPage(taskId: taskId, cursor: nil, subagent: subagent)
        var messages = page.messages
        let stats = page.stats
        let unreadable = page.unreadable
        var pages = 1
        while page.hasMore, let cursor = page.nextCursor, pages < maxPages {
            page = try await historyPage(taskId: taskId, cursor: cursor, subagent: subagent)
            messages = page.messages + messages
            pages += 1
        }
        page.messages = messages
        page.stats = stats
        page.unreadable = unreadable
        return page
    }

    // MARK: - session.export

    /// session.export：taskId + out（输出路径由用户指定，宿主校验输出路径）。
    public func exportSession(taskId: String, out: String) async throws {
        _ = try await connection.request(
            "session.export",
            params: .object(["taskId": .string(taskId), "out": .string(out)])
        )
    }

    // MARK: - approval.list / approval.respond

    public struct HostApproval: Sendable, Equatable {
        public var eventId: String
        public var kind: String
        public var sessionId: String?

        public init(eventId: String, kind: String, sessionId: String?) {
            self.eventId = eventId
            self.kind = kind
            self.sessionId = sessionId
        }
    }

    /// approval.list（host restart/断线恢复的权威查询）。
    public func listApprovals() async throws -> [HostApproval] {
        let frame = try await connection.request("approval.list", params: .null)
        guard case let .array(items)? = frame.result["approvals"] else { return [] }
        return items.compactMap { item in
            guard case let .object(object) = item,
                  case let .string(eventId)? = object["eventId"],
                  case let .string(kind)? = object["kind"]
            else { return nil }
            let sessionId: String?
            if case let .string(value)? = object["sessionId"] { sessionId = value } else { sessionId = nil }
            return HostApproval(eventId: eventId, kind: kind, sessionId: sessionId)
        }
    }

    /// approval.respond：回执 outcome（值即结果本身，无信封）。
    public func respondApproval(eventId: String, outcome: [String: JSONValue]) async throws {
        var params: [String: JSONValue] = ["eventId": .string(eventId)]
        params["outcome"] = .object(outcome)
        _ = try await connection.request("approval.respond", params: .object(params))
    }
}

// MARK: - Live structured sessions（ADR-043 N3，能力 `session.live`）

extension SessionsClient {
    public static let liveCapability = LiveSessionContract.capability

    @discardableResult
    public func prompt(taskId: String, text: String, afterTurn: Bool = false,
                       references: [String] = []) async throws -> LivePromptReceipt {
        let frame = try await connection.request(
            LiveSessionContract.promptMethod,
            params: LiveSessionRequest.prompt(taskId: taskId, text: text, afterTurn: afterTurn,
                                              references: references))
        return LivePromptReceipt(deliveryId: frame.result["deliveryId"]?.stringValue,
                                 sharedWriters: LiveSharedWriter.decodeList(frame.result["sharedWriters"]))
    }

    public func interrupt(taskId: String) async throws {
        _ = try await connection.request(LiveSessionContract.interruptMethod,
                                         params: LiveSessionRequest.interrupt(taskId: taskId))
    }

    public func respond(taskId: String, requestId: String, decision: LiveDecision, reason: String? = nil) async throws {
        _ = try await connection.request(
            LiveSessionContract.respondMethod,
            params: LiveSessionRequest.respond(taskId: taskId, requestId: requestId, decision: decision, reason: reason)
        )
    }

    public func answer(taskId: String, questionId: String, value: String?, confirmed: Bool?, cancelled: Bool) async throws {
        _ = try await connection.request(
            LiveSessionContract.answerMethod,
            params: LiveSessionRequest.answer(taskId: taskId, questionId: questionId, value: value,
                                              confirmed: confirmed, cancelled: cancelled)
        )
    }

    public func revokeGrant(taskId: String, subject: String) async throws {
        _ = try await connection.request(LiveSessionContract.revokeGrantMethod,
                                         params: LiveSessionRequest.revokeGrant(taskId: taskId, subject: subject))
    }

    public func configure(taskId: String, model: String? = nil, permission: LivePermission? = nil,
                          effort: String? = nil) async throws {
        _ = try await connection.request(
            LiveSessionContract.configureMethod,
            params: LiveSessionRequest.configure(taskId: taskId, model: model, permission: permission, effort: effort)
        )
    }

    /// `session.moveSource` (2026-10-29): continue under another source.
    /// Returns `native` (the session was carried over) or `handoff`.
    /// How the host will carry out a model change (2026-10-30).
    public struct SwitchPlan: Equatable, Sendable {
        /// Same source: just configure the next turn's model.
        public var inPlace: Bool
        /// Otherwise the source to move to (nil: the CLI's own direct login).
        public var configId: String?
        /// The context will not fit the new window; the move hands off.
        public var handoff: Bool
        /// Ask before doing it.
        public var confirm: Bool
        public init(inPlace: Bool, configId: String?, handoff: Bool, confirm: Bool) {
            self.inPlace = inPlace; self.configId = configId; self.handoff = handoff; self.confirm = confirm
        }
    }

    public func planSwitch(taskId: String, model: String, configId: String?) async throws -> SwitchPlan {
        var params: [String: JSONValue] = ["taskId": .string(taskId), "model": .string(model)]
        if let configId { params["configId"] = .string(configId) }
        let reply = try await connection.request("session.planSwitch", params: .object(params)).result
        return SwitchPlan(inPlace: reply["mode"]?.stringValue == "inPlace",
                          configId: reply["configId"]?.stringValue,
                          handoff: reply["handoff"]?.boolValue ?? false,
                          confirm: reply["confirm"]?.boolValue ?? true)
    }

    public func moveSource(taskId: String, configId: String?, model: String) async throws -> String {
        var params: [String: JSONValue] = ["taskId": .string(taskId), "model": .string(model)]
        if let configId { params["configId"] = .string(configId) }
        let frame = try await connection.request("session.moveSource", params: .object(params))
        return frame.result["mode"]?.stringValue ?? "native"
    }

    public func command(taskId: String, command: LiveCommand) async throws {
        _ = try await connection.request(LiveSessionContract.commandMethod,
                                         params: LiveSessionRequest.command(taskId: taskId, command: command))
    }

    public func close(taskId: String) async throws {
        _ = try await connection.request(LiveSessionContract.closeMethod,
                                         params: LiveSessionRequest.close(taskId: taskId))
    }

    /// Review 2026-11-22: the task's latest check as published, or nil.
    public func lastAutoCheck(taskId: String) async throws -> LiveSessionUpdate? {
        let frame = try await connection.request("session.autoCheck.last",
                                                 params: .object(["taskId": .string(taskId)]))
        guard let update = frame.result["update"], !update.isNull else { return nil }
        return try LiveSessionUpdate.decode(update)
    }

    /// A05: the task's project's auto-check choice (`session.autoCheck.get`).
    public func autoCheck(taskId: String) async throws -> (tests: Bool, diagnostics: Bool) {
        let frame = try await connection.request("session.autoCheck.get", params: .object(["taskId": .string(taskId)]))
        return try Self.decodeAutoCheck(frame.result)
    }

    public func setAutoCheck(taskId: String, tests: Bool, diagnostics: Bool) async throws {
        _ = try await connection.request("session.autoCheck.set", params: .object([
            "taskId": .string(taskId), "tests": .bool(tests), "diagnostics": .bool(diagnostics),
        ]))
    }

    /// B4′: the task's checkpoint (`checkpoint.get`), and the parent task when
    /// it is a side branch; R2-3a: with the conclusions whose files changed since.
    public func checkpoint(taskId: String) async throws
        -> (checkpoint: LiveCheckpoint, branchOf: String?, stale: [LiveStaleConclusion]) {
        let frame = try await connection.request("checkpoint.get", params: .object(["taskId": .string(taskId)]))
        guard let checkpoint = frame.result["checkpoint"].flatMap(LiveCheckpoint.decode) else {
            throw MalformedReply.malformedReply("checkpoint.get needs a checkpoint")
        }
        return (checkpoint, frame.result["branchOf"]?.stringValue,
                LiveStaleConclusion.decodeList(frame.result["stale"]))
    }

    /// B4′: a side branch of `taskId` (a marked fork); the branch's task id.
    public func startBranch(taskId: String) async throws -> String {
        let frame = try await connection.request("branch.start", params: .object(["taskId": .string(taskId)]))
        guard let id = frame.result["taskId"]?.stringValue else {
            throw MalformedReply.malformedReply("branch.start needs a taskId")
        }
        return id
    }

    /// B4′: bring a branch's last answer back to its parent; the parent's id.
    @discardableResult
    public func returnBranch(taskId: String) async throws -> String {
        let frame = try await connection.request("branch.return", params: .object(["taskId": .string(taskId)]))
        return frame.result["parentTaskId"]?.stringValue ?? ""
    }

    /// B4′: a constraint the user states; every later handoff carries it.
    public func addConstraint(taskId: String, text: String) async throws {
        _ = try await connection.request("checkpoint.addConstraint", params: .object([
            "taskId": .string(taskId), "text": .string(text),
        ]))
    }

    /// B4′: settle an obligation by hand (`passed` | `failed` | `open` | `unknown`).
    public func setObligation(taskId: String, id: String, state: String) async throws {
        _ = try await connection.request("checkpoint.setObligation", params: .object([
            "taskId": .string(taskId), "id": .string(id), "state": .string(state),
        ]))
    }

    /// B4′: accept the clarification card and start the work.
    public func acceptClarification(taskId: String, acceptance: [LiveAcceptance], constraints: [String]) async throws {
        let items: [JSONValue] = acceptance.map { item in
            var object: [String: JSONValue] = ["text": .string(item.text)]
            if let check = item.check { object["check"] = .string(check) }
            return .object(object)
        }
        _ = try await connection.request("clarify.accept", params: .object([
            "taskId": .string(taskId), "acceptance": .array(items),
            "constraints": .array(constraints.map(JSONValue.string)),
        ]))
    }

    /// B4-1: a task's review settings, its latest loop, and the task it
    /// reviews when it is a reviewer (`review.get`).
    public func review(taskId: String) async throws
        -> (settings: LiveReviewSettings?, card: LiveReviewCard?, reviewOf: String?) {
        let frame = try await connection.request("review.get", params: .object(["taskId": .string(taskId)]))
        return (LiveReviewSettings.decode(frame.result["settings"]),
                frame.result["card"].flatMap(LiveReviewCard.decode),
                frame.result["reviewOf"]?.stringValue)
    }

    /// B4-1: change a task's review settings; answers the settings in force.
    @discardableResult
    public func setReview(taskId: String, enabled: Bool? = nil, reviewer: LiveReviewerChoice? = nil,
                          paused: Bool? = nil, factCheck: Bool? = nil) async throws -> LiveReviewSettings? {
        var params: [String: JSONValue] = ["taskId": .string(taskId)]
        if let enabled { params["enabled"] = .bool(enabled) }
        if let reviewer { params["reviewer"] = reviewer.json }
        if let paused { params["paused"] = .bool(paused) }
        if let factCheck { params["factCheck"] = .bool(factCheck) }
        let frame = try await connection.request("review.set", params: .object(params))
        return LiveReviewSettings.decode(frame.result["settings"])
    }

    /// B4-1: who could review the task, and whom `auto` picks.
    public func reviewers(taskId: String) async throws
        -> (candidates: [LiveReviewerCandidate], configurations: [LiveReviewerConfiguration],
            auto: LiveReviewerCandidate?) {
        let frame = try await connection.request("review.reviewers", params: .object(["taskId": .string(taskId)]))
        return ((frame.result["candidates"]?.arrayValue ?? []).compactMap { LiveReviewerCandidate.decode($0) },
                (frame.result["configurations"]?.arrayValue ?? []).compactMap { LiveReviewerConfiguration.decode($0) },
                LiveReviewerCandidate.decode(frame.result["auto"]))
    }

    /// E4: the review rules in force for the task's project.
    public func reviewRules(taskId: String) async throws -> LiveReviewRules? {
        let frame = try await connection.request("review.rules", params: .object(["taskId": .string(taskId)]))
        return LiveReviewRules.decode(frame.result["rules"])
    }

    /// B4-1: `review.request` / `review.send` / `review.retry`.
    public func reviewAction(_ method: String, taskId: String) async throws {
        _ = try await connection.request(method, params: .object(["taskId": .string(taskId)]))
    }

    /// B4-2: a task's delegations, and its parent when it is a child.
    public func delegations(taskId: String) async throws -> (cards: [LiveDelegationCard], delegateOf: String?) {
        let frame = try await connection.request("delegation.list", params: .object(["taskId": .string(taskId)]))
        return ((frame.result["delegations"]?.arrayValue ?? []).compactMap(LiveDelegationCard.decode),
                frame.result["delegateOf"]?.stringValue)
    }

    /// D5: the task's work plans (what is due to start is started first).
    public func workPlans(taskId: String) async throws -> [LiveWorkPlan] {
        let frame = try await connection.request("delegation.plans", params: .object(["taskId": .string(taskId)]))
        return (frame.result["plans"]?.arrayValue ?? []).compactMap(LiveWorkPlan.decode)
    }

    /// D5: the user confirms a plan; its units start as the rules say.
    public func confirmWorkPlan(taskId: String, planId: String) async throws {
        _ = try await connection.request(
            "delegation.planConfirm", params: .object(["taskId": .string(taskId), "planId": .string(planId)]))
    }

    /// B4-2: the user delegates from `taskId`.
    @discardableResult
    public func startDelegation(taskId: String, contract: LiveDelegationContract) async throws -> LiveDelegationCard? {
        let frame = try await connection.request(
            "delegation.start", params: .object(["taskId": .string(taskId), "contract": contract.json]))
        return frame.result["delegation"].flatMap(LiveDelegationCard.decode)
    }

    /// B4-2: `delegation.stop` / `delegation.send` / `delegation.redo`.
    public func delegationAction(_ method: String, taskId: String, delegationId: String,
                                 note: String? = nil) async throws {
        var params: [String: JSONValue] = ["taskId": .string(taskId), "delegationId": .string(delegationId)]
        if let note { params["note"] = .string(note) }
        _ = try await connection.request(method, params: .object(params))
    }

    /// R1-2: a session's delivery queue, oldest first.
    public func deliveryList(taskId: String) async throws -> [LiveDelivery] {
        let frame = try await connection.request("delivery.list", params: .object(["taskId": .string(taskId)]))
        return (frame.result["deliveries"]?.arrayValue ?? []).compactMap { LiveDelivery.decode($0) }
    }

    /// R1-2: `delivery.resume` / `delivery.discard` / `delivery.resend`.
    public func deliveryAction(_ method: String, id: String) async throws {
        _ = try await connection.request(method, params: .object(["id": .string(id)]))
    }

    /// R1-2: unknown deliveries whose record could not be read (需要我处理).
    /// R1-3a: what `family` can do where it runs (local unless `remote`).
    public func capabilities(family: String, remote: Bool = false) async throws -> LiveCapabilities {
        var params: [String: JSONValue] = ["family": .string(family)]
        if remote { params["place"] = .string("remote") }
        let frame = try await connection.request("session.capabilities", params: .object(params))
        return LiveCapabilities.decode(frame.result["capabilities"])
    }

    /// R1-3a: logins the agents refused; with a task, only its own.
    public func loginState(taskId: String? = nil) async throws -> [ExpiredLogin] {
        let params: [String: JSONValue] = taskId.map { ["taskId": .string($0)] } ?? [:]
        let frame = try await connection.request("login.state", params: .object(params))
        return ExpiredLogin.decodeList(frame.result["expired"])
    }

    /// R2-1: this task's turns that changed files.
    public func turns(taskId: String) async throws -> [LiveTurnRecord] {
        let frame = try await connection.request("turns.list", params: .object(["taskId": .string(taskId)]))
        return LiveTurnRecord.decodeList(frame.result["turns"])
    }

    /// C4: the gateway's totals and its latest requests, each with every try.
    public func gatewayRequests(limit: Int = 50) async throws -> LiveGatewayUsage {
        let frame = try await connection.request(
            "gateway.requests", params: .object(["limit": .number(String(limit))]))
        return LiveGatewayUsage.decode(frame.result)
    }

    /// B6: one page of what the task delivered, the latest changed first.
    public func artifacts(taskId: String, cursor: String? = nil) async throws -> LiveArtifactPage {
        var params: [String: JSONValue] = ["taskId": .string(taskId)]
        if let cursor { params["cursor"] = .string(cursor) }
        let frame = try await connection.request("artifacts.list", params: .object(params))
        return LiveArtifactPage.decode(frame.result)
    }

    /// 项目首页: what the project's sessions delivered, the latest first.
    public func projectDeliverables(projectId: String) async throws -> LiveProjectDeliverables {
        let frame = try await connection.request("project.deliverables",
                                                 params: .object(["projectId": .string(projectId)]))
        return LiveProjectDeliverables.decode(frame.result)
    }

    /// B6: every version of one artifact, newest first.
    public func artifactVersions(taskId: String, artifactId: String) async throws -> [LiveArtifactVersion] {
        let frame = try await connection.request(
            "artifacts.versions", params: .object(["taskId": .string(taskId), "artifactId": .string(artifactId)]))
        return LiveArtifactVersion.decodeList(frame.result["versions"])
    }

    /// B6: a slice of one version (nil: the one that stands now).
    public func readArtifact(taskId: String, artifactId: String, version: Int?, offset: UInt64 = 0,
                             limit: UInt64? = nil) async throws -> LiveArtifactContent {
        var params: [String: JSONValue] = [
            "taskId": .string(taskId), "artifactId": .string(artifactId), "offset": .number(String(offset)),
        ]
        if let version { params["version"] = .number(String(version)) }
        if let limit { params["limit"] = .number(String(limit)) }
        let frame = try await connection.request("artifacts.read", params: .object(params))
        guard let content = frame.result["content"].flatMap(LiveArtifactContent.decode) else {
            throw SessionsClient.ArtifactReadError.unreadable
        }
        return content
    }

    /// M1: one version written out whole on this Mac (nil: the current one).
    public func exportArtifact(taskId: String, artifactId: String, version: Int?) async throws
        -> LiveArtifactExport {
        var params: [String: JSONValue] = ["taskId": .string(taskId), "artifactId": .string(artifactId)]
        if let version { params["version"] = .number(String(version)) }
        let frame = try await connection.request("artifacts.export", params: .object(params))
        guard let export = LiveArtifactExport.decode(frame.result) else {
            throw SessionsClient.ArtifactReadError.unreadable
        }
        return export
    }

    /// B6: the host answered without content.
    public enum ArtifactReadError: Error, CustomStringConvertible {
        case unreadable
        public var description: String { "读不出这个版本的内容" }
    }

    /// B6: the user says the file does (not) count as a deliverable.
    public func excludeArtifact(taskId: String, artifactId: String, excluded: Bool) async throws {
        _ = try await connection.request("artifacts.exclude", params: .object([
            "taskId": .string(taskId), "artifactId": .string(artifactId), "excluded": .bool(excluded),
        ]))
    }

    /// R5-2: run `turnId` again with each of `choices` in its own isolated copy.
    /// B7: `original` is the turn's message as the sheet first showed it.
    public func startRerun(taskId: String, turnId: String, message: String, original: String? = nil,
                           brief: Bool, choices: [LiveRerunChoice]) async throws -> LiveRerunStarted {
        let targets: [JSONValue] = choices.map { choice in
            var target: [String: JSONValue] = ["configurationId": .string(choice.configurationId)]
            if let model = choice.model { target["model"] = .string(model) }
            return .object(target)
        }
        var params: [String: JSONValue] = [
            "taskId": .string(taskId), "turnId": .string(turnId), "message": .string(message),
            "brief": .bool(brief), "targets": .array(targets),
        ]
        if let original { params["originalMessage"] = .string(original) }
        let frame = try await connection.request("rerun.start", params: .object(params))
        return LiveRerunStarted.decode(frame.result)
    }

    /// 2026-11-12: start a round-table discussion; the reply is the discussion.
    public func startDiscussion(projectId: String, start: LiveDiscussionStart) async throws -> LiveDiscussion? {
        let list: [JSONValue] = start.members.map { choice in
            var member: [String: JSONValue] = ["configurationId": .string(choice.configurationId)]
            if let model = choice.model { member["model"] = .string(model) }
            let angle = choice.angle.trimmingCharacters(in: .whitespacesAndNewlines)
            if !angle.isEmpty { member["angle"] = .string(angle) }
            return .object(member)
        }
        let frame = try await connection.request("discussion.start", params: .object([
            "projectId": .string(projectId), "topic": .string(start.topic), "members": .array(list),
            "moderator": .number(String(start.moderator)), "rounds": .number(String(start.rounds)),
            "anonymous": .bool(start.anonymous), "format": .string(start.format),
            "revisions": .number(String(start.revisions)),
            "requirements": .string(start.requirements),
        ]))
        return LiveDiscussion.decode(frame.result["discussion"])
    }

    /// 2026-11-12: a discussion as it stands.
    public func discussion(taskId: String) async throws -> LiveDiscussion? {
        let frame = try await connection.request("discussion.get", params: .object(["taskId": .string(taskId)]))
        return LiveDiscussion.decode(frame.result["discussion"])
    }

    /// 2026-11-13: the person speaks in a discussion; `mentions` (member
    /// indexes) asks only them.
    public func sayInDiscussion(taskId: String, text: String, mentions: [Int]) async throws -> LiveDiscussion? {
        let frame = try await connection.request("discussion.say", params: .object([
            "taskId": .string(taskId), "text": .string(text),
            "mentions": .array(mentions.map { .number(String($0)) }),
        ]))
        return LiveDiscussion.decode(frame.result["discussion"])
    }

    /// 2026-11-12: `pause` / `resume` / `summarize` / `stop`; 2026-11-13 `again`.
    public func discussionAction(taskId: String, action: String) async throws -> LiveDiscussion? {
        let frame = try await connection.request("discussion.\(action)",
                                                  params: .object(["taskId": .string(taskId)]))
        return LiveDiscussion.decode(frame.result["discussion"])
    }

    /// R5-2: this session's reruns, each with its original turn beside the runs.
    public func reruns(taskId: String) async throws -> [LiveRerunGroup] {
        let frame = try await connection.request("rerun.list", params: .object(["taskId": .string(taskId)]))
        return LiveRerunGroup.decodeList(frame.result["groups"])
    }

    /// R2-1: what `action` (`undo` / `restore`) would do, or do it.
    public func turnPlan(taskId: String, turnId: String, action: String, apply: Bool) async throws -> LiveTurnPlan {
        let frame = try await connection.request(apply ? "turns.apply" : "turns.plan", params: .object([
            "taskId": .string(taskId), "turnId": .string(turnId), "action": .string(action),
        ]))
        return LiveTurnPlan.decode(frame.result["plan"])
    }

    /// R2-2: the hunks of `scope` (`turn` / `seen` / `session`).
    public func changesDiff(taskId: String, scope: String, turnId: String?) async throws -> LiveReviewDiff {
        var params: [String: JSONValue] = ["taskId": .string(taskId), "scope": .string(scope)]
        if let turnId { params["turnId"] = .string(turnId) }
        let frame = try await connection.request("changes.diff", params: .object(params))
        return LiveReviewDiff.decode(frame.result["diff"])
    }

    public func changeAction(_ method: String, taskId: String, scope: String, turnId: String?, hunkId: String,
                             text: String?) async throws {
        var params: [String: JSONValue] = [
            "taskId": .string(taskId), "scope": .string(scope), "hunkId": .string(hunkId),
        ]
        if let turnId { params["turnId"] = .string(turnId) }
        if let text { params["text"] = .string(text) }
        _ = try await connection.request(method, params: .object(params))
    }

    public func sendComments(taskId: String) async throws {
        _ = try await connection.request("changes.sendComments", params: .object(["taskId": .string(taskId)]))
    }

    public func markSeen(taskId: String) async throws {
        _ = try await connection.request("changes.markSeen", params: .object(["taskId": .string(taskId)]))
    }

    /// R2-3b: the task's isolated copy (`copies.get`); nil when it has none.
    public func copyInfo(taskId: String) async throws -> LiveCopyInfo? {
        let frame = try await connection.request("copies.get", params: .object(["taskId": .string(taskId)]))
        return LiveCopyInfo.decode(frame.result)
    }

    /// Returns how many processes still running in the copy were stopped.
    @discardableResult
    public func removeCopy(taskId: String) async throws -> Int {
        let frame = try await connection.request("copies.remove", params: .object(["taskId": .string(taskId)]))
        return frame.result["stopped"]?.numberText.flatMap { Int($0) } ?? 0
    }

    public func bringAll(taskId: String) async throws -> (applied: Int, conflicts: Int) {
        let frame = try await connection.request("changes.bringAll", params: .object(["taskId": .string(taskId)]))
        func n(_ key: String) -> Int { frame.result[key]?.numberText.flatMap { Int($0) } ?? 0 }
        return (n("applied"), n("conflicts"))
    }

    public func resolveConflicts(taskId: String) async throws -> String {
        let frame = try await connection.request("changes.resolveConflicts",
                                                 params: .object(["taskId": .string(taskId)]))
        return frame.result["prompt"]?.stringValue ?? ""
    }

    public func acceptTurn(taskId: String, turnId: String) async throws {
        _ = try await connection.request("turns.accept", params: .object([
            "taskId": .string(taskId), "turnId": .string(turnId),
        ]))
    }

    /// R3-2: task id → its agent's retry streak, for sessions on this Mac.
    public func retryAttention() async throws -> [(String, SessionTranscriptStats.RetryStreak)] {
        let frame = try await connection.request("session.retryAttention", params: .object([:]))
        return (frame.result["retries"]?.arrayValue ?? []).compactMap { item in
            guard let taskId = item.objectValue?["taskId"]?.stringValue,
                  let retry = SessionTranscriptStats.RetryStreak.decode(item) else { return nil }
            return (taskId, retry)
        }
    }

    /// R3-3a (`session.changeCost`): one agent configuration and model's
    /// turns, summed by what became of their changes.
    public struct ChangeCostBucket: Sendable, Equatable, Decodable {
        public var turns: Int
        public var tokens: Int
        /// nil once any of its turns is unpriced: no partial sums.
        public var costUsd: Double?

        public init(turns: Int = 0, tokens: Int = 0, costUsd: Double? = nil) {
            self.turns = turns
            self.tokens = tokens
            self.costUsd = costUsd
        }
    }

    public struct ChangeCostRow: Sendable, Equatable, Decodable {
        public var agent: String
        public var configId: String?
        public var config: String?
        public var model: String
        public var accepted: ChangeCostBucket
        public var undone: ChangeCostBucket
        public var pending: ChangeCostBucket
        public var noChange: ChangeCostBucket

        public init(agent: String, configId: String? = nil, config: String? = nil, model: String,
                    accepted: ChangeCostBucket = .init(), undone: ChangeCostBucket = .init(),
                    pending: ChangeCostBucket = .init(), noChange: ChangeCostBucket = .init()) {
            self.agent = agent
            self.configId = configId
            self.config = config
            self.model = model
            self.accepted = accepted
            self.undone = undone
            self.pending = pending
            self.noChange = noChange
        }
    }

    /// Rows of `session.changeCost`; a row that does not decode is dropped.
    public static func changeCostRows(_ result: JSONValue) -> [ChangeCostRow] {
        (result["rows"]?.arrayValue ?? []).compactMap { row in
            let object = row.foundationObject
            guard JSONSerialization.isValidJSONObject(object),
                  let data = try? JSONSerialization.data(withJSONObject: object) else { return nil }
            return try? JSONDecoder().decode(ChangeCostRow.self, from: data)
        }
    }

    public func changeCost(rangeDays: Int) async throws -> [ChangeCostRow] {
        let frame = try await connection.request(
            "session.changeCost",
            params: .object(["rangeDays": .number(String(rangeDays)), "agent": .string("all")])
        )
        return Self.changeCostRows(frame.result)
    }

    public func deliveryAttention() async throws -> [LiveDelivery] {
        let frame = try await connection.request("delivery.attention", params: .object([:]))
        return (frame.result["deliveries"]?.arrayValue ?? []).compactMap { LiveDelivery.decode($0) }
    }

    public func delegationRoles() async throws -> [LiveDelegationRole] {
        let frame = try await connection.request("delegation.roles", params: .object([:]))
        return (frame.result["roles"]?.arrayValue ?? []).compactMap(LiveDelegationRole.decode)
    }

    public func saveDelegationRole(_ role: LiveDelegationRole) async throws {
        _ = try await connection.request("delegation.saveRole", params: .object(["role": role.json]))
    }

    public func deleteDelegationRole(id: String) async throws {
        _ = try await connection.request("delegation.deleteRole", params: .object(["id": .string(id)]))
    }

    public func delegationAudit(taskId: String) async throws -> [LiveDelegationAudit] {
        let frame = try await connection.request("delegation.audit", params: .object(["taskId": .string(taskId)]))
        return (frame.result["entries"]?.arrayValue ?? []).compactMap(LiveDelegationAudit.decode)
    }

    public func delegationStats() async throws -> [LiveReputationRow] {
        let frame = try await connection.request("delegation.stats", params: .object([:]))
        return (frame.result["rows"]?.arrayValue ?? []).compactMap(LiveReputationRow.decode)
    }

    /// B4-2: delegations that need the user (`delegation.attention`).
    /// M4 (2026-12-04): 有事要你决定, as the host works it out.
    public func attention() async throws -> [LiveAttentionItem] {
        let frame = try await connection.request("attention.list", params: .object([:]))
        return (frame.result["items"]?.arrayValue ?? []).compactMap(LiveAttentionItem.decode)
    }

    public func delegationAttention() async throws -> [LiveDelegationCard] {
        let frame = try await connection.request("delegation.attention", params: .object([:]))
        return (frame.result["items"]?.arrayValue ?? []).compactMap(LiveDelegationCard.decode)
    }

    /// B4-3: the board a task works on (its parent's when it is a child).
    public func board(taskId: String) async throws -> (board: LiveBoard, shared: Bool) {
        let frame = try await connection.request("board.get", params: .object(["taskId": .string(taskId)]))
        return (LiveBoard.decode(frame.result["board"]) ?? LiveBoard(ownerTaskId: taskId),
                frame.result["shared"]?.boolValue ?? false)
    }

    /// B4-3: add an entry (`kind` + `text`) or change one (`id` + `state`).
    public func writeBoard(taskId: String, id: String? = nil, kind: String? = nil, text: String? = nil,
                           state: String? = nil) async throws {
        var entry: [String: JSONValue] = [:]
        if let id { entry["id"] = .string(id) }
        if let kind { entry["kind"] = .string(kind) }
        if let text { entry["text"] = .string(text) }
        if let state { entry["state"] = .string(state) }
        _ = try await connection.request(
            "board.write", params: .object(["taskId": .string(taskId), "entry": .object(entry)]))
    }

    public func decideBoard(taskId: String, entryId: String, accept: Bool) async throws {
        _ = try await connection.request("board.decide", params: .object([
            "taskId": .string(taskId), "entryId": .string(entryId), "accept": .bool(accept),
        ]))
    }

    /// B4-3: proposed decisions and stale claims on every board.
    public func boardAttention() async throws -> [LiveBoardAttention] {
        let frame = try await connection.request("board.attention", params: .object([:]))
        return (frame.result["items"]?.arrayValue ?? []).compactMap(LiveBoardAttention.decode)
    }

    // MARK: B5-1 memory

    /// A scope's items (`projectId` nil = global) and whether the project uses memory.
    public func memoryList(projectId: String?, query: String?) async throws
        -> (items: [LiveMemoryItem], enabled: Bool?) {
        var params: [String: JSONValue] = [:]
        if let projectId { params["projectId"] = .string(projectId) }
        if let query { params["query"] = .string(query) }
        let frame = try await connection.request("memory.list", params: .object(params))
        return ((frame.result["items"]?.arrayValue ?? []).compactMap { LiveMemoryItem.decode($0) },
                frame.result["enabled"]?.boolValue)
    }

    /// E8: what a session started now in this scope would be handed.
    public func memoryLoad(projectId: String?) async throws -> LiveMemoryLoad? {
        var params: [String: JSONValue] = [:]
        if let projectId { params["projectId"] = .string(projectId) }
        let frame = try await connection.request("memory.profile", params: .object(params))
        return LiveMemoryLoad.decode(frame.result)
    }

    /// The user keeps something (`/记住`, the memory page; `supersedes` = an edit).
    public func remember(projectId: String?, kind: String, category: String? = nil, text: String,
                         supersedes: String? = nil, taskId: String? = nil, source: String? = nil)
        async throws -> LiveMemoryItem {
        var draft: [String: JSONValue] = ["kind": .string(kind), "text": .string(text)]
        if let projectId { draft["projectId"] = .string(projectId) }
        if let category { draft["category"] = .string(category) }
        if let supersedes { draft["supersedes"] = .string(supersedes) }
        var params: [String: JSONValue] = ["draft": .object(draft)]
        if let taskId { params["taskId"] = .string(taskId) }
        if let source { params["source"] = .string(source) }
        let frame = try await connection.request("memory.remember", params: .object(params))
        guard let item = LiveMemoryItem.decode(frame.result["item"]) else {
            throw MalformedReply.malformedReply("memory.remember needs an item")
        }
        return item
    }

    /// `memory.confirm/archive/pin/move/undo/forget {id, …}`.
    public func memoryAction(_ method: String, id: String, _ extra: [String: JSONValue] = [:]) async throws {
        var params = extra
        params["id"] = .string(id)
        _ = try await connection.request(method, params: .object(params))
    }

    /// A memory method's reply. `timeout` for a call that runs a model on
    /// the host (目检 2026-11-15: 现在整理 said "宿主没有及时回应" at 30 s
    /// while the dream went on and finished).
    /// M2 (2026-12-04): what one task was handed or found from memory.
    public func memoryUses(taskId: String) async throws -> [LiveMemoryUse] {
        let reply = try await memoryCall("memory.usesOf", ["taskId": .string(taskId)])
        return (reply["uses"]?.arrayValue ?? []).compactMap(LiveMemoryUse.decode)
    }

    public func memoryCall(_ method: String, _ params: [String: JSONValue],
                           timeout: Duration = .seconds(30)) async throws -> JSONValue {
        try await connection.request(method, params: .object(params), timeout: timeout).result
    }

    /// Read or set "为这个项目启用记忆".
    public func memoryProject(projectId: String, enabled: Bool? = nil) async throws -> Bool {
        var params: [String: JSONValue] = ["projectId": .string(projectId)]
        if let enabled { params["enabled"] = .bool(enabled) }
        let frame = try await connection.request("memory.project", params: .object(params))
        return frame.result["enabled"]?.boolValue ?? false
    }

    public func memoryNative(projectId: String?) async throws -> [LiveNativeMemory] {
        let frame = try await connection.request(
            "memory.native", params: .object(projectId.map { ["projectId": .string($0)] } ?? [:]))
        return (frame.result["files"]?.arrayValue ?? []).compactMap(LiveNativeMemory.decode)
    }

    /// Proposals waiting for the user, in every scope.
    public func memoryAttention() async throws -> [LiveMemoryItem] {
        let frame = try await connection.request("memory.attention", params: .object([:]))
        return (frame.result["items"]?.arrayValue ?? []).compactMap { LiveMemoryItem.decode($0) }
    }

    /// C2 (2026-11-20): all of `memory.attention` in one call — memory and
    /// skill proposals, and the Wikis a withdrawal could not reach yet.
    public func memoryAttentionAll() async throws
        -> (items: [LiveMemoryItem], proposals: [LiveSkillProposal], wikiBacklog: [LiveWikiBacklog]) {
        let frame = try await connection.request("memory.attention", params: .object([:]))
        return ((frame.result["items"]?.arrayValue ?? []).compactMap { LiveMemoryItem.decode($0) },
                (frame.result["proposals"]?.arrayValue ?? []).compactMap { LiveSkillProposal.decode($0) },
                (frame.result["wikiBacklog"]?.arrayValue ?? []).compactMap(LiveWikiBacklog.decode))
    }

    // MARK: B5-2 extraction

    /// Read, or save, the 整理设置.
    public func memorySettings(_ settings: LiveMemorySettings? = nil) async throws -> LiveMemorySettings {
        let frame = try await connection.request(
            "memory.settings", params: .object(settings.map { ["settings": $0.json] } ?? [:]))
        return LiveMemorySettings.decode(frame.result["settings"])
    }

    public func memoryRuns() async throws -> LiveMemoryRunsPage {
        let frame = try await connection.request("memory.runs", params: .object([:]))
        return LiveMemoryRunsPage.decode(frame.result)
    }

    public func memoryModels() async throws -> [LiveMemoryModelChoice] {
        let frame = try await connection.request("memory.models", params: .object([:]))
        return (frame.result["models"]?.arrayValue ?? []).compactMap(LiveMemoryModelChoice.decode)
    }

    /// 整理这次会话 / 重试: the row it recorded.
    public func memoryExtract(taskId: String) async throws -> LiveMemoryRun? {
        let frame = try await connection.request("memory.extract", params: .object(["taskId": .string(taskId)]))
        return LiveMemoryRun.decode(frame.result["run"])
    }

    /// Q4: 整理历史会话's plan — counts and estimated cost, nothing sent.
    public func memoryHistoryPlan(projectId: String, sinceMs: UInt64?) async throws -> LiveMemoryHistoryPlan {
        var params: [String: JSONValue] = ["projectId": .string(projectId)]
        if let sinceMs { params["sinceMs"] = .number(String(sinceMs)) }
        let frame = try await connection.request("memory.historyPlan", params: .object(params))
        return LiveMemoryHistoryPlan.decode(frame.result)
    }

    /// Q4: extract one imported session.
    public func memoryExtractImported(id: String) async throws -> LiveMemoryRun? {
        let frame = try await connection.request("memory.extractImported", params: .object(["id": .string(id)]))
        return LiveMemoryRun.decode(frame.result["run"])
    }

    public func memoryImportNative(path: String, projectId: String?) async throws -> (imported: Int, skipped: Int) {
        var params: [String: JSONValue] = ["path": .string(path)]
        if let projectId { params["projectId"] = .string(projectId) }
        let frame = try await connection.request("memory.importNative", params: .object(params))
        return (frame.result["imported"]?.numberText.flatMap { Int($0) } ?? 0,
                frame.result["skipped"]?.numberText.flatMap { Int($0) } ?? 0)
    }

    // MARK: B5-3b skill proposals

    public func skillProposals() async throws -> [LiveSkillProposal] {
        let frame = try await connection.request("memory.proposals", params: .object([:]))
        return (frame.result["proposals"]?.arrayValue ?? []).compactMap { LiveSkillProposal.decode($0) }
    }

    /// Pending proposals (they come with `memory.attention`).
    public func skillAttention() async throws -> [LiveSkillProposal] {
        let frame = try await connection.request("memory.attention", params: .object([:]))
        return (frame.result["proposals"]?.arrayValue ?? []).compactMap { LiveSkillProposal.decode($0) }
    }

    /// `memory.proposalEdit` / `proposalDecide` / `skillVersion` / `skillDisable`.
    public func skillAction(_ method: String, id: String, _ extra: [String: JSONValue]) async throws {
        var params = extra
        params["id"] = .string(id)
        _ = try await connection.request(method, params: .object(params))
    }

    // MARK: B5.5-1 project Wiki

    /// One `wiki.*` call for `projectId`; the reply's result.
    public func wiki(_ method: String, projectId: String, _ extra: [String: JSONValue] = [:]) async throws -> JSONValue {
        var params = extra
        params["projectId"] = .string(projectId)
        return try await connection.request(method, params: .object(params)).result
    }

    // MARK: Q-R6 reference library

    /// 2026-11-13 Smart Friend: the expert and the configurations it can run
    /// on; `set` (with an optional model) or `clear` change it first.
    public func expert(set configurationId: String? = nil, model: String? = nil,
                       clear: Bool = false) async throws -> (LiveExpert?, [LiveExpertChoice]) {
        var params: [String: JSONValue] = [:]
        if clear { params["clear"] = .bool(true) }
        if let configurationId {
            var set: [String: JSONValue] = ["configurationId": .string(configurationId)]
            if let model { set["model"] = .string(model) }
            params["set"] = .object(set)
        }
        let frame = try await connection.request("delegation.expert", params: .object(params))
        return (LiveExpert.decode(frame.result["expert"]),
                (frame.result["choices"]?.arrayValue ?? []).compactMap(LiveExpertChoice.decode))
    }

    public func references() async throws -> [LiveReference] {
        let frame = try await connection.request("references.list", params: .object([:]))
        return (frame.result["references"]?.arrayValue ?? []).compactMap(LiveReference.decode)
    }

    public func addReference(path: String, name: String?, purpose: String?) async throws -> LiveReference {
        var params: [String: JSONValue] = ["path": .string(path)]
        if let name, !name.isEmpty { params["name"] = .string(name) }
        if let purpose, !purpose.isEmpty { params["purpose"] = .string(purpose) }
        let frame = try await connection.request("references.add", params: .object(params))
        guard let reference = LiveReference.decode(frame.result["reference"]) else {
            throw MalformedReply.malformedReply("references.add needs a reference")
        }
        return reference
    }

    public func removeReference(id: String) async throws {
        _ = try await connection.request("references.remove", params: .object(["id": .string(id)]))
    }

    public func reindexReference(id: String) async throws {
        _ = try await connection.request("references.reindex", params: .object(["id": .string(id)]))
    }

    /// B4-1: loops that need the user (`review.attention`): task id → card.
    public func reviewAttention() async throws -> [String: LiveReviewCard] {
        let frame = try await connection.request("review.attention", params: .object([:]))
        var result: [String: LiveReviewCard] = [:]
        for row in frame.result["items"]?.arrayValue ?? [] {
            guard let task = row["taskId"]?.stringValue, let card = row["card"].flatMap(LiveReviewCard.decode)
            else { continue }
            result[task] = card
        }
        return result
    }

    /// Tasks whose latest auto-check run failed (`session.autoCheck.failures`):
    /// task id → (summary, finished at ms).
    public func autoCheckFailures() async throws -> [String: (summary: String, atMs: UInt64)] {
        let frame = try await connection.request("session.autoCheck.failures", params: .object([:]))
        return Self.decodeAutoCheckFailures(frame.result)
    }

    public static func decodeAutoCheckFailures(_ value: JSONValue) -> [String: (summary: String, atMs: UInt64)] {
        var result: [String: (summary: String, atMs: UInt64)] = [:]
        for row in value["failures"]?.arrayValue ?? [] {
            guard let task = row["taskId"]?.stringValue, let summary = row["summary"]?.stringValue else { continue }
            result[task] = (summary, row["atMs"].flatMap { UInt64($0.numberText ?? "") } ?? 0)
        }
        return result
    }

    /// A14b (2026-11-07): whether an idle Agent's process is released after
    /// `idleMinutes`; never while it has background work (`session.idleRelease.get`).
    public func idleRelease() async throws -> (enabled: Bool, idleMinutes: Int) {
        let frame = try await connection.request("session.idleRelease.get", params: .object([:]))
        return try Self.decodeIdleRelease(frame.result)
    }

    public func setIdleRelease(enabled: Bool) async throws -> (enabled: Bool, idleMinutes: Int) {
        let frame = try await connection.request("session.idleRelease.set",
                                                 params: .object(["enabled": .bool(enabled)]))
        return try Self.decodeIdleRelease(frame.result)
    }

    /// 2026-11-14 宿主重启后续跑: 继续 a session an Aeroric restart cut.
    public func continueAfterRestart(taskId: String) async throws {
        _ = try await connection.request("session.continueAfterRestart",
                                         params: .object(["taskId": .string(taskId)]))
    }

    /// 2026-11-14 无人值守自动重试: stop waiting to retry.
    public func cancelAutoRetry(taskId: String) async throws {
        _ = try await connection.request("session.autoRetry.cancel",
                                         params: .object(["taskId": .string(taskId)]))
    }

    /// C6: whether 额度恢复后自动继续 can be turned on for the session's last
    /// turn; `dueMs` is when it would go, `reason` why it cannot.
    public struct AutoRetryOffer: Equatable, Sendable {
        public var available: Bool
        public var dueMs: UInt64?
        public var reason: String?

        public init(available: Bool, dueMs: UInt64? = nil, reason: String? = nil) {
            self.available = available
            self.dueMs = dueMs
            self.reason = reason
        }
    }

    public func autoRetryOffer(taskId: String) async throws -> AutoRetryOffer {
        let frame = try await connection.request("session.autoRetry.offer",
                                                 params: .object(["taskId": .string(taskId)]))
        return AutoRetryOffer(available: frame.result["available"]?.boolValue ?? false,
                              dueMs: frame.result["dueMs"]?.numberText.flatMap { UInt64($0) },
                              reason: frame.result["reason"]?.stringValue)
    }

    /// C6: turn on 额度恢复后自动继续 for the session's last turn.
    public func armAutoRetry(taskId: String) async throws {
        _ = try await connection.request("session.autoRetry.arm",
                                         params: .object(["taskId": .string(taskId)]))
    }

    /// Whether unattended sessions are continued on their own after a restart.
    public func resumeAfterRestart() async throws -> Bool {
        let frame = try await connection.request("session.resumeAfterRestart.get", params: .object([:]))
        guard let enabled = frame.result["enabled"]?.boolValue else {
            throw MalformedReply.malformedReply("session.resumeAfterRestart needs enabled")
        }
        return enabled
    }

    public func setResumeAfterRestart(enabled: Bool) async throws -> Bool {
        let frame = try await connection.request("session.resumeAfterRestart.set",
                                                 params: .object(["enabled": .bool(enabled)]))
        guard let enabled = frame.result["enabled"]?.boolValue else {
            throw MalformedReply.malformedReply("session.resumeAfterRestart needs enabled")
        }
        return enabled
    }

    public static func decodeIdleRelease(_ value: JSONValue) throws -> (enabled: Bool, idleMinutes: Int) {
        guard let enabled = value["enabled"]?.boolValue,
              let minutes = value["idleMinutes"]?.numberText.flatMap({ Int($0) }) else {
            throw MalformedReply.malformedReply("session.idleRelease needs enabled and idleMinutes")
        }
        return (enabled, minutes)
    }

    public static func decodeAutoCheck(_ value: JSONValue) throws -> (tests: Bool, diagnostics: Bool) {
        guard let tests = value["tests"]?.boolValue, let diagnostics = value["diagnostics"]?.boolValue else {
            throw MalformedReply.malformedReply("session.autoCheck.get needs tests and diagnostics")
        }
        return (tests, diagnostics)
    }

    public func state(taskId: String) async throws -> LiveSessionState {
        let frame = try await connection.request(LiveSessionContract.stateMethod,
                                                 params: LiveSessionRequest.state(taskId: taskId))
        do {
            return try LiveSessionState.decode(frame.result)
        } catch let error as LiveSessionDecodeError {
            throw MalformedReply.malformedReply("session.state: \(error.reason)")
        }
    }

    public func updates(taskId: String, after: UInt64, limit: Int? = nil) async throws -> LiveUpdatesBatch {
        let frame = try await connection.request(LiveSessionContract.updatesMethod,
                                                 params: LiveSessionRequest.updates(taskId: taskId, after: after, limit: limit))
        do {
            return try LiveUpdatesBatch.decode(frame.result)
        } catch let error as LiveSessionDecodeError {
            throw MalformedReply.malformedReply("session.updates: \(error.reason)")
        }
    }
}
