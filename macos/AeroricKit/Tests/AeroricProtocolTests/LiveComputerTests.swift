import XCTest

@testable import AeroricProtocol

/// 桌面操作 v1（2026-12-05）：宿主 `computer.*` 回复的解码，字段名对上 Rust 的 camelCase。
final class LiveComputerTests: XCTestCase {
    private func json(_ text: String) throws -> JSONValue {
        JSONValue.from(try JSONSerialization.jsonObject(with: Data(text.utf8)))
    }

    func testTheWorkspaceViewDecodes() throws {
        let view = LiveComputerView.decode(try json("""
        {"workspace": {"taskId": "t", "projectId": "p", "controller": "agent", "generation": 4,
                       "bundleId": "com.apple.TextEdit", "appName": "文本编辑", "windowTitle": "未命名",
                       "running": true, "paused": "userUsingTarget", "userRequested": "请登录"},
         "receipts": [{"id": "r1", "taskId": "t", "generation": 4, "action": "commit", "host": "com.apple.Mail",
                       "target": "button 发送", "commitClass": "send", "params": {"redacted": true, "textLen": 3},
                       "layer": "confirmed", "basis": "用户在 Mac 上批准",
                       "approval": {"requestId": "aeroric-computer:r1", "decidedBy": "mac", "atMs": 5},
                       "frameBefore": true, "frameAfter": false, "atMs": 6}]}
        """))
        let w = try XCTUnwrap(view.workspace)
        XCTAssertEqual(w.generation, 4)
        XCTAssertEqual(w.bundleId, "com.apple.TextEdit")
        XCTAssertEqual(w.appName, "文本编辑")
        XCTAssertEqual(w.pausedText, "你正在用这个 App，等你切走后继续")
        XCTAssertEqual(w.userRequested, "请登录")
        let r = try XCTUnwrap(view.receipts.first)
        XCTAssertEqual(r.host, "com.apple.Mail")
        XCTAssertEqual(r.commitClass, "send")
        XCTAssertEqual(r.approvedBy, "mac")
        XCTAssertTrue(r.frameBefore)
        XCTAssertFalse(r.frameAfter)
        XCTAssertNil(LiveComputerView.decode(try json(#"{"receipts": []}"#)).workspace)
    }

    func testFramePermissionsAndSettingsDecode() throws {
        let frame = try XCTUnwrap(LiveComputerFrame.decode(try json(
            #"{"jpegBase64": "AAEC", "width": 800, "height": 600, "generation": 2, "windowTitle": "文稿"}"#)))
        XCTAssertEqual(frame.jpeg, Data([0, 1, 2]))
        XCTAssertEqual(frame.width, 800)
        XCTAssertEqual(frame.windowTitle, "文稿")

        let p = LiveComputerPermissions.decode(try json(
            #"{"helperInstalled": true, "helperRunning": true, "accessibility": true, "screenRecording": false, "stableSignature": true, "overlay": false}"#))
        XCTAssertFalse(p.ready)
        XCTAssertFalse(p.overlay)
        XCTAssertNil(p.problem)
        // 老宿主不带 overlay：按默认开。
        XCTAssertTrue(LiveComputerPermissions.decode(try json(#"{"helperInstalled": false}"#)).overlay)

        let settings = LiveProjectComputer.decode(try json(
            #"{"enabled": true, "grants": [{"bundleId": "com.apple.TextEdit", "name": "", "scope": "always", "decidedBy": "mac", "atMs": 1}]}"#))
        XCTAssertTrue(settings.enabled)
        XCTAssertEqual(settings.grants.map(\.id), ["com.apple.TextEdit"])
        XCTAssertEqual(settings.grants.first?.displayName, "com.apple.TextEdit")
    }

    func testApprovalKinds() {
        XCTAssertEqual(LiveComputerApproval.receiptID("aeroric-computer:abc"), "abc")
        XCTAssertTrue(LiveComputerApproval.isComputer("computer.foreground"))
        XCTAssertFalse(LiveComputerApproval.isComputer("browser.commit"))
        XCTAssertTrue(LiveComputerApproval.allowsAlways("computer.app"))
        XCTAssertFalse(LiveComputerApproval.allowsAlways("computer.commit"))
    }
}
