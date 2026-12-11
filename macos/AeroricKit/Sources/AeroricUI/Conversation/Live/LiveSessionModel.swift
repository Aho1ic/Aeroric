import Foundation
import AeroricProtocol

/// One row of the live (not yet in history) part of a session.
public enum LiveItem: Identifiable, Equatable, Sendable {
    /// The user's own message, echoed locally until history has it. `steer`:
    /// sent while a turn ran (插话), waiting until the agent answers past it.
    case userEcho(id: String, text: String, steer: LiveSteer)
    case message(id: String, text: String)
    case thought(id: String, text: String, summary: Bool)
    case tool(LiveTool)
    case notice(id: String, message: String, recoverable: Bool)
    /// An informational line from the agent (`notice`).
    case info(id: String, level: String, message: String)
    /// An approval answered from an "always allow in this session" grant.
    case autoApproved(id: String, kind: String, summary: String, subject: String)
    /// B4′: the handoff card (a brief this session was given).
    case handoff(id: String, reason: String, checkpoint: LiveCheckpoint)
    /// B4′: the clarification card, waiting for the user to accept criteria.
    case clarification(id: String, LiveClarification)
    /// B4′: a side branch's result card.
    case branchReturned(id: String, LiveBranchResult)
    /// B4-1: a review loop's card (one per `reviewId`, updated in place).
    case review(id: String, LiveReviewCard)
    /// B4-2: a delegation's card (one per `delegationId`, updated in place).
    case delegation(id: String, LiveDelegationCard)
    /// Protocol content this build does not render (INV-12: shown, not dropped).
    case unknown(id: String, kind: String)

    public var id: String {
        switch self {
        case let .userEcho(id, _, _): "user:\(id)"
        case let .message(id, _): "message:\(id)"
        case let .thought(id, _, _): "thought:\(id)"
        case let .tool(tool): "tool:\(tool.id)"
        case let .notice(id, _, _): "notice:\(id)"
        case let .info(id, _, _): "info:\(id)"
        case let .autoApproved(id, _, _, _): "auto:\(id)"
        case let .handoff(id, _, _): "handoff:\(id)"
        case let .clarification(id, _): "clarify:\(id)"
        case let .branchReturned(id, _): "branch:\(id)"
        case let .review(id, _): "review:\(id)"
        case let .delegation(id, _): "delegation:\(id)"
        case let .unknown(id, _): "unknown:\(id)"
        }
    }
}

/// Where a message sent during a turn stands.
public enum LiveSteer: Equatable, Sendable {
    case none
    /// Queued: the agent sees it once the running tool finishes.
    case waiting
    /// The agent has moved on past it.
    case delivered
}

/// A13: an agent repeating itself within one turn. Only a hint — the
/// candidate library says runaway detection reminds, it never stops the agent.
public enum LiveLoop: Equatable, Sendable {
    case none
    /// The same call `count` times in a row.
    case repeating(title: String, count: Int)
    /// Two calls alternating (A B A B …) for `cycles` rounds.
    case alternating(cycles: Int)

    public static let repeatThreshold = 3
    public static let alternationCycles = 3

    static func signature(kind: LiveToolKind, title: String, input: JSONValue) -> String {
        "\(kind)|\(title)|\(input)"
    }

    /// Looks only at the tail: what the agent is doing right now.
    public static func of(_ signatures: [String]) -> LiveLoop {
        guard let last = signatures.last else { return .none }
        let run = signatures.reversed().prefix { $0 == last }.count
        if run >= repeatThreshold {
            return .repeating(title: title(of: last), count: run)
        }
        let pairs = alternationCycles * 2
        if signatures.count >= pairs {
            let tail = Array(signatures.suffix(pairs))
            let a = tail[0], b = tail[1]
            if a != b, tail.enumerated().allSatisfy({ $0.element == ($0.offset % 2 == 0 ? a : b) }) {
                return .alternating(cycles: alternationCycles)
            }
        }
        return .none
    }

    private static func title(of signature: String) -> String {
        signature.split(separator: "|", maxSplits: 2).dropFirst().first.map(String.init) ?? ""
    }

    public var text: String? {
        switch self {
        case .none: nil
        case let .repeating(title, count): "Agent 连续 \(count) 次执行同一个操作（\(title)），可能在原地打转。"
        case let .alternating(cycles): "Agent 在两个操作之间来回切换（\(cycles) 轮），可能在原地打转。"
        }
    }
}

/// A14: a running turn that has gone quiet. Only a hint — nothing is stopped or
/// retried; a long command can legitimately print nothing for a while.
public enum LiveStall: Equatable, Sendable {
    case none
    /// No new output for 5 minutes.
    case suspicious(minutes: Int)
    /// No new output for 15 minutes.
    case severe(minutes: Int)

    public static let suspiciousAfterMs: UInt64 = 5 * 60 * 1000
    public static let severeAfterMs: UInt64 = 15 * 60 * 1000

    /// Quiet time counts from the newest update, or from when the page first
    /// saw the turn running (`since`). Waiting on the user is not a stall.
    public static func of(turnActive: Bool, waitingOnUser: Bool, lastActivityAtMs: UInt64?,
                          since: UInt64, nowMs: UInt64) -> LiveStall {
        guard turnActive, !waitingOnUser else { return .none }
        let last = max(lastActivityAtMs ?? since, since)
        guard nowMs > last else { return .none }
        let quiet = nowMs - last
        let minutes = Int(quiet / 60_000)
        if quiet >= severeAfterMs { return .severe(minutes: minutes) }
        if quiet >= suspiciousAfterMs { return .suspicious(minutes: minutes) }
        return .none
    }

    public var isSevere: Bool {
        if case .severe = self { true } else { false }
    }

    public var text: String? {
        switch self {
        case .none: nil
        case let .suspicious(minutes): "已 \(minutes) 分钟没有新输出：可能在跑长命令，也可能卡住了。"
        case let .severe(minutes): "已 \(minutes) 分钟没有新输出，可能卡住了。可以中断这一轮后重试。"
        }
    }
}

/// A05: one turn's working-tree changes.
public struct LiveTurnChanges: Equatable, Sendable {
    public var turnId: String
    public var files: [LiveFileChange]
    public var additions: UInt64
    public var deletions: UInt64
    public var truncated: Bool
    /// The update's place in the session (B2: orders it against checks).
    public var seq: UInt64 = 0

    /// `+12 −3 · 2 个文件` (`+` 前缀的文件数在截断时为“至少”)。
    public var summary: String {
        let count = truncated ? "\(files.count)+" : "\(files.count)"
        return "+\(additions) −\(deletions) · \(count) 个文件"
    }
}

/// A05: the project's checks after a turn that changed files.
public struct LiveAutoCheck: Equatable, Sendable {
    public var turnId: String
    /// `running` | `passed` | `failed` | `cancelled` | `skipped`.
    public var state: String
    public var items: [LiveAutoCheckItem]
    /// B2: why only the task's command checks ran.
    public var note: String? = nil
    /// The update's place in the session.
    public var seq: UInt64 = 0

    public var failing: [LiveAutoCheckItem] { items.filter { $0.state != "passed" && $0.state != "cancelled" } }

    /// B4: some output was cut or a check did not finish: the verdict may
    /// rest on less than it seems.
    public var incomplete: Bool {
        items.contains { $0.truncated || $0.state == "error" || $0.state == "timedOut" }
    }

    /// B4: one item's raw verdict in a line: `退出码 1 · 3 个问题 · 2.4 秒`.
    public static func facts(_ item: LiveAutoCheckItem) -> String? {
        var parts: [String] = []
        if item.optional { parts.append("可选") }
        if let code = item.exitCode { parts.append("退出码 \(code)") }
        if let issues = item.issues, issues > 0 { parts.append("\(issues) 个问题") }
        if let ms = item.durationMs { parts.append(String(format: "%.1f 秒", Double(ms) / 1000)) }
        if item.truncated { parts.append("输出被截断") }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    /// A later turn changed files again, so this verdict no longer describes the tree.
    /// B2: a check of a turn without changes comes after the last changes,
    /// so the order of the updates decides, not the turn ids.
    public func isStale(given changes: LiveTurnChanges?) -> Bool {
        guard let changes, changes.turnId != turnId else { return false }
        if seq > 0 || changes.seq > 0 { return changes.seq > seq }
        return true
    }

    public var title: String {
        switch state {
        case "running": "正在运行项目检查…"
        case "passed": "项目检查通过"
        case "failed": "项目检查失败 · \(failing.count) 项"
        case "cancelled": "项目检查已取消（新一轮开始）"
        case "skipped": "已开启自动检查，但没找到可运行的测试或诊断"
        default: "项目检查：\(state)"
        }
    }

    /// What “把失败发给 Agent” sends; nil when nothing failed.
    public var failureReport: String? {
        guard state == "failed", !failing.isEmpty else { return nil }
        var lines = [note == nil ? "上一轮改动后自动运行的项目检查没有通过，请修复："
                                 : "上一轮之后运行的验收命令检查没有通过，请修复："]
        for item in failing {
            lines.append("")
            lines.append("【\(item.label)】\(item.summary)")
            if item.failures.isEmpty {
                let tail = item.outputTail.split(separator: "\n", omittingEmptySubsequences: false).suffix(30)
                if !tail.isEmpty { lines.append(tail.joined(separator: "\n")) }
            } else {
                lines.append(contentsOf: item.failures.map { "- \($0)" })
            }
        }
        return lines.joined(separator: "\n")
    }
}

public struct LiveTool: Equatable, Sendable {
    public var id: String
    public var kind: LiveToolKind
    public var title: String
    public var input: JSONValue
    public var output: String
    public var status: LiveToolStatus
    public var result: JSONValue?
}

public struct LiveSubagent: Equatable, Sendable {
    public var id: String
    public var title: String
    public var status: String
    /// The latest activity, one line.
    public var detail: String? = nil

    /// The title prefix core gives a background command's card (Claude
    /// `local_bash`, `BACKGROUND_COMMAND_PREFIX`): it is not a subagent.
    public static let backgroundCommandPrefix = "后台命令："

    public var isBackgroundCommand: Bool { title.hasPrefix(Self.backgroundCommandPrefix) }

    /// The title without the background-command prefix.
    public var shownTitle: String {
        isBackgroundCommand ? String(title.dropFirst(Self.backgroundCommandPrefix.count)) : title
    }
}

public struct LiveConfig: Equatable, Sendable {
    public var model: String?
    public var permission: String?
    public var effort: String?
}

/// What applying a batch asks of the caller.
public enum LiveApplyOutcome: Equatable, Sendable {
    /// Applied in order. `turnEnded` = a turn finished in this batch (reload history).
    case applied(turnEnded: Bool)
    /// A gap (host-reported, or a skipped seq): re-read history and `session.state`,
    /// then `resync` — nothing after the hole was applied.
    case needsResync
}

/// Pure reducer from `session.updates` batches to what the session page shows.
/// Updates at or below the cursor are duplicates and dropped; the next seq is
/// applied; anything past a hole stops the batch and asks for a resync.
public struct LiveSessionModel: Equatable, Sendable {
    public private(set) var cursor: UInt64
    public private(set) var items: [LiveItem] = []
    public private(set) var pending: [LivePendingPermission] = []
    /// A2: approvals whose answer the host could not write to the agent,
    /// with its reason; the card stays and can be answered again.
    public private(set) var sendFailures: [String: String] = [:]
    /// Question cards waiting for the user (omp dialogs).
    public private(set) var questions: [LivePendingQuestion] = []
    /// The permission is fixed for this session (omp).
    public private(set) var permissionLocked = false
    public private(set) var plan: [LivePlanEntry] = []
    public private(set) var subagents: [LiveSubagent] = []
    public private(set) var usage: UsageSummary
    /// 2026-10-28 统计栏: timings measured from the updates this page saw.
    public private(set) var stats = SessionStats()
    public private(set) var config: LiveConfig
    public private(set) var turnActive: Bool
    /// 1127e: the latest turn that ended failed (history then catches up
    /// with the person's message alone).
    public private(set) var lastEndFailed = false
    /// A05: the last finished turn's working-tree changes. Kept apart from
    /// `items`, which history replaces after a turn.
    public private(set) var lastTurnChanges: LiveTurnChanges?
    /// B4-1: a review loop of this session is still moving.
    public var reviewOpen: Bool {
        items.contains { if case let .review(_, card) = $0 { return card.isOpen } else { return false } }
    }
    /// A05: the latest project check (kept apart from `items` like the changes).
    public private(set) var lastAutoCheck: LiveAutoCheck?
    /// R1-2: this session's queued messages by id (kept apart from `items`).
    public private(set) var deliveries: [String: LiveDelivery] = [:]
    /// A14: host time (ms) of the newest update applied; nil until one arrives.
    public private(set) var lastActivityAtMs: UInt64?
    /// A13: this turn's tool calls as signatures, for the runaway-loop hint.
    public private(set) var turnToolSignatures: [String] = []
    private var echoCount = 0
    /// R1-2b: echo id → the delivery it is.
    public private(set) var echoDeliveries: [String: String] = [:]
    /// 1126c: Aeroric's warnings kept past the last turn's history (they
    /// are in no transcript); they go when the next turn settles.
    private var keptNotices: Set<String> = []

    public init(state: LiveSessionState) {
        cursor = state.latestSeq
        pending = state.pending
        questions = state.questions
        permissionLocked = state.permissionLocked
        plan = state.plan
        usage = UsageSummary(contextUsed: state.contextUsed, contextLimit: state.contextLimit,
                             inputTokens: state.inputTokens, outputTokens: state.outputTokens,
                             cachedInputTokens: state.cachedInputTokens)
        stats = SessionStats(outputBaseline: state.outputTokens ?? 0)
        config = LiveConfig(model: state.model, permission: state.permission, effort: state.effort)
        turnActive = state.turnActive
        // 1127a: warnings said before this page opened (a new session's
        // page opens a moment after its first turn starts, and an MCP
        // server's failure comes 0.2 s in). From a finished turn they go
        // when the next one settles; from the running one, as usual.
        // 1127e: a driver's error too (a Codex session that could not be
        // created failed before its page opened), shown as an error line.
        for update in state.notices {
            let id = "seq\(update.seq)"
            switch update.kind {
            case let .notice(level, message):
                items.append(.info(id: id, level: level, message: message))
            case let .error(message, _):
                items.append(.info(id: id, level: "error", message: message))
            default:
                continue
            }
            if !state.turnActive { keptNotices.insert(id) }
        }
    }

    /// A2: the user answers again; the old failure no longer describes the card.
    public mutating func clearSendFailure(_ id: String) {
        sendFailures[id] = nil
    }

    /// After a gap: start over from the host's snapshot (history is re-read by the caller).
    public mutating func resync(_ state: LiveSessionState) {
        self = LiveSessionModel(state: state)
    }

    /// History now holds this turn: drop the live rows (D3), keep the rest.
    /// CU F2 (2026-10-31): a delegation card the user can still act on is not
    /// in the transcript, so it stays.
    public mutating func clearItems() {
        // R1-2b: still queued, so not in history yet.
        let queued = Set(echoDeliveries.keys.filter { echo in
            delivery(forEcho: echo).map(Self.waitsForUser) ?? false
        })
        // 1126c: a warning or error Aeroric said during this turn (an MCP
        // server that did not start, a stopped message) is in no transcript:
        // it stays until the next turn settles. A 3-second turn used to take
        // it away before anyone could read it.
        let earlier = keptNotices
        items.removeAll { item in
            if case let .delegation(_, card) = item { return !card.wantsUser }
            if case let .review(_, card) = item { return !card.staysShown }
            if case let .userEcho(id, _, _) = item { return !queued.contains(id) }
            if case let .info(id, level, _) = item {
                return earlier.contains(id) || !["warning", "error"].contains(level)
            }
            return true
        }
        keptNotices = Set(items.compactMap { item in
            if case let .info(id, _, _) = item { return id }
            return nil
        })
        echoDeliveries = echoDeliveries.filter { echo, _ in items.contains { $0.id == "user:\(echo)" } }
    }

    /// CU F2: put back a delegation card the live rows no longer hold (the
    /// page reopened, or a gap reset the model).
    /// The host's card: it replaces the one shown, and one not shown comes
    /// in while it still wants the user.
    public mutating func syncDelegation(_ card: LiveDelegationCard) {
        let same = items.firstIndex {
            if case let .delegation(id, _) = $0 { return id == card.delegationId }
            return false
        }
        if let same {
            if case let .delegation(_, shown) = items[same], shown != card {
                items[same] = .delegation(id: card.delegationId, card)
            }
        } else if card.wantsUser {
            items.append(.delegation(id: card.delegationId, card))
        }
    }

    public mutating func restoreDelegation(_ card: LiveDelegationCard) {
        let held = items.contains {
            if case let .delegation(id, _) = $0 { return id == card.delegationId }
            return false
        }
        if !held { items.append(.delegation(id: card.delegationId, card)) }
    }

    /// 目检 1208a: the host's review card: it replaces the one shown, and one
    /// not shown comes back while it has something for the user.
    public mutating func showReview(_ card: LiveReviewCard) {
        let same = items.firstIndex {
            if case let .review(id, _) = $0 { return id == card.reviewId }
            return false
        }
        if let same {
            items[same] = .review(id: card.reviewId, card)
        } else if card.staysShown || !reviewsSeen.contains(card.reviewId) {
            // 目检 1211f: a review this page has not shown yet comes in even
            // when it already passed — one started from 进度 finished while
            // the page only polled moving cards, and its result never showed.
            appendReview(card)
        }
        reviewsSeen.insert(card.reviewId)
    }

    /// Reviews this page has shown; a finished one cleared after a turn
    /// does not come back.
    private var reviewsSeen: Set<String> = []
    /// 目检 1211f: the session has been reviewed, so 请人审查 has something to
    /// look at even after a reopen (the host reviews the last round's turn).
    public var hasReview: Bool { !reviewsSeen.isEmpty }

    /// The host keeps one loop per task: an older card's buttons would act
    /// on the new one, so it goes.
    private mutating func appendReview(_ card: LiveReviewCard) {
        items.removeAll { if case .review = $0 { return true } else { return false } }
        items.append(.review(id: card.reviewId, card))
    }

    /// Replace a shown delegation card with a fresher one (1123b); a card
    /// not shown stays out.
    public mutating func updateDelegation(_ card: LiveDelegationCard) {
        let same = items.firstIndex {
            if case let .delegation(id, _) = $0 { return id == card.delegationId }
            return false
        }
        if let same { items[same] = .delegation(id: card.delegationId, card) }
    }

    /// The message the user just sent, until history has it. R1-2b: bound to
    /// its delivery; a delivery the live updates already showed is not
    /// echoed twice.
    public mutating func echo(_ text: String, afterTurn: Bool = false, delivery: String? = nil) {
        if let delivery, echoDeliveries.values.contains(delivery) { return }
        echoCount += 1
        let id = "local-\(echoCount)"
        items.append(.userEcho(id: id, text: text, steer: turnActive && !afterTurn ? .waiting : .none))
        if let delivery { echoDeliveries[id] = delivery }
    }

    /// R1-2b: the delivery behind an echoed message.
    public func delivery(forEcho id: String) -> LiveDelivery? {
        echoDeliveries[id].flatMap { deliveries[$0] }
    }

    /// 1204a V5: once history holds the turn, the user's message there keeps
    /// the line its live row had (`已送达 · 插进了第 N 轮`). History and the
    /// queue share no id, so the message is matched by what was typed; the
    /// newest delivery with that text wins.
    public func landedDelivery(forHistoryText text: String) -> LiveDelivery? {
        let typed = Self.comparable(text)
        guard !typed.isEmpty else { return nil }
        return deliveries.values
            .filter { $0.kind == "user" && DeliveryText.landed($0) != nil && Self.comparable($0.text) == typed }
            .max { $0.createdMs < $1.createdMs }
    }

    private static func comparable(_ text: String) -> String {
        AttachedContext.typed(text).trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// R1-2b: a message of the user's that has not gone out (or did not
    /// arrive) and so is not in history yet.
    static func waitsForUser(_ delivery: LiveDelivery) -> Bool {
        ["waiting", "paused", "failed", "unknown"].contains(delivery.state)
    }

    /// R1-2b: the user's queued messages show where they will land — also
    /// after the page reopened or history replaced the live rows — and go
    /// once withdrawn.
    mutating func syncUserEchoes() {
        let held = Set(echoDeliveries.values)
        for delivery in deliveries.values.sorted(by: { $0.createdMs < $1.createdMs })
        where delivery.kind == "user" && Self.waitsForUser(delivery) && !held.contains(delivery.id) {
            echoCount += 1
            let id = "local-\(echoCount)"
            items.append(.userEcho(id: id, text: AttachedContext.typed(delivery.text), steer: .none))
            echoDeliveries[id] = delivery.id
        }
        for (echo, delivery) in echoDeliveries where deliveries[delivery]?.state == "withdrawn" {
            items.removeAll { $0.id == "user:\(echo)" }
            echoDeliveries[echo] = nil
        }
    }

    /// The agent produced something after a 插话: it has seen it.
    private mutating func deliverSteers() {
        for index in items.indices {
            if case let .userEcho(id, text, .waiting) = items[index] {
                items[index] = .userEcho(id: id, text: text, steer: .delivered)
            }
        }
    }

    /// Optimistic config shown until the host's `configChanged` arrives.
    public mutating func setConfig(_ change: LiveConfig) {
        config = LiveConfig(model: change.model ?? config.model, permission: change.permission ?? config.permission,
                            effort: change.effort ?? config.effort)
    }

    public mutating func apply(_ batch: LiveUpdatesBatch) -> LiveApplyOutcome {
        if batch.gapOldestAvailable != nil { return .needsResync }
        var turnEnded = false
        for update in batch.updates {
            if update.seq <= cursor { continue }
            guard update.seq == cursor + 1 else { return .needsResync }
            cursor = update.seq
            lastActivityAtMs = max(lastActivityAtMs ?? 0, update.atMs)
            if reduce(update) { turnEnded = true }
        }
        return .applied(turnEnded: turnEnded)
    }

    /// Returns true when the update ended a turn.
    private mutating func reduce(_ update: LiveSessionUpdate) -> Bool {
        stats.observe(update.kind, atMs: update.atMs)
        switch update.kind {
        case .turnStarted:
            turnActive = true
            turnToolSignatures = []
        case let .turnEnded(_, reason, error, _):
            turnActive = false
            pending.removeAll()
            questions.removeAll()
            deliverSteers()
            lastEndFailed = reason == .failed
            if reason == .failed {
                // 1127e: Codex says the failure as an error just before; once is enough.
                let message = error ?? "这一轮失败了"
                let said = items.suffix(3).contains {
                    if case let .notice(_, earlier, _) = $0 { return earlier == message }
                    return false
                }
                if !said {
                    items.append(.notice(id: "seq\(update.seq)", message: message, recoverable: false))
                }
            } else if reason == .interrupted {
                items.append(.notice(id: "seq\(update.seq)", message: "已中断", recoverable: true))
            }
            return true
        case let .messageChunk(id, role, text):
            if role == "user" { break }
            if !items.contains(where: { $0.id == "message:\(id)" }) { deliverSteers() }
            if let index = items.firstIndex(where: { $0.id == "message:\(id)" }), case let .message(_, existing) = items[index] {
                items[index] = .message(id: id, text: existing + text)
            } else {
                items.append(.message(id: id, text: text))
            }
        case let .messageCompleted(id, text):
            guard let text else { break }
            if let index = items.firstIndex(where: { $0.id == "message:\(id)" }) {
                items[index] = .message(id: id, text: text)
            } else {
                items.append(.message(id: id, text: text))
            }
        case let .thoughtChunk(id, text, summary):
            if let index = items.firstIndex(where: { $0.id == "thought:\(id)" }),
               case let .thought(_, existing, isSummary) = items[index] {
                items[index] = .thought(id: id, text: existing + text, summary: isSummary || summary)
            } else {
                items.append(.thought(id: id, text: text, summary: summary))
            }
        case let .toolCall(id, kind, title, input):
            // Replays are already dropped by seq, so every call here is new.
            turnToolSignatures.append(LiveLoop.signature(kind: kind, title: title, input: input))
            if !items.contains(where: { $0.id == "tool:\(id)" }) {
                items.append(.tool(LiveTool(id: id, kind: kind, title: title, input: input, output: "",
                                            status: .running, result: nil)))
            }
        case let .toolCallUpdate(id, status, outputDelta, result):
            if let index = items.firstIndex(where: { $0.id == "tool:\(id)" }), case var .tool(tool) = items[index] {
                tool.status = status
                if let outputDelta { tool.output += outputDelta }
                if let result { tool.result = result }
                items[index] = .tool(tool)
            } else {
                items.append(.tool(LiveTool(id: id, kind: .other, title: "工具", input: .null,
                                            output: outputDelta ?? "", status: status, result: result)))
            }
        case let .plan(entries):
            plan = entries
        case let .permissionRequest(id, toolCallId, kind, summary, options, subagent):
            if !pending.contains(where: { $0.id == id }) {
                pending.append(LivePendingPermission(id: id, kind: kind, summary: summary, toolCallId: toolCallId,
                                                     options: options.isEmpty ? LivePendingPermission.allOptions : options,
                                                     subagent: subagent))
            }
        case let .permissionResolved(id, _):
            pending.removeAll { $0.id == id }
            sendFailures[id] = nil
        case let .permissionSendFailed(id, state, reason):
            switch state {
            case .failed:
                if pending.contains(where: { $0.id == id }) { sendFailures[id] = reason }
            case .ended:
                // The request is over without the answer: the card goes, a line says why.
                let summary = pending.first { $0.id == id }?.summary
                pending.removeAll { $0.id == id }
                sendFailures[id] = nil
                let line = summary.map { "\(reason)（\($0)）" } ?? reason
                items.append(.notice(id: "seq\(update.seq)", message: line, recoverable: false))
            }
        case let .subagent(id, title, status, detail):
            let agent = LiveSubagent(id: id, title: title, status: status, detail: detail)
            if let index = subagents.firstIndex(where: { $0.id == id }) {
                subagents[index] = agent
            } else {
                subagents.append(agent)
            }
        case let .autoApproved(id, _, kind, summary, subject):
            items.append(.autoApproved(id: id, kind: kind, summary: summary, subject: subject))
        case let .question(question):
            if !questions.contains(where: { $0.id == question.id }) {
                var question = question
                if question.askedAtMs == 0 { question.askedAtMs = update.atMs }
                questions.append(question)
            }
        case let .questionResolved(id, _):
            questions.removeAll { $0.id == id }
        case let .notice(level, message):
            items.append(.info(id: "seq\(update.seq)", level: level, message: message))
        case let .usage(used, limit, input, output, cached):
            usage = UsageSummary(contextUsed: used ?? usage.contextUsed, contextLimit: limit ?? usage.contextLimit,
                                 inputTokens: input ?? usage.inputTokens, outputTokens: output ?? usage.outputTokens,
                                 cachedInputTokens: cached ?? usage.cachedInputTokens)
            stats.outputTokens = usage.outputTokens ?? stats.outputTokens
        case let .configChanged(model, permission, effort):
            setConfig(LiveConfig(model: model, permission: permission, effort: effort))
        case let .error(message, recoverable):
            // R2-1 目检: Codex reports one failure as an error and again as the
            // turn's end; the same words right after each other show once.
            let repeated = items.suffix(3).contains {
                if case let .notice(_, earlier, _) = $0 { return earlier == message }
                return false
            }
            if !repeated {
                items.append(.notice(id: "seq\(update.seq)", message: message, recoverable: recoverable))
            }
        case let .turnChanges(turnId, files, additions, deletions, truncated):
            lastTurnChanges = LiveTurnChanges(turnId: turnId, files: files, additions: additions,
                                              deletions: deletions, truncated: truncated, seq: update.seq)
        case let .autoCheck(turnId, state, items, note):
            lastAutoCheck = LiveAutoCheck(turnId: turnId, state: state, items: items, note: note, seq: update.seq)
        case let .handoff(reason, checkpoint):
            items.append(.handoff(id: "seq\(update.seq)", reason: reason, checkpoint: checkpoint))
        case let .clarification(clarification):
            items.append(.clarification(id: "seq\(update.seq)", clarification))
        case let .branchReturned(result):
            items.append(.branchReturned(id: "seq\(update.seq)", result))
        case let .review(card):
            let same = items.firstIndex {
                if case let .review(id, _) = $0 { return id == card.reviewId }
                return false
            }
            if let same {
                items[same] = .review(id: card.reviewId, card)
            } else {
                appendReview(card)
            }
            reviewsSeen.insert(card.reviewId)
        case let .delegation(card):
            let same = items.firstIndex {
                if case let .delegation(id, _) = $0 { return id == card.delegationId }
                return false
            }
            if let same {
                items[same] = .delegation(id: card.delegationId, card)
            } else {
                items.append(.delegation(id: card.delegationId, card))
            }
        case let .delivery(delivery):
            deliveries[delivery.id] = delivery
            syncUserEchoes()
        case .deliveryReceipt:
            break
        case let .unknown(kind, _):
            // Sessions recorded before 2026-12-09 still hold Claude's
            // `system/*` bookkeeping; it is not content (see claude/map.rs).
            if !kind.hasPrefix("system/") {
                items.append(.unknown(id: "seq\(update.seq)", kind: kind))
            }
        }
        return false
    }

    /// Review 2026-11-22: the latest check as the host kept it, when no live
    /// update has shown one yet.
    mutating func restoreAutoCheck(_ update: LiveSessionUpdate) {
        guard lastAutoCheck == nil, case let .autoCheck(turnId, state, items, note) = update.kind else { return }
        lastAutoCheck = LiveAutoCheck(turnId: turnId, state: state, items: items, note: note, seq: update.seq)
    }

    /// R1-2: the host's list; a newer live update of an item wins.
    mutating func restoreDeliveries(_ list: [LiveDelivery]) {
        for item in list where (deliveries[item.id]?.updatedMs ?? 0) <= item.updatedMs {
            deliveries[item.id] = item
        }
        syncUserEchoes()
    }
}

/// N4 D3: history and live updates do not share ids, so after a turn ends the
/// live rows give way to history only once history has grown past what it held
/// when those rows began.
public enum LiveHistoryMerge {
    /// Where history stood when the page last caught up: its answers and
    /// the person's messages.
    public struct Mark: Equatable, Sendable {
        public var assistant: Int
        public var user: Int

        public init(assistant: Int = 0, user: Int = 0) {
            self.assistant = assistant
            self.user = user
        }
    }

    public static func mark(_ history: [SessionMessage]) -> Mark {
        Mark(assistant: history.filter { $0.role == "assistant" }.count,
             user: history.filter { $0.role == "user" }.count)
    }

    /// History holds the turn that just ended: an answer past the mark.
    /// 1127e: a failed turn has no answer — its message past the mark is
    /// enough (history already shows it as 没跑成 with the error). Until
    /// then the live rows stayed, and the message and error showed twice.
    public static func historyCaughtUp(baseline: Mark, history: [SessionMessage], failed: Bool = false) -> Bool {
        let now = mark(history)
        return now.assistant > baseline.assistant || (failed && now.user > baseline.user)
    }
}

/// Bottom usage line (Q28).
public struct UsageSummary: Equatable, Sendable {
    public var contextUsed: UInt64?
    public var contextLimit: UInt64?
    public var inputTokens: UInt64?
    public var outputTokens: UInt64?
    /// The prompt-cache share of `inputTokens` (Codex `cachedInputTokens`,
    /// Claude `cache_read_input_tokens`); nil when the agent does not say.
    public var cachedInputTokens: UInt64?

    public static let highThreshold = 0.8

    public init(transcript: SessionTranscriptStats) {
        self.init(contextUsed: transcript.contextUsed, contextLimit: transcript.contextLimit,
                  inputTokens: transcript.inputTokens, outputTokens: transcript.outputTokens,
                  cachedInputTokens: transcript.cachedInputTokens)
    }

    public init(contextUsed: UInt64?, contextLimit: UInt64?, inputTokens: UInt64?, outputTokens: UInt64?,
                cachedInputTokens: UInt64? = nil) {
        self.contextUsed = contextUsed
        self.contextLimit = contextLimit
        self.inputTokens = inputTokens
        self.outputTokens = outputTokens
        self.cachedInputTokens = cachedInputTokens
    }

    /// The 统计栏's figures: the live ones while the page sees them, each
    /// part the live updates leave out taken from the transcript (an ended
    /// session, a restart). Review 2026-11-23 (1123 A2): an ACP agent's
    /// live usage carries only the context window, so taking it whole left
    /// the token count at "—" while the transcript had it. The context pair
    /// and the token counts each come from one source, so the hit rate never
    /// mixes two snapshots.
    public static func merged(live: UsageSummary?, transcript: SessionTranscriptStats?) -> UsageSummary {
        let saved = transcript.map(UsageSummary.init(transcript:))
        var out = UsageSummary(contextUsed: nil, contextLimit: nil, inputTokens: nil, outputTokens: nil)
        let contextSource = [live, saved].compactMap { $0 }.first { $0.contextUsed != nil || $0.contextLimit != nil }
        out.contextUsed = contextSource?.contextUsed
        out.contextLimit = contextSource?.contextLimit
        let tokenSource = [live, saved].compactMap { $0 }.first { $0.inputTokens != nil || $0.outputTokens != nil }
        out.inputTokens = tokenSource?.inputTokens
        out.outputTokens = tokenSource?.outputTokens
        out.cachedInputTokens = tokenSource?.cachedInputTokens
        return out
    }

    /// Input plus output, the 统计栏's headline count.
    public var totalTokens: UInt64? {
        guard inputTokens != nil || outputTokens != nil else { return nil }
        return (inputTokens ?? 0) + (outputTokens ?? 0)
    }

    /// 0…1 share of input served from the cache.
    public var cacheHitRate: Double? {
        guard let cached = cachedInputTokens, let input = inputTokens, input > 0 else { return nil }
        return min(1, Double(cached) / Double(input))
    }

    public var uncachedInputTokens: UInt64? {
        guard let input = inputTokens else { return nil }
        return input - min(input, cachedInputTokens ?? 0)
    }

    /// 0…1, nil when either side is unknown.
    public var fraction: Double? {
        guard let used = contextUsed, let limit = contextLimit, limit > 0 else { return nil }
        return min(1, Double(used) / Double(limit))
    }

    public var isHigh: Bool { (fraction ?? 0) > Self.highThreshold }
    public var isEmpty: Bool { fraction == nil && inputTokens == nil && outputTokens == nil }

    /// `上下文 42% · 输入 12.3k · 输出 1.1k`; unknown parts are omitted.
    public var text: String {
        var parts: [String] = []
        if let fraction { parts.append("上下文 \(Int((fraction * 100).rounded()))%") }
        if let inputTokens { parts.append("输入 \(Self.compact(inputTokens))") }
        if let outputTokens { parts.append("输出 \(Self.compact(outputTokens))") }
        return parts.joined(separator: " · ")
    }

    public static func compact(_ count: UInt64) -> String {
        switch count {
        case ..<1000: return "\(count)"
        case ..<1_000_000: return String(format: "%.1fk", Double(count) / 1000).replacingOccurrences(of: ".0k", with: "k")
        default: return String(format: "%.1fM", Double(count) / 1_000_000).replacingOccurrences(of: ".0M", with: "M")
        }
    }
}

/// The 会话统计 card (2026-10-28): how the model and the tools spent this
/// session's time, measured from the live updates' host timestamps. Turns and
/// steps for the whole session come from history (`SessionStatsBar`); these
/// timings start when the page first saw the session.
public struct SessionStats: Equatable, Sendable {
    public var turns = 0
    public var steps = 0
    public var modelMs: UInt64 = 0
    public var toolMs: UInt64 = 0
    public var firstTokenMsTotal: UInt64 = 0
    public var firstTokenSamples = 0
    /// Cumulative output tokens (the usage line), and where they stood on open.
    public var outputTokens: UInt64?
    public var outputBaseline: UInt64 = 0

    public private(set) var turnStartMs: UInt64?
    /// 1124: tool time finished in the running turn, its calls, and the
    /// output count when it started — for the live "这一轮" figures.
    public private(set) var turnToolMs: UInt64 = 0
    public private(set) var turnSteps = 0
    public private(set) var turnOutputBaseline: UInt64?
    private var awaitingFirstToken = false
    private var toolStarts: [String: UInt64] = [:]

    /// True when the figures cover the whole session (read from its
    /// transcript), not just since the page opened.
    public var wholeSession = false

    public init(outputBaseline: UInt64 = 0) {
        self.outputBaseline = outputBaseline
    }

    public init(transcript: SessionTranscriptStats) {
        modelMs = transcript.modelMs
        toolMs = transcript.toolMs
        firstTokenMsTotal = transcript.firstTokenMsTotal
        firstTokenSamples = transcript.firstTokenSamples
        outputTokens = transcript.outputTokens
        wholeSession = true
    }

    public var averageFirstTokenMs: UInt64? {
        firstTokenSamples > 0 ? firstTokenMsTotal / UInt64(firstTokenSamples) : nil
    }

    /// Output tokens per second of model time since the page opened.
    public var tokensPerSecond: Double? {
        guard modelMs >= 500, let output = outputTokens, output > outputBaseline else { return nil }
        return Double(output - outputBaseline) / (Double(modelMs) / 1000)
    }

    /// 1124: running tools' time so far.
    func runningToolMs(nowMs: UInt64) -> UInt64 {
        toolStarts.values.reduce(0) { $0 + (nowMs > $1 ? nowMs - $1 : 0) }
    }

    mutating func observe(_ kind: LiveUpdateKind, atMs: UInt64) {
        switch kind {
        case .turnStarted:
            turns += 1
            turnStartMs = atMs
            turnToolMs = 0
            turnSteps = 0
            turnOutputBaseline = outputTokens ?? outputBaseline
            awaitingFirstToken = true
        case .turnEnded:
            if let start = turnStartMs, atMs >= start {
                let spent = atMs - start
                modelMs += spent - min(spent, turnToolMs)
            }
            turnStartMs = nil
            turnOutputBaseline = nil
            awaitingFirstToken = false
            toolStarts.removeAll()
        case .messageChunk, .thoughtChunk:
            if awaitingFirstToken, let start = turnStartMs, atMs >= start {
                firstTokenMsTotal += atMs - start
                firstTokenSamples += 1
                awaitingFirstToken = false
            }
        case let .toolCall(id, _, _, _):
            steps += 1
            turnSteps += 1
            toolStarts[id] = atMs
        case let .toolCallUpdate(id, status, _, _):
            guard status != .running, let start = toolStarts.removeValue(forKey: id),
                  atMs >= start else { break }
            toolMs += atMs - start
            turnToolMs += atMs - start
        default:
            break
        }
    }
}


/// 1124: the turn that is running now, as the 统计栏 shows it while it runs —
/// the user wants usage, speed and steps live, not only once a turn ends.
/// From the page's own updates when it saw the turn start; when the page
/// opened part-way, the transcript's last turn (read at open) gives the start,
/// the calls so far and their time, and the updates since then add to it.
public struct RunningTurn: Equatable, Sendable {
    public var elapsedMs: UInt64
    public var modelMs: UInt64
    public var toolMs: UInt64
    public var steps: Int
    /// Output tokens this turn so far; nil when the agent reports none yet.
    public var outputTokens: UInt64?

    /// Output tokens per second of this turn's model time.
    public var tokensPerSecond: Double? {
        guard modelMs >= 1000, let output = outputTokens, output > 0 else { return nil }
        return Double(output) / (Double(modelMs) / 1000)
    }

    public static func make(live: SessionStats?, transcript: SessionTranscriptStats?, turnActive: Bool,
                            nowMs: UInt64) -> RunningTurn? {
        guard turnActive else { return nil }
        let live = live ?? SessionStats()
        var start: UInt64
        var toolMs = live.turnToolMs + live.runningToolMs(nowMs: nowMs)
        var steps = live.turnSteps
        var output: UInt64?
        if let seen = live.turnStartMs {
            start = seen
            if let now = live.outputTokens, let base = live.turnOutputBaseline, now >= base { output = now - base }
        } else if let last = transcript?.turns.last {
            start = last.startedAt
            toolMs += last.tools.reduce(0) { sum, span in
                guard let end = span.endedAt, end >= span.startedAt else { return sum }
                return sum + (end - span.startedAt)
            }
            steps += last.tools.count + last.moreTools
            let since = live.outputTokens.map { $0 >= live.outputBaseline ? $0 - live.outputBaseline : 0 }
            if last.outputTokens != nil || since != nil { output = (last.outputTokens ?? 0) + (since ?? 0) }
        } else {
            return nil
        }
        start = min(start, nowMs)
        let elapsed = nowMs - start
        return RunningTurn(elapsedMs: elapsed, modelMs: elapsed - min(elapsed, toolMs), toolMs: min(toolMs, elapsed),
                           steps: steps, outputTokens: output)
    }
}
