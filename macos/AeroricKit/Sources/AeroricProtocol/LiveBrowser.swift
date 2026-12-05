import Foundation

/// 浏览器操作 v1（2026-12-04，`browser.*`）：一个任务的浏览器工作区。
public struct LiveBrowserWorkspace: Equatable, Sendable {
    public var taskId: String
    public var projectId: String
    /// `agent` | `user`。
    public var controller: String
    public var generation: UInt64
    public var url: String
    public var title: String
    public var running: Bool
    /// Agent 请用户接管的原因。
    public var userRequested: String?

    public init(taskId: String, projectId: String = "", controller: String = "agent", generation: UInt64 = 1,
                url: String = "", title: String = "", running: Bool = false, userRequested: String? = nil) {
        self.taskId = taskId
        self.projectId = projectId
        self.controller = controller
        self.generation = generation
        self.url = url
        self.title = title
        self.running = running
        self.userRequested = userRequested
    }

    public var userControls: Bool { controller == "user" }

    public static func decode(_ value: JSONValue?) -> LiveBrowserWorkspace? {
        guard let f = value?.objectValue, let task = f["taskId"]?.stringValue else { return nil }
        return LiveBrowserWorkspace(
            taskId: task, projectId: f["projectId"]?.stringValue ?? "",
            controller: f["controller"]?.stringValue ?? "agent",
            generation: f["generation"]?.numberText.flatMap { UInt64($0) } ?? 1,
            url: f["url"]?.stringValue ?? "", title: f["title"]?.stringValue ?? "",
            running: f["running"]?.boolValue ?? false, userRequested: f["userRequested"]?.stringValue)
    }
}

/// 一个动作的回执。
public struct LiveBrowserReceipt: Equatable, Sendable, Identifiable {
    public var id: String
    public var action: String
    public var host: String
    public var target: String?
    /// `submit` `send` `pay` `delete` `settings` `login`。
    public var commitClass: String?
    /// `dispatched` `confirmed` `unknown` `refused`。
    public var layer: String
    public var basis: String
    public var approvedBy: String?
    public var redacted: Bool
    public var textLength: Int?
    public var frameBefore: Bool
    public var frameAfter: Bool
    public var atMs: UInt64

    public init(id: String, action: String, host: String = "", target: String? = nil, commitClass: String? = nil,
                layer: String = "confirmed", basis: String = "", approvedBy: String? = nil, redacted: Bool = false,
                textLength: Int? = nil, frameBefore: Bool = false, frameAfter: Bool = false, atMs: UInt64 = 0) {
        self.id = id
        self.action = action
        self.host = host
        self.target = target
        self.commitClass = commitClass
        self.layer = layer
        self.basis = basis
        self.approvedBy = approvedBy
        self.redacted = redacted
        self.textLength = textLength
        self.frameBefore = frameBefore
        self.frameAfter = frameAfter
        self.atMs = atMs
    }

    public static func decode(_ value: JSONValue) -> LiveBrowserReceipt? {
        let f = value.fields
        guard let id = f["id"]?.stringValue, let action = f["action"]?.stringValue else { return nil }
        let params = f["params"]?.fields ?? [:]
        return LiveBrowserReceipt(
            id: id, action: action, host: f["host"]?.stringValue ?? "", target: f["target"]?.stringValue,
            commitClass: f["commitClass"]?.stringValue, layer: f["layer"]?.stringValue ?? "unknown",
            basis: f["basis"]?.stringValue ?? "", approvedBy: f["approval"]?.fields["decidedBy"]?.stringValue,
            redacted: params["redacted"]?.boolValue ?? false,
            textLength: params["textLen"]?.numberText.flatMap { Int($0) },
            frameBefore: f["frameBefore"]?.boolValue ?? false, frameAfter: f["frameAfter"]?.boolValue ?? false,
            atMs: f["atMs"]?.numberText.flatMap { UInt64($0) } ?? 0)
    }
}

/// `browser.workspace` 的回复。
public struct LiveBrowserView: Equatable, Sendable {
    public var workspace: LiveBrowserWorkspace?
    public var receipts: [LiveBrowserReceipt]

    public init(workspace: LiveBrowserWorkspace? = nil, receipts: [LiveBrowserReceipt] = []) {
        self.workspace = workspace
        self.receipts = receipts
    }

    public static func decode(_ value: JSONValue?) -> LiveBrowserView {
        LiveBrowserView(workspace: LiveBrowserWorkspace.decode(value?.fields["workspace"]),
                        receipts: (value?.fields["receipts"]?.arrayValue ?? []).compactMap(LiveBrowserReceipt.decode))
    }
}

/// `browser.frames` 的回复：最新一帧；`jpeg` 为空表示没有新帧。
public struct LiveBrowserFrame: Equatable, Sendable {
    public var seq: UInt64
    public var jpeg: Data?
    public var width: Int
    public var height: Int
    public var generation: UInt64
    public var controller: String

    public init(seq: UInt64, jpeg: Data? = nil, width: Int = 1280, height: Int = 800, generation: UInt64 = 1,
                controller: String = "agent") {
        self.seq = seq
        self.jpeg = jpeg
        self.width = width
        self.height = height
        self.generation = generation
        self.controller = controller
    }

    public static func decode(_ value: JSONValue?) -> LiveBrowserFrame? {
        guard let f = value?.objectValue, let seq = f["seq"]?.numberText.flatMap({ UInt64($0) }) else { return nil }
        return LiveBrowserFrame(
            seq: seq, jpeg: f["jpegBase64"]?.stringValue.flatMap { Data(base64Encoded: $0) },
            width: f["width"]?.numberText.flatMap { Int($0) } ?? 1280,
            height: f["height"]?.numberText.flatMap { Int($0) } ?? 800,
            generation: f["generation"]?.numberText.flatMap { UInt64($0) } ?? 1,
            controller: f["controller"]?.stringValue ?? "agent")
    }
}

/// 项目的“浏览器操作”设置。
public struct LiveProjectBrowser: Equatable, Sendable {
    public struct Grant: Equatable, Sendable, Identifiable {
        public var id: String { "\(host)|\(kind)" }
        public var host: String
        /// `access` `download` `upload` `script`。
        public var kind: String
        /// `always` `deny`。
        public var scope: String
        public var decidedBy: String
        public var atMs: UInt64

        public init(host: String, kind: String, scope: String, decidedBy: String = "mac", atMs: UInt64 = 0) {
            self.host = host
            self.kind = kind
            self.scope = scope
            self.decidedBy = decidedBy
            self.atMs = atMs
        }
    }

    public var enabled: Bool
    public var blockedHosts: [String]
    public var grants: [Grant]

    public init(enabled: Bool = false, blockedHosts: [String] = [], grants: [Grant] = []) {
        self.enabled = enabled
        self.blockedHosts = blockedHosts
        self.grants = grants
    }

    public static func decode(_ value: JSONValue?) -> LiveProjectBrowser {
        let f = value?.fields ?? [:]
        return LiveProjectBrowser(
            enabled: f["enabled"]?.boolValue ?? false,
            blockedHosts: (f["blockedHosts"]?.arrayValue ?? []).compactMap(\.stringValue),
            grants: (f["grants"]?.arrayValue ?? []).compactMap { v in
                let g = v.fields
                guard let host = g["host"]?.stringValue, let kind = g["kind"]?.stringValue,
                      let scope = g["scope"]?.stringValue else { return nil }
                return Grant(host: host, kind: kind, scope: scope, decidedBy: g["decidedBy"]?.stringValue ?? "",
                             atMs: g["atMs"]?.numberText.flatMap { UInt64($0) } ?? 0)
            })
    }
}

/// 面板里用户接管时的输入（坐标是页面 CSS 像素）。
public enum LiveBrowserInput: Equatable, Sendable {
    case mouse(phase: String, x: Double, y: Double, clickCount: Int)
    case wheel(x: Double, y: Double, dx: Double, dy: Double)
    case key(phase: String, key: String, code: String?, text: String?, keyCode: Int)
    case insertText(String)

    public var json: JSONValue {
        func num(_ d: Double) -> JSONValue { .number(String(d)) }
        switch self {
        case let .mouse(phase, x, y, clickCount):
            return .object(["type": .string("mouse"), "phase": .string(phase), "x": num(x), "y": num(y),
                            "clickCount": .number(String(clickCount))])
        case let .wheel(x, y, dx, dy):
            return .object(["type": .string("wheel"), "x": num(x), "y": num(y), "dx": num(dx), "dy": num(dy)])
        case let .key(phase, key, code, text, keyCode):
            var o: [String: JSONValue] = ["type": .string("key"), "phase": .string(phase), "key": .string(key),
                                          "keyCode": .number(String(keyCode))]
            if let code { o["code"] = .string(code) }
            if let text { o["text"] = .string(text) }
            return .object(o)
        case let .insertText(text):
            return .object(["type": .string("insertText"), "text": .string(text)])
        }
    }
}

/// 浏览器审批卡（宿主自己发起，`PermissionRequest.kind`）。
public enum LiveBrowserApproval {
    public static let prefix = "aeroric-browser:"
    public static let siteKind = "browser.site"
    public static let commitKind = "browser.commit"
    public static let macOnly = "macOnly"

    public static func isBrowser(_ kind: String) -> Bool { kind == siteKind || kind == commitKind }
    /// commit 卡的回执 id（取动作前的关键帧用）。
    public static func receiptID(_ requestID: String) -> String {
        requestID.hasPrefix(prefix) ? String(requestID.dropFirst(prefix.count)) : requestID
    }
}
