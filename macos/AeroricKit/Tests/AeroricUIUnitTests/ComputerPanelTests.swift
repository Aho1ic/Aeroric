import AeroricProtocol
import Foundation
import XCTest

@testable import AeroricUI

/// “电脑”面板：没打开 App 时也每秒刷新，Agent 一接上 App 面板就跟上；浮层开关走宿主。
final class ComputerPanelTests: XCTestCase {
    func testLabels() {
        XCTAssertEqual(ComputerText.action("setValue"), "设值")
        XCTAssertEqual(ComputerText.grant(.init(bundleId: "a", scope: "deny")), "拒绝")
    }

    @MainActor
    func testIdlePanelPicksUpTheAppAndTheOverlaySwitch() async throws {
        let fake = FakeComputer(openFromCall: 3)
        let store = ComputerPanelStore(taskID: "t1", projectID: "p1", actions: fake)
        store.start()
        defer { store.stop() }
        let deadline = Date().addingTimeInterval(5)
        while store.workspace?.bundleId == nil, Date() < deadline {
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTAssertEqual(store.workspace?.bundleId, "com.apple.TextEdit", "第 3 次读工作区时已接上 App，5 秒内面板应该看到")
        XCTAssertEqual(store.permissions?.overlay, true)
        await store.setOverlay(false)
        XCTAssertEqual(store.permissions?.overlay, false)
    }
}

/// 第 `openFromCall` 次读工作区起报告接上了文本编辑。
private final class FakeComputer: ComputerActions, @unchecked Sendable {
    private let lock = NSLock()
    private var calls = 0
    private var overlay = true
    private let openFromCall: Int

    init(openFromCall: Int) {
        self.openFromCall = openFromCall
    }

    func computerView(taskId: String) async throws -> LiveComputerView {
        let n = lock.withLock { calls += 1; return calls }
        let open = n >= openFromCall
        return LiveComputerView(workspace: LiveComputerWorkspace(
            taskId: taskId, bundleId: open ? "com.apple.TextEdit" : nil, running: open))
    }

    func computerFrame(taskId: String) async throws -> LiveComputerFrame? { nil }
    func computerStop(taskId: String) async throws {}
    func computerReceiptFrame(taskId: String, receiptId: String, after: Bool) async throws -> Data? { nil }
    func computerDeleteFrames(taskId: String) async throws {}
    func computerPermissions() async throws -> LiveComputerPermissions {
        lock.withLock { LiveComputerPermissions(helperInstalled: true, accessibility: true, screenRecording: true,
                                                stableSignature: true, overlay: overlay) }
    }
    func computerSetOverlay(_ enabled: Bool) async throws { lock.withLock { overlay = enabled } }
    func computerSettings(projectId: String) async throws -> LiveProjectComputer { LiveProjectComputer(enabled: true) }
    func computerSetEnabled(projectId: String, enabled: Bool) async throws -> LiveProjectComputer {
        LiveProjectComputer(enabled: enabled)
    }
    func computerRevokeGrant(projectId: String, bundleId: String) async throws -> LiveProjectComputer {
        LiveProjectComputer(enabled: true)
    }
}
