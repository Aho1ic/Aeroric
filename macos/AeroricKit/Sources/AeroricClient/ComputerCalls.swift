import AeroricProtocol
import Foundation

/// 桌面操作 v1（2026-12-05）：`computer.*`。
extension SessionsClient {
    public func computerView(taskId: String) async throws -> LiveComputerView {
        LiveComputerView.decode(try await connection.request(
            "computer.workspace", params: .object(["taskId": .string(taskId)])).result)
    }

    /// 目标窗口的当前一帧；driver 没在运行时抛错。
    public func computerFrame(taskId: String) async throws -> LiveComputerFrame? {
        LiveComputerFrame.decode(try await connection.request(
            "computer.frame", params: .object(["taskId": .string(taskId)])).result)
    }

    public func computerStop(taskId: String) async throws {
        _ = try await connection.request("computer.stop", params: .object(["taskId": .string(taskId)]))
    }

    /// Mac 审批卡的选项：`once` `task` `always` `deny`。
    public func computerDecide(taskId: String, requestId: String, scope: String) async throws {
        _ = try await connection.request("computer.decide", params: .object([
            "taskId": .string(taskId), "requestId": .string(requestId), "decision": .string(scope),
        ]))
    }

    public func computerReceiptFrame(taskId: String, receiptId: String, after: Bool) async throws -> Data? {
        let reply = try await connection.request("computer.receiptFrame", params: .object([
            "taskId": .string(taskId), "receiptId": .string(receiptId), "after": .bool(after),
        ]))
        return reply.result["jpegBase64"]?.stringValue.flatMap { Data(base64Encoded: $0) }
    }

    public func computerDeleteFrames(taskId: String) async throws {
        _ = try await connection.request("computer.deleteFrames", params: .object(["taskId": .string(taskId)]))
    }

    public func computerPermissions() async throws -> LiveComputerPermissions {
        LiveComputerPermissions.decode(try await connection.request("computer.permissions", params: .object([:])).result)
    }

    public func computerSetOverlay(_ enabled: Bool) async throws {
        _ = try await connection.request("computer.overlaySet", params: .object(["enabled": .bool(enabled)]))
    }

    /// 2026-12-11 设置 › 浏览器与电脑 › 完全权限: the Agent's desktop and
    /// browser actions run without approval cards (payments still ask).
    public func agentFullAccess() async throws -> Bool {
        try await connection.request("agent.fullAccess.get", params: .object([:])).result["enabled"]?.boolValue ?? false
    }

    public func setAgentFullAccess(_ enabled: Bool) async throws -> Bool {
        try await connection.request("agent.fullAccess.set", params: .object(["enabled": .bool(enabled)]))
            .result["enabled"]?.boolValue ?? enabled
    }

    public func computerSettings(projectId: String) async throws -> LiveProjectComputer {
        LiveProjectComputer.decode(try await connection.request(
            "computer.settings", params: .object(["projectId": .string(projectId)])).result)
    }

    public func computerSetEnabled(projectId: String, enabled: Bool) async throws -> LiveProjectComputer {
        LiveProjectComputer.decode(try await connection.request("computer.settingsSet", params: .object([
            "projectId": .string(projectId), "enabled": .bool(enabled),
        ])).result)
    }

    public func computerRevokeGrant(projectId: String, bundleId: String) async throws -> LiveProjectComputer {
        LiveProjectComputer.decode(try await connection.request("computer.revokeGrant", params: .object([
            "projectId": .string(projectId), "bundleId": .string(bundleId),
        ])).result)
    }
}
