@testable import AeroricMobileTransport
import Foundation
import XCTest

/// M4 (2026-12-04): 有事要你决定 on the phone — the Mac's list, a criterion
/// settled, a review sent on, a deliverable read whole for Quick Look.
final class CompanionAttentionTests: XCTestCase {
    private let tasks = [
        CompanionTask(id: "task-p", projectId: "p1", title: "主会话", agent: "codex", status: "done"),
        CompanionTask(id: "task-c", projectId: "p1", title: "子会话", agent: "claude", status: "done"),
    ]

    private let list = #"""
    {"items": [
      {"id": "approval:task-p:r1", "kind": "approval", "taskId": "task-p", "summary": "运行 npm test", "requestId": "r1"},
      {"id": "acceptance:dg-1:a2", "kind": "acceptance", "taskId": "task-p", "summary": "委派「修复超时」做完了，1 条验收等你确认",
       "delegation": {"delegationId": "dg-1", "parentTaskId": "task-p", "childTaskId": "task-c", "state": "reported",
         "acceptance": [{"id": "a1", "text": "能编译", "state": "passed"}, {"id": "a2", "text": "测试通过", "state": "open"}],
         "artifacts": [{"artifactId": "art-1", "path": "docs/report.md", "version": 2}]}},
      {"id": "review:task-p:rv-1:2", "kind": "review", "taskId": "task-p", "summary": "第 2 轮 · 审查意见等你发给写代码的会话",
       "review": {"reviewId": "rv-1", "round": 2, "state": "waitingSend", "findings": [{"id": "f1", "text": "重试没有上限"}]}}
    ]}
    """#

    @MainActor
    private func online(_ reads: @escaping @MainActor (CompanionRead) -> Void) -> CompanionStore {
        let store = CompanionStore()
        store.onRead = reads
        store.handleReconnect(newEpoch: "e1", latestHostSeq: 0, mode: .directLAN, snapshotTasks: tasks,
                              snapshotApprovals: [])
        return store
    }

    @MainActor
    func testTheListDecodesAndEachDecisionIsACommand() throws {
        var reads: [CompanionRead] = []
        let store = online { reads.append($0) }
        XCTAssertEqual(reads.last, .attention, "a snapshot reads the list")
        store.applyRead(.attention, answer: list)
        XCTAssertEqual(store.attention.map(\.kind), ["approval", "acceptance", "review"])
        let acceptance = store.attention[1]
        XCTAssertEqual(acceptance.childTaskId, "task-c")
        XCTAssertEqual(acceptance.criteria.filter(\.isOpen).map(\.id), ["a2"])
        XCTAssertEqual(acceptance.deliverables.first?.name, "report.md")
        XCTAssertTrue(acceptance.canSettleHere)
        let review = store.attention[2]
        XCTAssertEqual(review.findings, ["重试没有上限"])
        XCTAssertTrue(review.canSettleHere)
        XCTAssertNil(review.elsewhere)

        try store.settleCriterion(acceptance, criterionId: "a2", passed: true)
        let settle = try XCTUnwrap(store.outbox.last)
        XCTAssertEqual(settle.method, "checkpoint.setObligation")
        XCTAssertEqual(settle.params, ["taskId": "task-c", "id": "a2", "state": "passed", "projectId": "p1"])
        XCTAssertEqual(store.attentionActions[acceptance.id]?.note, "正在标记通过…")
        reads = []
        store.applyCommandReply(commandId: settle.commandId)
        XCTAssertEqual(store.attentionActions[acceptance.id]?.note, "已标记通过")
        XCTAssertEqual(reads, [.attention], "done: the list is read again")

        try store.sendReview(review)
        let send = try XCTUnwrap(store.outbox.last)
        XCTAssertEqual(send.method, "review.send")
        XCTAssertEqual(send.params["taskId"], "task-p")
        store.applyCommandReply(commandId: send.commandId, failure: "这一轮没有等你发出的意见")
        XCTAssertEqual(store.attentionActions[review.id]?.note, "没能发出审查意见：这一轮没有等你发出的意见")

        // The list read again: the settled acceptance is gone, its note too.
        store.applyRead(.attention, answer: #"{"items": []}"#)
        XCTAssertTrue(store.attention.isEmpty)
        XCTAssertTrue(store.attentionActions.isEmpty)

        store.readFailed(.attention, message: "断开了")
        XCTAssertEqual(store.attentionError, "读不到要你决定的事：断开了")
        store.unpair()
        XCTAssertNil(store.attentionError)
    }

    @MainActor
    func testADeliverableIsReadSliceBySliceIntoAFileForQuickLook() throws {
        var reads: [CompanionRead] = []
        let store = online { reads.append($0) }
        store.applyRead(.attention, answer: list)
        let item = store.attention[1]
        let deliverable = try XCTUnwrap(item.deliverables.first)
        reads = []
        store.openDeliverable(item, deliverable)
        let first = CompanionRead.artifact(taskId: "task-c", artifactId: "art-1", version: 2, offset: 0)
        XCTAssertEqual(reads, [first])
        XCTAssertEqual(first.method, "artifacts.read")
        XCTAssertEqual(store.artifactPreview?.state, .loading)

        store.applyRead(first, answer: ##"{"size": 11, "offset": 0, "encoding": "utf8", "content": "# 报", "nextOffset": 5}"##)
        let second = CompanionRead.artifact(taskId: "task-c", artifactId: "art-1", version: 2, offset: 5)
        XCTAssertEqual(reads.last, second)
        let tail = Data("告\n".utf8).base64EncodedString()
        store.applyRead(second, answer: #"{"size": 11, "offset": 5, "encoding": "base64", "content": "\#(tail)"}"#)
        guard case let .ready(url) = store.artifactPreview?.state else {
            return XCTFail("\(String(describing: store.artifactPreview))")
        }
        XCTAssertEqual(url.lastPathComponent, "report.md")
        XCTAssertEqual(try String(contentsOf: url, encoding: .utf8), "# 报告\n")
        store.closeDeliverable()
        XCTAssertNil(store.artifactPreview)

        store.openDeliverable(item, deliverable)
        store.readFailed(first, message: "ARTIFACT_TOO_LARGE: 9000000 字节，超过手机能看的 4 MB，到 Mac 上看")
        XCTAssertEqual(store.artifactPreview?.state, .failed("9000000 字节，超过手机能看的 4 MB，到 Mac 上看"))
    }
}
