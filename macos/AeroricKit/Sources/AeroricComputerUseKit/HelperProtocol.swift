import Foundation

/// 桌面操作 v1：宿主和 helper App “Aeroric Computer Use” 之间的控制协议。
///
/// 走 `<data>/computer/helper.sock`（权限 0600），每行一个 JSON。每条连接的第一条消息必须是
/// `hello`，带上宿主写在 `<data>/computer/helper.token` 里的令牌；令牌不对就断开。
/// helper 只做三件事：按任务拉起和停掉 cua-driver（嵌入模式，沿用 helper 的系统授权），
/// 报告环境（前台 App、锁屏、授权），显示菜单栏状态。
public enum HelperRequest: Codable, Equatable, Sendable {
    case hello(token: String)
    /// 前台 App、是否锁屏、两项授权。
    case env
    /// 按清单拉起这个任务的 driver；`foreground` 是置前用的临时 driver。
    case start(task: String, manifest: String, socket: String, foreground: Bool, overlay: Bool)
    case stop(task: String)
    /// 菜单栏上的一句话（“正在操作 文本编辑”），空字符串表示空闲。
    case status(label: String)
    case shutdown

    private enum CodingKeys: String, CodingKey {
        case op, token, task, manifest, socket, foreground, overlay, label
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        switch try c.decode(String.self, forKey: .op) {
        case "hello": self = .hello(token: try c.decode(String.self, forKey: .token))
        case "env": self = .env
        case "start":
            self = .start(
                task: try c.decode(String.self, forKey: .task),
                manifest: try c.decode(String.self, forKey: .manifest),
                socket: try c.decode(String.self, forKey: .socket),
                foreground: try c.decodeIfPresent(Bool.self, forKey: .foreground) ?? false,
                overlay: try c.decodeIfPresent(Bool.self, forKey: .overlay) ?? true)
        case "stop": self = .stop(task: try c.decode(String.self, forKey: .task))
        case "status": self = .status(label: try c.decodeIfPresent(String.self, forKey: .label) ?? "")
        case "shutdown": self = .shutdown
        case let other:
            throw DecodingError.dataCorruptedError(forKey: .op, in: c, debugDescription: "unknown op \(other)")
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case let .hello(token):
            try c.encode("hello", forKey: .op); try c.encode(token, forKey: .token)
        case .env: try c.encode("env", forKey: .op)
        case let .start(task, manifest, socket, foreground, overlay):
            try c.encode("start", forKey: .op); try c.encode(task, forKey: .task)
            try c.encode(manifest, forKey: .manifest); try c.encode(socket, forKey: .socket)
            try c.encode(foreground, forKey: .foreground); try c.encode(overlay, forKey: .overlay)
        case let .stop(task): try c.encode("stop", forKey: .op); try c.encode(task, forKey: .task)
        case let .status(label): try c.encode("status", forKey: .op); try c.encode(label, forKey: .label)
        case .shutdown: try c.encode("shutdown", forKey: .op)
        }
    }
}

/// helper 的回答。字段按请求不同只填一部分。
public struct HelperReply: Codable, Equatable, Sendable {
    public var ok: Bool
    public var error: String?
    public var bundleId: String?
    /// 前台 App 的 bundle id。
    public var front: String?
    public var locked: Bool?
    public var accessibility: Bool?
    public var screenRecording: Bool?
    /// helper 用固定证书签名（不是 ad-hoc）。
    public var stableSignature: Bool?
    /// 包里有没有 cua-driver。
    public var driverPresent: Bool?
    /// `start` 拉起的 driver 的 pid。
    public var pid: Int32?

    public init(ok: Bool, error: String? = nil) {
        self.ok = ok
        self.error = error
    }

    public static func failure(_ message: String) -> HelperReply { HelperReply(ok: false, error: message) }
}

/// 拉起 cua-driver 的命令行和环境（spike 定下的：bounded 模式、关遥测、状态目录放 Aeroric 数据目录）。
public enum DriverLaunch {
    public static func arguments(socket: String, manifest: String, hostBundleId: String, overlay: Bool) -> [String] {
        var args = [
            "serve", "--embedded",
            "--socket", socket,
            "--pid-file", socket + ".pid",
            "--host-bundle-id", hostBundleId,
            "--permission-mode", "bounded",
            "--capability-manifest", manifest,
            "--approve-capability-manifest",
            "--no-automation-prompts",
            "--no-permissions-gate",
        ]
        if overlay {
            // 2026-12-11 (user: clicks looked slow): the agent cursor glides
            // and dwells only briefly, so it no longer holds each click back.
            args += ["--glide-ms", String(glideMs), "--dwell-ms", String(dwellMs)]
        } else {
            args.append("--no-overlay")
        }
        return args
    }

    /// How long the agent cursor glides to a target, and stays after a click.
    public static let glideMs = 80
    public static let dwellMs = 30

    /// 在继承的环境上加：嵌入模式、关遥测和更新检查、状态目录。
    public static func environment(base: [String: String], home: String, hostBundleId: String) -> [String: String] {
        var env = base
        env["CUA_DRIVER_EMBEDDED"] = "1"
        env["CUA_DRIVER_HOST_BUNDLE_ID"] = hostBundleId
        env["DO_NOT_TRACK"] = "1"
        env["CUA_TELEMETRY"] = "0"
        env["CUA_TELEMETRY_DISABLED"] = "1"
        env["CUA_DRIVER_RS_UPDATE_CHECK"] = "0"
        env["CUA_DRIVER_RS_HOME"] = home
        return env
    }

    /// driver 退出后会留下套接字文件，新 driver 见到就拒绝启动（spike）。
    /// pid 文件里的进程还活着就留着；否则可以删。
    public static func socketIsStale(socketExists: Bool, pidFileText: String?, isAlive: (Int32) -> Bool) -> Bool {
        guard socketExists else { return false }
        guard let text = pidFileText?.trimmingCharacters(in: .whitespacesAndNewlines),
              let pid = Int32(text) else { return true }
        return !isAlive(pid)
    }
}
