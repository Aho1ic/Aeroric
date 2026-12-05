import Foundation
import Observation

/// AP5: Companion connection & state machine enforcing Q3/Q8/Q10/Q11 invariants:
/// - Mac is the sole authoritative execution host; iOS never runs a local agent kernel
///   and never treats a self-hosted relay as a compute service.
/// - When Mac is offline (`.disconnected` or `.relayConnectedMacOffline`), task creation,
///   approvals, file writes, and terminal inputs are immediately refused and NEVER queued.
/// - Reconnection checks `hostEpoch` and `lastEventSeq`: an epoch change or sequence gap
///   triggers a full state snapshot resync and invalidates any stale pending approvals from
///   an earlier epoch.
/// - Device revocation wipes session credentials and requires explicit re-pairing (Q11: never
///   silently copies inaccessible Keychain items).
public enum CompanionConnectionState: Equatable, Sendable {
    case unpaired
    case disconnected(reason: String)
    /// Connected to the user's self-hosted relay, but the paired Aeroric Mac is offline.
    case relayConnectedMacOffline(relayURL: String)
    /// Authenticated E2EE session established with the online Aeroric Mac.
    case macOnline(hostEpoch: String, transportMode: TransportMode)
    case revoked(reason: String)

    public enum TransportMode: String, Equatable, Sendable {
        case directLAN
        case selfHostedRelay
    }

    public var isMacOnline: Bool {
        if case .macOnline = self { return true }
        return false
    }
}

public enum CompanionActionError: Error, Equatable, Sendable {
    case macOfflineNoQueueing(String)
    case deviceRevoked
    case staleApprovalRejected(requestId: String, approvalEpoch: String, currentEpoch: String)
    /// A2: this approval was already answered (and is waiting for the Mac's
    /// word), or is over; it cannot be answered again from here.
    case approvalNotAnswerable(requestId: String)
    case duplicateOrOutOfOrderEvent(seq: UInt64, lastSeq: UInt64)
    /// D4 (2026-11-23): a message with nothing in it, or a task this phone
    /// does not know.
    case emptyMessage
    case unknownTask(String)
}

/// D4 (2026-11-23): what became of the last message or 停止 a task page sent.
public struct CompanionTaskAction: Equatable, Sendable {
    public enum Kind: Equatable, Sendable { case message, stop }
    public enum State: Equatable, Sendable {
        case sending
        /// The Mac took it: a message is in the session's delivery queue (the
        /// conversation shows when the agent gets it); a 停止 was passed on.
        case done
        case failed(String)

        public var isFailure: Bool {
            if case .failed = self { return true }
            return false
        }
    }

    public var taskId: String
    public var commandId: String
    public var kind: Kind
    public var state: State
    /// M3 (2026-12-04): the Mac's delivery id for a message, and where that
    /// message is now (`delivery.get`, read again when the Mac says it moved).
    public var deliveryId: String?
    public var delivery: CompanionDelivery?

    public var note: String {
        switch (kind, state) {
        case (.message, .sending): "正在发给 Mac…"
        case (.message, .done): delivery?.note ?? "Mac 收下了这条消息"
        case (.stop, .sending): "正在请 Mac 停止…"
        // 1124e: the Mac answers once the stop is sent, before the turn ends.
        case (.stop, .done): "Mac 收到了停止；状态变成“已中断”才算停下"
        case let (.message, .failed(why)): "消息没送出：\(why)"
        case let (.stop, .failed(why)): "没能停止：\(why)"
        }
    }
}

/// M3 (2026-12-04): a message the phone sent, as the Mac's delivery queue
/// has it. The words match the Mac's own (`DeliveryText.landedLine`).
public struct CompanionDelivery: Equatable, Sendable {
    /// `waiting` `sending` `accepted` `delivered` `failed` `unknown` `paused` `withdrawn`.
    public var state: String
    public var reason: String?
    /// The turn it went into, once delivered and known.
    public var turnId: String?
    public var steered: Bool?
    public var turnNumber: Int?

    public init(state: String, reason: String? = nil, turnId: String? = nil, steered: Bool? = nil,
                turnNumber: Int? = nil) {
        self.state = state
        self.reason = reason
        self.turnId = turnId
        self.steered = steered
        self.turnNumber = turnNumber
    }

    /// From `delivery.get`'s answer (`{delivery: {...}}`).
    public static func decode(_ json: String) -> CompanionDelivery? {
        guard let object = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any],
              let delivery = object["delivery"] as? [String: Any],
              let state = delivery["state"] as? String else { return nil }
        let turn = delivery["turn"] as? [String: Any]
        return CompanionDelivery(state: state, reason: delivery["reason"] as? String,
                                 turnId: turn?["turnId"] as? String, steered: turn?["steered"] as? Bool,
                                 turnNumber: (turn?["number"] as? NSNumber)?.intValue)
    }

    /// Nothing more will happen to it on its own (Q-S4: an unknown one is
    /// never sent again by itself).
    public var settled: Bool {
        ["delivered", "failed", "unknown", "withdrawn"].contains(state)
    }

    public var note: String {
        switch state {
        case "waiting": "已排队：这一轮结束后发给 Agent"
        case "sending", "accepted": "已发给 Agent，等它确认收到"
        case "delivered":
            switch (steered, turnNumber) {
            case let (true?, n?): "已送达 · 插进了第 \(n) 轮"
            case (true?, nil): "已送达 · 插进了正在跑的那一轮"
            case let (false?, n?): "已送达 · 开了第 \(n) 轮"
            case (false?, nil): "已送达 · 开了新一轮"
            case (nil, _): "已送达"
            }
        case "failed": "没送达：\(reason ?? "Agent 没有收下")"
        case "unknown": "状态不明，去 Mac 上看"
        case "paused": "没发出（\(reason ?? "停止了")），去 Mac 上继续或撤回"
        case "withdrawn": "已撤回"
        default: "Mac 收下了这条消息"
        }
    }
}

public struct CompanionProject: Identifiable, Equatable, Sendable {
    public var id: String
    public var name: String
    public var path: String

    public init(id: String, name: String, path: String) {
        self.id = id
        self.name = name
        self.path = path
    }
}

public struct CompanionTask: Identifiable, Equatable, Sendable {
    public var id: String
    public var projectId: String
    public var title: String
    public var agent: String
    public var status: String
    public var permissionMode: String
    /// D4 step 6: which run of the task the Mac last said this is
    /// (`generation`); commands about it carry it so a rerun refuses them.
    public var generation: String?
    /// 1124d: when it last moved (ms), for the list's newest-first order.
    public var activityMs: Int64?

    public init(
        id: String,
        projectId: String,
        title: String,
        agent: String,
        status: String,
        permissionMode: String = "ask",
        generation: String? = nil,
        activityMs: Int64? = nil
    ) {
        self.id = id
        self.projectId = projectId
        self.title = title
        self.agent = agent
        self.status = status
        self.permissionMode = permissionMode
        self.generation = generation
        self.activityMs = activityMs
    }

    /// 1124c: the name a `tasks.list` record shows. Most tasks carry no
    /// `name`; the first line of what was asked is the title, as on the Mac.
    public static func title(of record: [String: Any], fallback: String) -> String {
        for key in ["name", "title", "prompt"] {
            let line = ((record[key] as? String) ?? "")
                .split(whereSeparator: \.isNewline)
                .lazy
                .map { $0.trimmingCharacters(in: .whitespaces) }
                .first { !$0.isEmpty }
            if let line { return line }
        }
        return fallback
    }
}

/// A2: where an answer from this phone stands. A card leaves only when the
/// Mac says the agent got the answer (or an authoritative snapshot drops it).
public enum CompanionApprovalState: Equatable, Sendable {
    case open
    /// Sent to the Mac; waiting for its word on whether the agent got it.
    case submitting(approve: Bool)
    /// The Mac could not write the answer to the agent; answer again.
    case failed(reason: String)
    /// No word came back, so whether it arrived is not known. Never resent on
    /// its own; answering again is safe (the Mac refuses a second answer).
    case unknown(reason: String)
    /// Another end (the Mac, or another device) answered first.
    case answeredElsewhere
    /// The request ended without the answer (the connection or turn ended).
    case ended(reason: String)

    public var canSubmit: Bool {
        switch self {
        case .open, .failed, .unknown: true
        case .submitting, .answeredElsewhere, .ended: false
        }
    }

    /// What the card says under the summary; nil while nothing went wrong.
    public var note: String? {
        switch self {
        case .open: nil
        case .submitting: "已发给 Mac，等它确认"
        case let .failed(reason): "没送出去：\(reason)。可以再答一次"
        case let .unknown(reason): "\(reason)。不会自动重发"
        case .answeredElsewhere: "已由另一端处理"
        case let .ended(reason): reason
        }
    }
}

/// A2: the Mac's word on an answer this phone sent.
public enum CompanionApprovalOutcome: Equatable, Sendable {
    /// The agent got the answer: the request is settled.
    case resolved
    /// The Mac could not write it to the agent; the request is still open.
    case sendFailed(reason: String)
    /// The request ended with the connection or turn, unanswered.
    case ended(reason: String)
    /// The call to the Mac got no reply in time.
    case timedOut
    /// Another end answered first (`BUSY` / `NOT_FOUND`).
    case answeredElsewhere
    /// D4: the Mac took the answer but did not see it reach the agent in
    /// time; look on the Mac.
    case unconfirmed(reason: String)

    /// D4: the Mac's reply to `task.respond`. `outcome` says what the agent
    /// got; an older Mac that only says `accepted` counts as resolved.
    public static func fromReply(_ resultJSON: String) -> CompanionApprovalOutcome? {
        guard let data = resultJSON.data(using: .utf8),
              let reply = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return nil }
        let reason = (reply["reason"] as? String) ?? ""
        switch reply["outcome"] as? String {
        case "resolved": return .resolved
        case "sendFailed": return .sendFailed(reason: reason.isEmpty ? "Mac 没能把回答写给 Agent" : reason)
        case "ended": return .ended(reason: reason.isEmpty ? "这次请求已经结束" : reason)
        case "answeredElsewhere": return .answeredElsewhere
        case "unconfirmed": return .unconfirmed(reason: reason.isEmpty ? "Mac 还没确认送到 Agent，回到 Mac 上看" : reason)
        case nil: return (reply["accepted"] as? Bool) == true ? .resolved : nil
        default: return nil
        }
    }
}

public struct CompanionApproval: Identifiable, Equatable, Sendable {
    public var id: String { requestId }
    public var requestId: String
    public var taskId: String
    public var summary: String
    public var hostEpoch: String
    public var state: CompanionApprovalState
    /// 浏览器操作 v1（2026-12-04）：付款类只能在 Mac 上批准，手机上只显示。
    public var macOnly: Bool

    public init(requestId: String, taskId: String, summary: String, hostEpoch: String,
                state: CompanionApprovalState = .open, macOnly: Bool = false) {
        self.requestId = requestId
        self.taskId = taskId
        self.summary = summary
        self.hostEpoch = hostEpoch
        self.state = state
        self.macOnly = macOnly
    }
}

/// D4 (2026-11-21): a command on its way to the Mac. Its `commandId` is
/// made once, here, and kept when it is sent again (after a reconnect to the
/// same host start), so the Mac runs it once; `hostEpoch` is the host start
/// it was decided on, so a restarted Mac refuses it instead of running it.
public struct CompanionCommand: Identifiable, Equatable, Sendable {
    public var id: String { commandId }
    public let commandId: String
    public let method: String
    public let params: [String: String]
    public let hostEpoch: String

    public init(commandId: String = UUID().uuidString, method: String, params: [String: String], hostEpoch: String) {
        self.commandId = commandId
        self.method = method
        self.params = params
        self.hostEpoch = hostEpoch
    }

    /// What goes on the wire: the params with the identity.
    public var wireParams: [String: Any] {
        var out: [String: Any] = params
        out["commandId"] = commandId
        out["hostEpoch"] = hostEpoch
        return out
    }
}

/// D4: the prefix of the Mac's refusal of a command based on an earlier start.
public let staleHostEpochPrefix = "STALE_HOST_EPOCH"
/// D4 step 6: the prefix of the Mac's refusal of a command based on an
/// earlier run of its task.
public let staleTaskGenerationPrefix = "STALE_TASK_GENERATION"

/// Phase 9 session/task control operations exposed on iOS companion per Q8.
///
/// Literals match the host's `session.*` capability names 1:1 (see
/// `aeroric_core::adapters::SessionCapability::method`), and `share` joined the
/// set with AP7. The host is the authority: an operation this device can name is
/// still refused unless the adapter advertised it.
public enum CompanionSessionControl: String, CaseIterable, Equatable, Sendable {
    case plan = "session.plan"
    case compact = "session.compact"
    case fork = "session.fork"
    case revert = "session.revert"
    case share = "session.share"

    /// The `capability` value the host parses (`plan`, `compact`, ...).
    public var capabilityName: String {
        String(rawValue.dropFirst("session.".count))
    }
}

/// What the host said this adapter can actually do. Mirrors the probed
/// `AgentCapabilities`; nothing here is guessed from the UI's own state.
public struct CompanionAdapterCapabilities: Equatable, Sendable {
    public var adapter: String
    public var version: String?
    public var plan: Bool
    public var compact: Bool
    public var fork: Bool
    public var revert: Bool
    public var share: Bool

    public init(
        adapter: String,
        version: String? = nil,
        plan: Bool = false,
        compact: Bool = false,
        fork: Bool = false,
        revert: Bool = false,
        share: Bool = false
    ) {
        self.adapter = adapter
        self.version = version
        self.plan = plan
        self.compact = compact
        self.fork = fork
        self.revert = revert
        self.share = share
    }

    /// Unknown adapter state: nothing advertised, so nothing is offered.
    public static let none = CompanionAdapterCapabilities(adapter: "unknown")

    public func advertises(_ control: CompanionSessionControl) -> Bool {
        switch control {
        case .plan: return plan
        case .compact: return compact
        case .fork: return fork
        case .revert: return revert
        case .share: return share
        }
    }

    /// Which controls the UI may show. The host is still the enforcement point.
    public var offeredControls: [CompanionSessionControl] {
        CompanionSessionControl.allCases.filter(advertises)
    }
}

/// Why a control request was not sent. Every case is a *client-side* refusal with
/// a reason; the host refuses the rest.
public enum CompanionControlRefusal: String, Equatable, Error, Sendable {
    /// Not paired / Mac offline.
    case macOffline = "mac-offline"
    /// The adapter does not advertise this control.
    case notAdvertised = "not-advertised"
    /// A workspace revert needs a confirmed preview first.
    case previewRequired = "preview-required"
    /// A public share needs an explicit endpoint and confirmation.
    case confirmationRequired = "confirmation-required"
}

/// A session control request from the companion. Serialised into the host's
/// `session.control` params; the payload participates in share redaction.
public struct CompanionControlRequest: Equatable, Sendable {
    public var control: CompanionSessionControl
    public var taskID: String
    public var planEnabled: Bool?
    public var workspacePaths: [String]
    public var previewConfirmed: Bool
    public var shareIsPublic: Bool
    public var shareEndpoint: String?
    public var confirmed: Bool
    /// Session/cwd fields that participate in share redaction. Kept as plain
    /// strings so the request stays `Sendable`; the host scrubs credential-shaped
    /// keys and home-directory components out of whatever it exports.
    public var payload: [String: String]?

    public init(
        control: CompanionSessionControl,
        taskID: String,
        planEnabled: Bool? = nil,
        workspacePaths: [String] = [],
        previewConfirmed: Bool = false,
        shareIsPublic: Bool = false,
        shareEndpoint: String? = nil,
        confirmed: Bool = false,
        payload: [String: String]? = nil
    ) {
        self.control = control
        self.taskID = taskID
        self.planEnabled = planEnabled
        self.workspacePaths = workspacePaths
        self.previewConfirmed = previewConfirmed
        self.shareIsPublic = shareIsPublic
        self.shareEndpoint = shareEndpoint
        self.confirmed = confirmed
        self.payload = payload
    }

    /// The JSON body for `session.control`. Empty/false options stay off the wire
    /// so the host sees exactly what the user asked for.
    public var frame: [String: Any] {
        var json: [String: Any] = [
            "capability": control.capabilityName,
            "sessionId": taskID,
        ]
        if let planEnabled { json["planEnabled"] = planEnabled }
        if control == .revert, !workspacePaths.isEmpty {
            json["revertTarget"] = ["target": "workspace", "affectedPaths": workspacePaths]
        } else if control == .revert {
            json["revertTarget"] = ["target": "session"]
        }
        if previewConfirmed { json["previewConfirmed"] = true }
        if control == .share {
            if shareIsPublic, let endpoint = shareEndpoint {
                json["shareDestination"] = ["target": "public", "endpoint": endpoint]
            } else {
                json["shareDestination"] = ["target": "local", "path": ""]
            }
        }
        if confirmed { json["confirmed"] = true }
        if let payload { json["payload"] = payload }
        return json
    }

    /// Client-side gate. Mirrors the host's rules so the UI can explain the
    /// refusal up front; whatever passes here is still checked server-side.
    public func refusal(advertised: CompanionAdapterCapabilities) -> CompanionControlRefusal? {
        guard advertised.advertises(control) else { return .notAdvertised }
        switch control {
        case .revert where !workspacePaths.isEmpty && !previewConfirmed:
            return .previewRequired
        case .share where shareIsPublic && (!confirmed || shareEndpoint?.isEmpty ?? true):
            return .confirmationRequired
        default:
            return nil
        }
    }
}

/// What the host accepted. `shareRedacted` lists the paths the host scrubbed, so
/// the UI can show what will *not* leave the device.
public struct CompanionControlOutcome: Equatable, Sendable {
    public var capability: String
    public var method: String
    public var planEnabled: Bool?
    public var shareRedacted: [String]

    public init(
        capability: String,
        method: String,
        planEnabled: Bool? = nil,
        shareRedacted: [String] = []
    ) {
        self.capability = capability
        self.method = method
        self.planEnabled = planEnabled
        self.shareRedacted = shareRedacted
    }
}

@MainActor
@Observable
public final class CompanionStore {
    public private(set) var connectionState: CompanionConnectionState = .unpaired
    public private(set) var pairedHostName: String?
    /// The host's own id for this device, learned at pairing time. Push
    /// registration is addressed by it, so the Mac and the sender agree on
    /// which device a token belongs to.
    public private(set) var pairedDeviceID: String?
    public private(set) var pairedStaticPubB64: String?
    public private(set) var selfHostedRelayURL: String?
    public private(set) var currentEpoch: String?
    public private(set) var lastEventSeq: UInt64 = 0
    public private(set) var snapshotResyncCount: Int = 0
    /// AP6: set by a push hint, cleared by an authoritative snapshot. The UI
    /// uses it to show "re-checking with your Mac" instead of trusting the
    /// notification's own claim about state.
    public private(set) var resyncNeeded: Bool = false
    /// The most recent notification kind, for a non-authoritative badge only.
    public private(set) var lastPushKind: PushAlert.Kind?

    public private(set) var projects: [CompanionProject] = []
    public var selectedProjectId: String?
    public private(set) var tasks: [CompanionTask] = []
    public var selectedTaskId: String?
    /// D4 (2026-11-23): the session of the task the user opened.
    public private(set) var transcript: CompanionTranscriptState = .closed
    /// Told when the open task's session should be read (opened, or the Mac's
    /// state changed); the connector reads `session.messages`.
    public var onTranscriptWanted: (@MainActor () -> Void)?
    public private(set) var pendingApprovals: [CompanionApproval] = []
    public private(set) var terminalBuffer: String = ""
    /// D4 (2026-11-23): the 文件与 Git page's project, when it is open.
    public private(set) var browse: CompanionBrowse?
    /// Told what the 文件与 Git page needs read; the connector sends it and
    /// answers with `applyRead` / `readFailed`.
    public var onRead: (@MainActor (CompanionRead) -> Void)?
    /// D4 (2026-11-23): the last message or 停止 sent from each task page.
    public private(set) var taskActions: [String: CompanionTaskAction] = [:]
    /// M4 (2026-12-04): 有事要你决定 as the Mac last listed it (approvals
    /// included; they also keep `pendingApprovals`), why it could not be
    /// read, what became of each decision sent from here (by item id), and
    /// the deliverable being read for Quick Look.
    public internal(set) var attention: [CompanionAttentionItem] = []
    public internal(set) var attentionError: String?
    public internal(set) var attentionActions: [String: CompanionDecisionAction] = [:]
    public internal(set) var artifactPreview: CompanionArtifactPreview?
    /// D4 (2026-11-23): the open task's 改动.
    public private(set) var taskChanges: CompanionTaskChanges?
    public private(set) var sentFramesLog: [String] = []
    /// D4: commands sent and not answered yet, oldest first. After a
    /// reconnect to the same host start they are sent again as they are
    /// (same `commandId`); a new host start drops them.
    public private(set) var outbox: [CompanionCommand] = []
    /// D4 step 5: told when a command goes into the outbox; the connector
    /// sends it (`CompanionLink.flush`). The store itself never touches the
    /// network.
    public var onCommandIssued: (@MainActor () -> Void)?
    /// D4: commands dropped because the Mac restarted before answering — the
    /// user decides again from the fresh state.
    public private(set) var droppedCommands: [CompanionCommand] = []

    /// AP7: what the paired Mac's adapter actually advertises. Unknown until the
    /// host says so, and `none` is the honest default — an offline or unprobed
    /// adapter offers no controls.
    public private(set) var adapterCapabilities: CompanionAdapterCapabilities = .none
    /// Host-accepted control outcomes, newest last (evidence for the Q8 surface).
    public private(set) var controlOutcomes: [CompanionControlOutcome] = []

    public init() {}

    // MARK: - Pairing, Re-pairing (Q11), and Revocation

    public func pairWithMac(
        hostName: String,
        staticPubB64: String,
        initialEpoch: String,
        mode: CompanionConnectionState.TransportMode,
        relayURL: String? = nil,
        deviceID: String? = nil
    ) throws {
        guard let decoded = Base64UrlCodec.decode(staticPubB64), decoded.count == 32 else {
            throw E2eeError.invalidServerPublicKey
        }
        self.pairedHostName = hostName
        self.pairedDeviceID = deviceID
        self.pairedStaticPubB64 = staticPubB64
        self.selfHostedRelayURL = relayURL
        self.currentEpoch = initialEpoch
        self.lastEventSeq = 0
        self.connectionState = .macOnline(hostEpoch: initialEpoch, transportMode: mode)
    }

    /// D4 step 5: a pairing saved on this phone (or just made), not
    /// connected yet. The host start is unknown until the Mac says (`hello`),
    /// so nothing is shown as online and nothing can be sent.
    public func restorePairing(hostName: String, staticPubB64: String, deviceID: String, relayURL: String? = nil) {
        pairedHostName = hostName
        pairedDeviceID = deviceID
        pairedStaticPubB64 = staticPubB64
        selfHostedRelayURL = relayURL
        currentEpoch = nil
        lastEventSeq = 0
        connectionState = .disconnected(reason: "正在连接 Mac")
    }

    /// D4 step 5: the user forgot this Mac. Everything it showed goes, as on
    /// revocation, and the phone is unpaired rather than revoked.
    public func unpair() {
        handleDeviceRevoked(reason: "")
        pairedHostName = nil
        selfHostedRelayURL = nil
        connectionState = .unpaired
    }

    public func markMacOffline(relayStillConnected: Bool, reason: String = "Mac host disconnected") {
        if relayStillConnected, let relay = selfHostedRelayURL {
            connectionState = .relayConnectedMacOffline(relayURL: relay)
        } else {
            connectionState = .disconnected(reason: reason)
        }
    }

    /// Reconnects to the Mac host. If the epoch changed or event sequence gapped,
    /// triggers a snapshot resync and purges stale approvals from the old epoch.
    public func handleReconnect(
        newEpoch: String,
        latestHostSeq: UInt64,
        mode: CompanionConnectionState.TransportMode,
        snapshotTasks: [CompanionTask],
        snapshotApprovals: [CompanionApproval]
    ) {
        let epochChanged = (currentEpoch != nil && currentEpoch != newEpoch)
        let seqGapped = latestHostSeq > lastEventSeq + 1
        // D4: commands decided on the previous host start are not resent —
        // the Mac would refuse them; the user sees the new state first.
        if epochChanged {
            droppedCommands.append(contentsOf: outbox)
            for command in outbox {
                settleTaskAction(command.commandId,
                                 .failed("Mac 重启了，没有送出；看过最新状态再发"))
            }
            outbox.removeAll()
        }
        currentEpoch = newEpoch
        lastEventSeq = latestHostSeq
        connectionState = .macOnline(hostEpoch: newEpoch, transportMode: mode)

        // A snapshot is **always** authoritative: it is what the host says is
        // true right now, so it replaces local state even when the epoch and
        // sequence look unchanged. The old version only applied it when it
        // detected an epoch change or a gap, which meant a reconnect that
        // arrived without a visible discontinuity kept whatever approvals were
        // already in memory — including ones the host had since resolved.
        snapshotResyncCount += 1
        tasks = snapshotTasks
        // Purge any approval that does not belong to `newEpoch`.
        pendingApprovals = snapshotApprovals.filter { $0.hostEpoch == newEpoch }
        resyncNeeded = false
        lastPushKind = nil
        refreshTranscriptAfterSnapshot()
        refreshBrowse()
        refreshDeliveries()
        // M4: what waits on the user, as the Mac now says.
        onRead?(.attention)
    }

    /// M3: the Mac said something moved: read again each message still on
    /// its way (one read per message; a settled one is left as it is).
    private func refreshDeliveries() {
        for action in taskActions.values {
            guard action.kind == .message, action.state == .done, let id = action.deliveryId,
                  action.delivery?.settled != true else { continue }
            let projectId = tasks.first(where: { $0.id == action.taskId })?.projectId ?? ""
            onRead?(.delivery(projectId: projectId, taskId: action.taskId, id: id))
        }
    }

    // MARK: - The open task's session (D4, 2026-11-23)

    /// The user opened a task: read its session.
    public func openTask(_ taskId: String) {
        selectedTaskId = taskId
        if case let .shown(current, _) = transcript, current.taskId == taskId {
            transcript = .shown(current, refreshing: true)
        } else {
            transcript = .loading(taskId: taskId)
        }
        onTranscriptWanted?()
        if let task = tasks.first(where: { $0.id == taskId }) {
            if taskChanges?.taskId != taskId {
                taskChanges = CompanionTaskChanges(taskId: taskId, projectId: task.projectId)
            }
            for read in taskChanges?.reads ?? [] { onRead?(read) }
        }
    }

    /// The task page's diff of one change, read in the task's tree.
    public func openTaskDiff(_ change: CompanionGitChange) {
        guard var current = taskChanges else { return }
        current.document = CompanionDocument(kind: .diff(staged: change.staged), path: change.path)
        taskChanges = current
        if let read = current.reads.last { onRead?(read) }
    }

    public func closeTaskDiff() {
        taskChanges?.document = nil
    }

    /// The user left the task page.
    public func closeTask(_ taskId: String) {
        if taskChanges?.taskId == taskId { taskChanges = nil }
        guard transcript.taskId == taskId else { return }
        transcript = .closed
    }

    /// What the Mac answered for `taskId`; ignored when the user has since
    /// left that task.
    public func applyTranscript(taskId: String, answer: String) {
        guard transcript.taskId == taskId else { return }
        transcript = .reading(taskId: taskId, answer: answer)
    }

    /// The read got no answer. A session already shown stays, so a dropped
    /// connection does not blank the page.
    public func transcriptFailed(taskId: String, message: String) {
        guard transcript.taskId == taskId else { return }
        if case let .shown(current, _) = transcript {
            transcript = .shown(current, refreshing: false)
        } else {
            transcript = .failed(taskId: taskId, message: message)
        }
    }

    /// A snapshot changed what the Mac says: read the open task's session
    /// again, or say the task is gone.
    private func refreshTranscriptAfterSnapshot() {
        guard let taskId = transcript.taskId else { return }
        guard tasks.contains(where: { $0.id == taskId }) else {
            transcript = .unavailable(taskId: taskId, reason: "这个任务在 Mac 上已经没有了")
            taskChanges = nil
            return
        }
        openTask(taskId)
    }

    /// D4 step 4: the project list from the Mac's snapshot (`projects.list`).
    /// A selected project the Mac no longer has is cleared.
    public func applySnapshotProjects(_ snapshot: [CompanionProject]) {
        projects = snapshot
        if let selected = selectedProjectId, !snapshot.contains(where: { $0.id == selected }) {
            selectedProjectId = nil
        }
    }

    public func handleDeviceRevoked(reason: String = "Device access revoked by Mac host") {
        connectionState = .revoked(reason: reason)
        pairedStaticPubB64 = nil
        pairedDeviceID = nil
        currentEpoch = nil
        pendingApprovals.removeAll()
        outbox.removeAll()
        droppedCommands.removeAll()
        terminalBuffer = ""
        // A revoked device must not keep hint state from the previous epoch.
        resyncNeeded = false
        lastPushKind = nil
        lastEventSeq = 0
        // B4-4 (2026-11-18): nor anything it was shown — project and task
        // names, messages, file and git listings — nor what the Mac offered.
        projects = []
        tasks = []
        selectedProjectId = nil
        selectedTaskId = nil
        transcript = .closed
        browse = nil
        taskChanges = nil
        taskActions = [:]
        attention = []
        attentionError = nil
        attentionActions = [:]
        artifactPreview = nil
        adapterCapabilities = .none
        controlOutcomes = []
    }

    // MARK: - Push Hints (AP6: a notification is never an authorization)

    /// Record that a notification told us "something changed".
    ///
    /// This is the **only** entry point for push data, and it deliberately has
    /// no path to `pendingApprovals`: a notification must never become an
    /// approval, a task mutation or a terminal input (Q7; MIGRATION_PLAN §D
    /// AP6 "已在途通知也不能授权操作"). Its whole effect is to set
    /// `resyncNeeded`, which the next E2EE snapshot satisfies authoritatively.
    ///
    /// Duplicate and out-of-order notifications are dropped here rather than
    /// counted, because APNs is explicitly best-effort and reorders: a repeated
    /// `eventSeq` carries no new information.
    public func ingestPushHint(_ alert: PushAlert) throws {
        _ = try requireEpoch()
        guard alert.eventSeq > lastEventSeq else {
            throw CompanionActionError.duplicateOrOutOfOrderEvent(seq: alert.eventSeq, lastSeq: lastEventSeq)
        }
        if alert.eventSeq > lastEventSeq + 1 {
            // A gap in the notification stream is expected (APNs drops and
            // reorders), so it is not an error — but it does mean we must not
            // assume our view is current.
            resyncNeeded = true
        }
        lastEventSeq = alert.eventSeq
        lastPushKind = alert.kind
        resyncNeeded = true
    }

    /// Called once an authoritative snapshot has been applied, clearing the
    /// "re-check with the Mac" flag raised by a push hint.
    public func markResynced() {
        resyncNeeded = false
    }

    // MARK: - APNs token registration (upload over the authenticated channel)

    /// Injected by the app: performs the `push.register` RPC over the already
    /// authenticated E2EE session. `CompanionStore` owns *when* it may run; the
    /// app owns *how* it reaches the Mac.
    public var pushRegistrationUpload: (@Sendable (String, String, String) async throws -> String)?

    /// Register this device's APNs token with the paired Mac.
    ///
    /// Refuses while the Mac is offline rather than queueing: a token bound
    /// against a stale epoch would push notifications for work this device may
    /// no longer be authorized to see (Q3/Q7). A refused registration is
    /// retried on the next activation, when the channel is live again.
    public func registerPushToken(_ token: Data) async throws -> PushRegistrationOutcome {
        _ = try requireEpoch()
        guard let deviceID = pairedDeviceID else {
            throw PushBridgeError.notPaired
        }
        guard let upload = pushRegistrationUpload else {
            throw PushBridgeError.registrationRefused(
                "no push registration transport is wired"
            )
        }
        let client = PushRegistrationClient(upload: upload)
        return try await client.register(deviceToken: token, deviceId: deviceID, platform: "ios")
    }

    /// Stop pushing to this device (user disabled notifications, or the Mac is
    /// about to revoke it).
    public func unregisterPushToken() async throws -> PushRegistrationOutcome {
        guard let deviceID = pairedDeviceID else {
            throw PushBridgeError.notPaired
        }
        guard let upload = pushRegistrationUpload else {
            throw PushBridgeError.registrationRefused(
                "no push registration transport is wired"
            )
        }
        let client = PushRegistrationClient(upload: upload)
        return try await client.unregister(deviceId: deviceID, platform: "ios")
    }

    // MARK: - Authoritative Mac Actions (Never Queue Offline, Never Execute Stale Approvals)

    func requireMacOnline() throws -> String {
        return try requireEpoch()
    }

    /// The one place that decides an epoch is acceptable. Revocation is checked
    /// **before** the online check: a revoked device still has a stale epoch
    /// recorded, so answering "offline" would hide the real reason.
    private func requireEpoch() throws -> String {
        if case .revoked = connectionState {
            throw CompanionActionError.deviceRevoked
        }
        guard case let .macOnline(epoch, _) = connectionState else {
            throw CompanionActionError.macOfflineNoQueueing(
                "Aeroric Mac is offline; iOS companion does not queue approvals, terminal input, or task mutations"
            )
        }
        currentEpoch = epoch
        return epoch
    }

    // MARK: - D4: commands with an identity

    /// A command for the Mac, on the current host start, into the outbox.
    @discardableResult
    private func issue(_ method: String, _ params: [String: String], epoch: String) -> CompanionCommand {
        let command = CompanionCommand(method: method, params: params, hostEpoch: epoch)
        outbox.append(command)
        onCommandIssued?()
        return command
    }

    /// After a reconnect to the same host start: what to send again, with the
    /// same ids (the Mac answers a repeat with its first result).
    public func commandsToResend() throws -> [CompanionCommand] {
        let epoch = try requireMacOnline()
        return outbox.filter { $0.hostEpoch == epoch }
    }

    /// The Mac answered `commandId`. A refusal for being based on an earlier
    /// host start means our view is old: resync before deciding again.
    public func applyCommandReply(commandId: String, failure: String? = nil, resultJSON: String? = nil) {
        guard let index = outbox.firstIndex(where: { $0.commandId == commandId }) else { return }
        let command = outbox.remove(at: index)
        settleTaskAction(commandId, failure.map { .failed($0) } ?? .done)
        // M3: a message the Mac queued: follow it.
        if failure == nil, command.method == "task.input", let resultJSON,
           let object = (try? JSONSerialization.jsonObject(with: Data(resultJSON.utf8))) as? [String: Any],
           let deliveryId = object["deliveryId"] as? String,
           let taskId = command.params["taskId"], taskActions[taskId]?.commandId == commandId {
            taskActions[taskId]?.deliveryId = deliveryId
            onRead?(.delivery(projectId: command.params["projectId"] ?? "", taskId: taskId, id: deliveryId))
        }
        if let failure, failure.hasPrefix(staleHostEpochPrefix) || failure.hasPrefix(staleTaskGenerationPrefix) {
            resyncNeeded = true
        }
    }

    /// D4: an event from the Mac with its sequence number. A repeat is
    /// ignored; a gap means something was missed, so nothing shown can be
    /// trusted until the next snapshot (`resyncNeeded`).
    public func ingestHostEvent(seq: UInt64) {
        guard seq > lastEventSeq else { return }
        if seq > lastEventSeq + 1 { resyncNeeded = true }
        lastEventSeq = seq
    }

    /// D4: the Mac's event buffer overflowed past our watermark (`events.since`
    /// answered `reset`): everything is re-fetched.
    public func ingestEventsReset() {
        resyncNeeded = true
    }

    public func submitApproval(requestId: String, approve: Bool) throws {
        let activeEpoch = try requireMacOnline()
        guard let index = pendingApprovals.firstIndex(where: { $0.requestId == requestId }) else {
            throw CompanionActionError.staleApprovalRejected(
                requestId: requestId,
                approvalEpoch: "missing",
                currentEpoch: activeEpoch
            )
        }
        let approval = pendingApprovals[index]
        guard approval.hostEpoch == activeEpoch else {
            pendingApprovals.remove(at: index)
            throw CompanionActionError.staleApprovalRejected(
                requestId: requestId,
                approvalEpoch: approval.hostEpoch,
                currentEpoch: activeEpoch
            )
        }
        // A2: the card stays until the Mac says the agent got the answer.
        guard approval.state.canSubmit else {
            throw CompanionActionError.approvalNotAnswerable(requestId: requestId)
        }
        pendingApprovals[index].state = .submitting(approve: approve)
        let action = approve ? "approve" : "deny"
        var params = ["taskId": approval.taskId, "requestId": requestId, "action": action]
        // D4 step 6: the run this answer was decided on.
        if let task = tasks.first(where: { $0.id == approval.taskId }) {
            params["projectId"] = task.projectId
            if let generation = task.generation { params["basedOnGeneration"] = generation }
        }
        issue("task.respond", params, epoch: activeEpoch)
        sentFramesLog.append("task.respond:\(approval.taskId):\(requestId):\(action)")
    }

    /// D4: the Mac replied to this phone's answer: the command is answered,
    /// and the card follows what the agent got.
    public func applyApprovalReply(requestId: String, resultJSON: String) {
        if let command = outbox.first(where: { $0.method == "task.respond" && $0.params["requestId"] == requestId }) {
            applyCommandReply(commandId: command.commandId)
        }
        if let outcome = CompanionApprovalOutcome.fromReply(resultJSON) {
            applyApprovalOutcome(requestId: requestId, outcome)
        }
    }

    /// A2: the Mac's word on an answer. Only `resolved` removes the card.
    public func applyApprovalOutcome(requestId: String, _ outcome: CompanionApprovalOutcome) {
        guard let index = pendingApprovals.firstIndex(where: { $0.requestId == requestId }) else { return }
        switch outcome {
        case .resolved:
            pendingApprovals.remove(at: index)
        case let .sendFailed(reason):
            pendingApprovals[index].state = .failed(reason: reason)
        case let .ended(reason):
            pendingApprovals[index].state = .ended(reason: reason)
        case .timedOut:
            pendingApprovals[index].state = .unknown(reason: "没等到 Mac 的回复，不知道送到没有")
        case let .unconfirmed(reason):
            pendingApprovals[index].state = .unknown(reason: reason)
        case .answeredElsewhere:
            pendingApprovals[index].state = .answeredElsewhere
        }
    }

    public func sendTerminalInput(streamId: UInt32, text: String) throws -> TerminalFrame {
        _ = try requireMacOnline()
        let frame = TerminalFrame(
            opcode: .input,
            streamId: streamId,
            seq: UInt64(sentFramesLog.count + 1),
            payload: Data(text.utf8)
        )
        sentFramesLog.append("terminal.input:\(text)")
        return frame
    }

    public func ingestTerminalFrame(_ frame: TerminalFrame) {
        switch frame.opcode {
        case .snapshotStart:
            terminalBuffer = ""
        case .snapshotChunk, .output:
            terminalBuffer.append(String(decoding: frame.payload, as: UTF8.self))
        default:
            break
        }
    }

    public func createTask(projectId: String, agent: String, prompt: String, permissionMode: String = "ask") throws -> CompanionTask {
        let epoch = try requireMacOnline()
        let task = CompanionTask(
            id: "task-\(tasks.count + 1)",
            projectId: projectId,
            title: prompt,
            agent: agent,
            status: "running",
            permissionMode: permissionMode
        )
        tasks.append(task)
        issue("task.create", ["projectId": projectId, "agent": agent, "prompt": prompt, "permissionMode": permissionMode],
              epoch: epoch)
        sentFramesLog.append("task.create:\(projectId):\(agent):\(prompt)")
        return task
    }

    /// D4 (2026-11-23): send a message to a task. A structured session takes
    /// it the way the app's input box does (delivery queue, receipts); a
    /// terminal gets it typed.
    public func sendMessage(taskId: String, text: String) throws {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { throw CompanionActionError.emptyMessage }
        let epoch = try requireMacOnline()
        guard let task = tasks.first(where: { $0.id == taskId }) else { throw CompanionActionError.unknownTask(taskId) }
        let command = issue("task.input", ["projectId": task.projectId, "taskId": taskId, "text": trimmed], epoch: epoch)
        taskActions[taskId] = CompanionTaskAction(taskId: taskId, commandId: command.commandId, kind: .message,
                                                  state: .sending)
    }

    /// D4 (2026-11-23): stop the task's current turn (the task stays).
    public func stopTask(taskId: String) throws {
        let epoch = try requireMacOnline()
        guard let task = tasks.first(where: { $0.id == taskId }) else { throw CompanionActionError.unknownTask(taskId) }
        let command = issue("task.interrupt", ["projectId": task.projectId, "taskId": taskId], epoch: epoch)
        taskActions[taskId] = CompanionTaskAction(taskId: taskId, commandId: command.commandId, kind: .stop,
                                                  state: .sending)
    }

    /// M4: a decision for the Mac, into the outbox like any command.
    func issueDecision(_ method: String, _ params: [String: String], epoch: String) -> CompanionCommand {
        issue(method, params, epoch: epoch)
    }

    private func settleTaskAction(_ commandId: String, _ state: CompanionTaskAction.State) {
        // M4: a decision sent from 有事要你决定; once done, read the list again.
        if let key = attentionActions.first(where: { $0.value.commandId == commandId })?.key {
            attentionActions[key]?.state = state
            if state == .done { onRead?(.attention) }
        }
        guard let entry = taskActions.first(where: { $0.value.commandId == commandId }) else { return }
        taskActions[entry.key]?.state = state
    }

    /// AP7: record the probe result the host reported. Only what came back is
    /// offered — a control the adapter does not implement is refused here and
    /// would be refused by the host too.
    public func updateAdapterCapabilities(_ capabilities: CompanionAdapterCapabilities) {
        adapterCapabilities = capabilities
    }

    /// AP7: send a session control. Refusals happen before anything goes on the
    /// wire, and they carry a reason the UI can show.
    ///
    /// The host is the authority on every one of these rules; this method only
    /// avoids sending a request that is known in advance to fail.
    @discardableResult
    public func triggerSessionControl(
        _ request: CompanionControlRequest
    ) throws -> CompanionControlOutcome {
        _ = try requireMacOnline()
        if let refusal = request.refusal(advertised: adapterCapabilities) {
            throw refusal
        }
        let outcome = CompanionControlOutcome(
            capability: request.control.capabilityName,
            method: request.control.rawValue,
            planEnabled: request.control == .plan ? request.planEnabled : nil,
            // The host scrubs on export; an empty list here means no field needed
            // scrubbing, not that nothing was exported.
            shareRedacted: []
        )
        controlOutcomes.append(outcome)
        sentFramesLog.append("\(request.control.rawValue):\(request.taskID)")
        return outcome
    }

    /// Convenience for the plain controls that take no options.
    @discardableResult
    public func triggerSessionControl(
        _ control: CompanionSessionControl,
        taskId: String
    ) throws -> CompanionControlOutcome {
        try triggerSessionControl(CompanionControlRequest(control: control, taskID: taskId))
    }

    // MARK: - 文件与 Git (D4, 2026-11-23; read only)

    /// The page opened, or the user picked another project.
    public func openBrowse(projectId: String) {
        if browse?.projectId == projectId { return refreshBrowse() }
        browse = CompanionBrowse(projectId: projectId)
        refreshBrowse()
    }

    /// The user left the page.
    public func closeBrowse() {
        browse = nil
    }

    public func openFolder(_ path: String) {
        guard var current = browse else { return }
        current.folders.append(path)
        current.entries = .loading
        browse = current
        onRead?(.files(projectId: current.projectId, directory: path))
    }

    public func leaveFolder() {
        guard var current = browse, !current.folders.isEmpty else { return }
        current.folders.removeLast()
        current.entries = .loading
        browse = current
        onRead?(.files(projectId: current.projectId, directory: current.directory))
    }

    public func openDiff(_ change: CompanionGitChange) {
        open(CompanionDocument(kind: .diff(staged: change.staged), path: change.path))
    }

    public func openFile(_ entry: CompanionFileEntry) {
        guard !entry.isDirectory else { return openFolder(entry.path) }
        open(CompanionDocument(kind: .file, path: entry.path))
    }

    private func open(_ document: CompanionDocument) {
        guard var current = browse else { return }
        current.document = document
        browse = current
        if let read = current.reads.last { onRead?(read) }
    }

    public func closeDocument() {
        browse?.document = nil
    }

    /// What the Mac answered for `read`; ignored unless the page still shows
    /// what it was read for.
    public func applyRead(_ read: CompanionRead, answer: String) {
        switch read {
        case .attention:
            applyAttention(answer)
            return
        case .artifact:
            applyArtifactSlice(read, answer: answer)
            return
        default:
            break
        }
        if case let .delivery(_, taskId, id) = read {
            if taskActions[taskId]?.deliveryId == id, let delivery = CompanionDelivery.decode(answer) {
                taskActions[taskId]?.delivery = delivery
            }
            return
        }
        if applyTaskRead(read, answer: answer) { return }
        guard var current = browse else { return }
        switch read {
        case let .changes(projectId, nil) where projectId == current.projectId:
            current.changes = CompanionBrowse.changes(answer)
        case let .files(projectId, directory) where projectId == current.projectId && directory == current.directory:
            current.entries = CompanionBrowse.entries(answer)
        case let .diff(projectId, path, staged, nil)
            where projectId == current.projectId && current.document?.path == path
            && current.document?.kind == .diff(staged: staged):
            current.document?.content = CompanionBrowse.text(answer, key: "diff")
        case let .file(projectId, path)
            where projectId == current.projectId && current.document?.path == path && current.document?.kind == .file:
            current.document?.content = CompanionBrowse.text(answer, key: "content")
        default:
            return
        }
        browse = current
    }

    /// A task read (`taskId` given): the task page's, if it is still open.
    private func applyTaskRead(_ read: CompanionRead, answer: String) -> Bool {
        switch read {
        case let .changes(_, taskId?):
            guard var current = taskChanges, current.taskId == taskId else { return true }
            current.changes = CompanionBrowse.changes(answer)
            current.scope = CompanionBrowse.scope(answer) ?? current.scope
            taskChanges = current
            return true
        case let .diff(_, path, staged, taskId?):
            guard var current = taskChanges, current.taskId == taskId, current.document?.path == path,
                  current.document?.kind == .diff(staged: staged) else { return true }
            current.document?.content = CompanionBrowse.text(answer, key: "diff")
            taskChanges = current
            return true
        default:
            return false
        }
    }

    /// A read got no answer. What the page already shows stays.
    public func readFailed(_ read: CompanionRead, message: String) {
        switch read {
        case .attention:
            attentionError = "读不到要你决定的事：\(message)"
            return
        case .artifact:
            artifactFailed(read, message: message)
            return
        case let .changes(_, taskId?):
            if taskChanges?.taskId == taskId, taskChanges?.changes.value == nil {
                taskChanges?.changes = .failed(message)
            }
            return
        case let .diff(_, path, _, taskId?):
            if taskChanges?.taskId == taskId, taskChanges?.document?.path == path,
               taskChanges?.document?.content.value == nil {
                taskChanges?.document?.content = .failed(message)
            }
            return
        default:
            break
        }
        guard var current = browse, current.projectId == projectOf(read) else { return }
        switch read {
        case .changes:
            if current.changes.value == nil { current.changes = .failed(message) }
        case let .files(_, directory) where directory == current.directory:
            if current.entries.value == nil { current.entries = .failed(message) }
        case let .diff(_, path, _, _), let .file(_, path):
            guard current.document?.path == path, current.document?.content.value == nil else { return }
            current.document?.content = .failed(message)
        default:
            return
        }
        browse = current
    }

    private func projectOf(_ read: CompanionRead) -> String {
        switch read {
        case let .files(projectId, _), let .changes(projectId, _), let .diff(projectId, _, _, _), let .file(projectId, _),
             let .delivery(projectId, _, _):
            projectId
        case .attention, .artifact:
            ""
        }
    }

    /// Read again what the page shows (after a snapshot: the Mac's state
    /// changed); a project the Mac no longer has says so.
    private func refreshBrowse() {
        guard var current = browse else { return }
        guard projects.isEmpty || projects.contains(where: { $0.id == current.projectId }) else {
            let gone = "这个项目在 Mac 上已经没有了"
            current.entries = .unavailable(gone)
            current.changes = .unavailable(gone)
            current.document = nil
            browse = current
            return
        }
        for read in current.reads { onRead?(read) }
    }
}
