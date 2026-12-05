import XCTest

@testable import AeroricProtocol

/// 浏览器操作 v1（2026-12-04）：宿主 `browser.*` 回复的解码，字段名对上 Rust 的 camelCase。
final class LiveBrowserTests: XCTestCase {
    private func json(_ text: String) throws -> JSONValue {
        JSONValue.from(try JSONSerialization.jsonObject(with: Data(text.utf8)))
    }

    func testTheWorkspaceViewDecodes() throws {
        let view = LiveBrowserView.decode(try json("""
        {"workspace": {"taskId": "t", "projectId": "p", "controller": "user", "generation": 3,
                       "url": "https://example.com", "title": "例子", "running": true, "userRequested": "请登录"},
         "receipts": [{"id": "r1", "taskId": "t", "generation": 3, "action": "commit", "host": "example.com",
                       "target": "button 提交", "commitClass": "submit", "params": {"redacted": true, "textLen": 6},
                       "layer": "confirmed", "basis": "用户在手机上批准",
                       "approval": {"requestId": "aeroric-browser:r1", "decidedBy": "phone", "atMs": 5},
                       "frameBefore": true, "frameAfter": true, "atMs": 6}]}
        """))
        XCTAssertEqual(view.workspace?.generation, 3)
        XCTAssertTrue(view.workspace?.userControls == true)
        XCTAssertEqual(view.workspace?.userRequested, "请登录")
        let r = try XCTUnwrap(view.receipts.first)
        XCTAssertEqual(r.commitClass, "submit")
        XCTAssertEqual(r.approvedBy, "phone")
        XCTAssertTrue(r.redacted)
        XCTAssertEqual(r.textLength, 6)
        XCTAssertTrue(r.frameBefore && r.frameAfter)
    }

    func testFramesAndSettingsDecode() throws {
        let frame = try XCTUnwrap(LiveBrowserFrame.decode(try json(
            #"{"seq": 7, "jpegBase64": "AAEC", "width": 1280, "height": 800, "generation": 2, "controller": "agent"}"#)))
        XCTAssertEqual(frame.seq, 7)
        XCTAssertEqual(frame.jpeg, Data([0, 1, 2]))
        let empty = try XCTUnwrap(LiveBrowserFrame.decode(try json(#"{"seq": 7, "width": 1280, "height": 800, "generation": 2, "controller": "agent"}"#)))
        XCTAssertNil(empty.jpeg)
        let settings = LiveProjectBrowser.decode(try json(
            #"{"enabled": true, "blockedHosts": ["bank.com"], "grants": [{"host": "a.com", "kind": "access", "scope": "always", "decidedBy": "mac", "atMs": 1}]}"#))
        XCTAssertTrue(settings.enabled)
        XCTAssertEqual(settings.grants.map(\.id), ["a.com|access"])
    }

    func testInputEventsUseTheHostsTags() {
        XCTAssertEqual(LiveBrowserInput.insertText("中文").json.fields["type"]?.stringValue, "insertText")
        let mouse = LiveBrowserInput.mouse(phase: "mousePressed", x: 1, y: 2, clickCount: 1).json.fields
        XCTAssertEqual(mouse["clickCount"]?.numberText, "1")
        XCTAssertEqual(LiveBrowserApproval.receiptID("aeroric-browser:abc"), "abc")
        XCTAssertTrue(LiveBrowserApproval.isBrowser("browser.commit"))
    }
}
