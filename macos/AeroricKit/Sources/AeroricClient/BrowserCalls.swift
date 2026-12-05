import AeroricProtocol
import Foundation

/// 浏览器操作 v1（2026-12-04）：`browser.*`。
extension SessionsClient {
    public func browserView(taskId: String) async throws -> LiveBrowserView {
        LiveBrowserView.decode(try await connection.request(
            "browser.workspace", params: .object(["taskId": .string(taskId)])).result)
    }

    public func browserFrame(taskId: String, afterSeq: UInt64) async throws -> LiveBrowserFrame? {
        LiveBrowserFrame.decode(try await connection.request(
            "browser.frames",
            params: .object(["taskId": .string(taskId), "afterSeq": .number(String(afterSeq))])).result)
    }

    public func browserTakeOver(taskId: String) async throws {
        _ = try await connection.request("browser.takeOver", params: .object(["taskId": .string(taskId)]))
    }

    public func browserHandBack(taskId: String) async throws {
        _ = try await connection.request("browser.handBack", params: .object(["taskId": .string(taskId)]))
    }

    public func browserStop(taskId: String) async throws {
        _ = try await connection.request("browser.stop", params: .object(["taskId": .string(taskId)]))
    }

    public func browserInput(taskId: String, generation: UInt64, event: LiveBrowserInput) async throws {
        _ = try await connection.request("browser.input", params: .object([
            "taskId": .string(taskId), "generation": .number(String(generation)), "event": event.json,
        ]))
    }

    /// Mac 审批卡的四个选项：`once` `task` `always` `deny`。
    public func browserDecide(taskId: String, requestId: String, scope: String) async throws {
        _ = try await connection.request("browser.decide", params: .object([
            "taskId": .string(taskId), "requestId": .string(requestId), "decision": .string(scope),
        ]))
    }

    public func browserReceiptFrame(taskId: String, receiptId: String, after: Bool) async throws -> Data? {
        let reply = try await connection.request("browser.receiptFrame", params: .object([
            "taskId": .string(taskId), "receiptId": .string(receiptId), "which": .string(after ? "after" : "before"),
        ]))
        return reply.result["jpegBase64"]?.stringValue.flatMap { Data(base64Encoded: $0) }
    }

    public func browserDeleteFrames(taskId: String) async throws {
        _ = try await connection.request("browser.deleteFrames", params: .object(["taskId": .string(taskId)]))
    }

    public func browserSettings(projectId: String) async throws -> LiveProjectBrowser {
        LiveProjectBrowser.decode(try await connection.request(
            "browser.settings", params: .object(["projectId": .string(projectId)])).result)
    }

    public func browserSetSettings(projectId: String, enabled: Bool? = nil,
                                   blockedHosts: [String]? = nil) async throws -> LiveProjectBrowser {
        var params: [String: JSONValue] = ["projectId": .string(projectId)]
        if let enabled { params["enabled"] = .bool(enabled) }
        if let blockedHosts { params["blockedHosts"] = .array(blockedHosts.map(JSONValue.string)) }
        return LiveProjectBrowser.decode(try await connection.request("browser.settingsSet", params: .object(params)).result)
    }

    public func browserRevokeGrant(projectId: String, host: String, kind: String) async throws {
        _ = try await connection.request("browser.revokeGrant", params: .object([
            "projectId": .string(projectId), "host": .string(host), "kind": .string(kind),
        ]))
    }
}
