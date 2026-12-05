import AeroricProtocol
import Foundation
import XCTest

@testable import AeroricUI

/// 浏览器面板：面板上的点换算成页面坐标（画面按比例缩放、居中）。
final class BrowserPanelTests: XCTestCase {
    func testPointsMapIntoThePageAndOutsideIsIgnored() {
        let frame = CGSize(width: 1280, height: 800)
        // 面板 640×400：正好缩一半。
        XCTAssertEqual(BrowserText.pagePoint(CGPoint(x: 320, y: 200), in: CGSize(width: 640, height: 400), frame: frame),
                       CGPoint(x: 640, y: 400))
        // 面板更高：上下留边，点在留边里不算。
        let tall = CGSize(width: 640, height: 600)
        XCTAssertNil(BrowserText.pagePoint(CGPoint(x: 320, y: 10), in: tall, frame: frame))
        XCTAssertEqual(BrowserText.pagePoint(CGPoint(x: 0, y: 100), in: tall, frame: frame), CGPoint(x: 0, y: 0))
    }

    func testLabels() {
        XCTAssertEqual(BrowserText.layer("unknown"), "状态不明")
        XCTAssertEqual(BrowserText.commitClass("pay"), "付款")
        XCTAssertEqual(BrowserText.action("takeOver"), "你接管")
    }

    /// 目检 1205a：浏览器没开时面板也要每秒刷新，Agent 一打开浏览器面板就跟上，不用切标签。
    @MainActor
    func testIdlePanelPicksUpTheBrowserWithinSeconds() async throws {
        let fake = FakeBrowser(runningFromCall: 3)
        let store = BrowserPanelStore(taskID: "t1", projectID: "p1", actions: fake)
        store.start()
        defer { store.stop() }
        let deadline = Date().addingTimeInterval(5)
        while store.workspace?.running != true, Date() < deadline {
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTAssertEqual(store.workspace?.running, true, "第 3 次读工作区时浏览器已开，5 秒内面板应该看到")
        XCTAssertEqual(store.settings?.enabled, true)
    }
}

/// 第 `runningFromCall` 次读工作区起报告浏览器在运行。
private final class FakeBrowser: BrowserActions, @unchecked Sendable {
    private let lock = NSLock()
    private var calls = 0
    private let runningFromCall: Int

    init(runningFromCall: Int) {
        self.runningFromCall = runningFromCall
    }

    func browserView(taskId: String) async throws -> LiveBrowserView {
        let n = lock.withLock { calls += 1; return calls }
        return LiveBrowserView(workspace: LiveBrowserWorkspace(taskId: taskId, running: n >= runningFromCall))
    }

    func browserFrame(taskId: String, afterSeq: UInt64) async throws -> LiveBrowserFrame? { nil }
    func browserTakeOver(taskId: String) async throws {}
    func browserHandBack(taskId: String) async throws {}
    func browserStop(taskId: String) async throws {}
    func browserInput(taskId: String, generation: UInt64, event: LiveBrowserInput) async throws {}
    func browserReceiptFrame(taskId: String, receiptId: String, after: Bool) async throws -> Data? { nil }
    func browserDeleteFrames(taskId: String) async throws {}
    func browserSettings(projectId: String) async throws -> LiveProjectBrowser { LiveProjectBrowser(enabled: true) }
    func browserSetSettings(projectId: String, enabled: Bool?, blockedHosts: [String]?) async throws -> LiveProjectBrowser {
        LiveProjectBrowser(enabled: enabled ?? true)
    }
    func browserRevokeGrant(projectId: String, host: String, kind: String) async throws {}
}
