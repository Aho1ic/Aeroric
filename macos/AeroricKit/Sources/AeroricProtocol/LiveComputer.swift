import Foundation

/// 桌面操作 v1（2026-12-05，`computer.*`）：一个任务的桌面工作区。
public struct LiveComputerWorkspace: Equatable, Sendable {
    public var taskId: String
    public var projectId: String
    public var generation: UInt64
    public var bundleId: String?
    public var appName: String?
    public var windowTitle: String?
    public var running: Bool
    /// `userUsingTarget` `screenLocked` `awaitingApproval`。
    public var paused: String?
    /// Agent 用 `computer_request_user` 写的话。
    public var userRequested: String?

    public init(taskId: String, projectId: String = "", generation: UInt64 = 1, bundleId: String? = nil,
                appName: String? = nil, windowTitle: String? = nil, running: Bool = false,
                paused: String? = nil, userRequested: String? = nil) {
        self.taskId = taskId
        self.projectId = projectId
        self.generation = generation
        self.bundleId = bundleId
        self.appName = appName
        self.windowTitle = windowTitle
        self.running = running
        self.paused = paused
        self.userRequested = userRequested
    }

    /// 暂停原因给人看的说法。
    public var pausedText: String? {
        switch paused {
        case "userUsingTarget": return "你正在用这个 App，等你切走后继续"
        case "screenLocked": return "屏幕锁着，解锁后继续"
        case "awaitingApproval": return "在等你批准"
        default: return nil
        }
    }

    public static func decode(_ value: JSONValue?) -> LiveComputerWorkspace? {
        guard let f = value?.objectValue, let task = f["taskId"]?.stringValue else { return nil }
        return LiveComputerWorkspace(
            taskId: task, projectId: f["projectId"]?.stringValue ?? "",
            generation: f["generation"]?.numberText.flatMap { UInt64($0) } ?? 1,
            bundleId: f["bundleId"]?.stringValue, appName: f["appName"]?.stringValue,
            windowTitle: f["windowTitle"]?.stringValue, running: f["running"]?.boolValue ?? false,
            paused: f["paused"]?.stringValue, userRequested: f["userRequested"]?.stringValue)
    }
}

/// `computer.workspace` 的回复。回执和浏览器同一个形状（`host` 是 App 的 bundle id）。
public struct LiveComputerView: Equatable, Sendable {
    public var workspace: LiveComputerWorkspace?
    public var receipts: [LiveBrowserReceipt]

    public init(workspace: LiveComputerWorkspace? = nil, receipts: [LiveBrowserReceipt] = []) {
        self.workspace = workspace
        self.receipts = receipts
    }

    public static func decode(_ value: JSONValue?) -> LiveComputerView {
        LiveComputerView(workspace: LiveComputerWorkspace.decode(value?.fields["workspace"]),
                         receipts: (value?.fields["receipts"]?.arrayValue ?? []).compactMap(LiveBrowserReceipt.decode))
    }
}

/// `computer.frame` 的回复：目标窗口的一帧。
public struct LiveComputerFrame: Equatable, Sendable {
    public var jpeg: Data?
    public var width: Int
    public var height: Int
    public var generation: UInt64
    public var windowTitle: String

    public init(jpeg: Data? = nil, width: Int = 0, height: Int = 0, generation: UInt64 = 1, windowTitle: String = "") {
        self.jpeg = jpeg
        self.width = width
        self.height = height
        self.generation = generation
        self.windowTitle = windowTitle
    }

    public static func decode(_ value: JSONValue?) -> LiveComputerFrame? {
        guard let f = value?.objectValue else { return nil }
        return LiveComputerFrame(
            jpeg: f["jpegBase64"]?.stringValue.flatMap { Data(base64Encoded: $0) },
            width: f["width"]?.numberText.flatMap { Int($0) } ?? 0,
            height: f["height"]?.numberText.flatMap { Int($0) } ?? 0,
            generation: f["generation"]?.numberText.flatMap { UInt64($0) } ?? 1,
            windowTitle: f["windowTitle"]?.stringValue ?? "")
    }
}

/// helper 和两项系统授权（面板里的引导）。
public struct LiveComputerPermissions: Equatable, Sendable {
    public var helperInstalled: Bool
    public var helperRunning: Bool
    public var accessibility: Bool
    public var screenRecording: Bool
    public var stableSignature: Bool
    public var problem: String?
    /// Agent 动作时在目标窗口上画光标浮层（全机开关）。
    public var overlay: Bool

    public init(helperInstalled: Bool = false, helperRunning: Bool = false, accessibility: Bool = false,
                screenRecording: Bool = false, stableSignature: Bool = false, problem: String? = nil,
                overlay: Bool = true) {
        self.helperInstalled = helperInstalled
        self.helperRunning = helperRunning
        self.accessibility = accessibility
        self.screenRecording = screenRecording
        self.stableSignature = stableSignature
        self.problem = problem
        self.overlay = overlay
    }

    /// 两项系统授权都有了。
    public var ready: Bool { helperInstalled && accessibility && screenRecording }

    public static func decode(_ value: JSONValue?) -> LiveComputerPermissions {
        let f = value?.fields ?? [:]
        return LiveComputerPermissions(
            helperInstalled: f["helperInstalled"]?.boolValue ?? false,
            helperRunning: f["helperRunning"]?.boolValue ?? false,
            accessibility: f["accessibility"]?.boolValue ?? false,
            screenRecording: f["screenRecording"]?.boolValue ?? false,
            stableSignature: f["stableSignature"]?.boolValue ?? false,
            problem: f["problem"]?.stringValue, overlay: f["overlay"]?.boolValue ?? true)
    }
}

/// 项目的“操作电脑”设置。
public struct LiveProjectComputer: Equatable, Sendable {
    public struct Grant: Equatable, Sendable, Identifiable {
        public var id: String { bundleId }
        public var bundleId: String
        public var name: String
        /// `always` `deny`。
        public var scope: String
        public var decidedBy: String
        public var atMs: UInt64

        public init(bundleId: String, name: String = "", scope: String, decidedBy: String = "mac", atMs: UInt64 = 0) {
            self.bundleId = bundleId
            self.name = name
            self.scope = scope
            self.decidedBy = decidedBy
            self.atMs = atMs
        }

        public var displayName: String { name.isEmpty ? bundleId : name }
    }

    public var enabled: Bool
    public var grants: [Grant]

    public init(enabled: Bool = false, grants: [Grant] = []) {
        self.enabled = enabled
        self.grants = grants
    }

    public static func decode(_ value: JSONValue?) -> LiveProjectComputer {
        let f = value?.fields ?? [:]
        return LiveProjectComputer(
            enabled: f["enabled"]?.boolValue ?? false,
            grants: (f["grants"]?.arrayValue ?? []).compactMap { v in
                let g = v.fields
                guard let bundle = g["bundleId"]?.stringValue, let scope = g["scope"]?.stringValue else { return nil }
                return Grant(bundleId: bundle, name: g["name"]?.stringValue ?? "", scope: scope,
                             decidedBy: g["decidedBy"]?.stringValue ?? "",
                             atMs: g["atMs"]?.numberText.flatMap { UInt64($0) } ?? 0)
            })
    }
}

/// 桌面操作的审批卡（宿主自己发起，`PermissionRequest.kind`）。
public enum LiveComputerApproval {
    public static let prefix = "aeroric-computer:"
    /// 第一次用一个 App。
    public static let appKind = "computer.app"
    /// 对外动作（发送、提交、付款……）。
    public static let commitKind = "computer.commit"
    /// 后台投递不进去，临时在前台执行一次。
    public static let foregroundKind = "computer.foreground"

    public static func isComputer(_ kind: String) -> Bool {
        kind == appKind || kind == commitKind || kind == foregroundKind
    }

    /// App 卡可以“总是允许”；对外动作卡和置前卡只能本次或本任务。
    public static func allowsAlways(_ kind: String) -> Bool { kind == appKind }

    /// commit 卡的回执 id（取动作前的关键帧用）。
    public static func receiptID(_ requestID: String) -> String {
        requestID.hasPrefix(prefix) ? String(requestID.dropFirst(prefix.count)) : requestID
    }
}

/// 系统设置里两项授权的页面。
public enum LiveComputerSettingsLink {
    public static let accessibility = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
    public static let screenRecording = "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
}
