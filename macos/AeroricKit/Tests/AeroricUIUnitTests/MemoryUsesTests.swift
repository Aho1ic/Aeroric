import AeroricProtocol
@testable import AeroricUI
import XCTest

private final class FakeUses: MemoryUseActions, @unchecked Sendable {
    var uses: [LiveMemoryUse] = []
    var failing = false
    private(set) var asked: [String] = []

    func memoryUses(taskId: String) async throws -> [LiveMemoryUse] {
        asked.append(taskId)
        if failing { throw LiveSessionError.unsupported("断开了") }
        return uses
    }
}

/// M2 (2026-12-04): 这次用到的记忆 — the words, the host's answer, the
/// store on the 进度 page, and opening the memory page at one item.
@MainActor
final class MemoryUsesTests: XCTestCase {
    func testTheWordsSayHowEachItemCame() {
        XCTAssertEqual(MemoryUsesText.kinds(["retrieved", "injected"]), "开场带入 · 自己查到")
        XCTAssertEqual(MemoryUsesText.kinds(["attached"]), "附在消息前")
        XCTAssertEqual(MemoryUsesText.header(0), "这次用到的记忆")
        XCTAssertEqual(MemoryUsesText.header(3), "这次用到的记忆 3")
        XCTAssertNil(MemoryUsesText.count(0))
        XCTAssertEqual(MemoryUsesText.count(2), "用了 2 条记忆")
        let global = LiveMemoryItem(id: "m1", text: "回复用中文")
        XCTAssertEqual(MemoryUsesText.scope(global), "全局")
        XCTAssertNil(MemoryUsesText.state(global))
        let archived = LiveMemoryItem(id: "m2", projectId: "p1", text: "先跑 lint", state: "archived")
        XCTAssertEqual(MemoryUsesText.scope(archived), "项目")
        XCTAssertEqual(MemoryUsesText.state(archived), "已归档")
    }

    func testAUseDecodesWithItsItemAndKinds() {
        let value = JSONValue.object([
            "item": .object(["id": .string("m1"), "projectId": .string("p1"), "kind": .string("fact"),
                             "text": .string("发布前先跑 lint"), "assertion": .string("userExplicit"),
                             "state": .string("active")]),
            "kinds": .array([.string("injected"), .string("retrieved")]),
        ])
        let use = LiveMemoryUse.decode(value)
        XCTAssertEqual(use?.item.text, "发布前先跑 lint")
        XCTAssertEqual(use?.kinds, ["injected", "retrieved"])
        XCTAssertNil(LiveMemoryUse.decode(.object(["kinds": .array([])])), "no item, no use")

        let card = LiveDelegationCard.decode(.object([
            "delegationId": .string("dg-1"), "state": .string("reported"), "memoryUses": .number("2"),
        ]))
        XCTAssertEqual(card?.memoryUses, 2)
        XCTAssertEqual(LiveDelegationCard.decode(.object([
            "delegationId": .string("dg-2"), "state": .string("reported"),
        ]))?.memoryUses, 0, "an older host says nothing")
    }

    func testTheStoreReadsTheTasksUsesAndSaysWhenItCannot() async {
        let host = FakeUses()
        host.uses = [LiveMemoryUse(item: LiveMemoryItem(id: "m1", text: "回复用中文"), kinds: ["injected"])]
        let store = MemoryUsesStore(taskID: "t1", actions: host)
        XCTAssertFalse(store.loaded)
        await store.load()
        XCTAssertEqual(host.asked, ["t1"])
        XCTAssertEqual(store.uses.map(\.id), ["m1"])
        XCTAssertNil(store.errorText)
        host.failing = true
        await store.load()
        XCTAssertEqual(store.uses.map(\.id), ["m1"], "what was read stays")
        XCTAssertTrue(store.errorText?.hasPrefix("读取用到的记忆失败") == true)
    }

    func testOpeningAnItemPicksItsScopeAndTabAndClearsTheSearch() {
        let store = MemoryStore(service: nil)
        store.query = "lint"
        store.show(item: LiveMemoryItem(id: "m1", projectId: "p1", kind: "fact", text: "先跑 lint"))
        XCTAssertEqual(store.scope, "p1")
        XCTAssertEqual(store.tab, .context)
        XCTAssertEqual(store.query, "")
        XCTAssertEqual(store.focusID, "m1")
        store.show(item: LiveMemoryItem(id: "m2", kind: "profile", text: "回复用中文"))
        XCTAssertNil(store.scope)
        XCTAssertEqual(store.tab, .about)
        store.show(item: LiveMemoryItem(id: "m3", projectId: "p1", kind: "experience", text: "SSH 超时"))
        XCTAssertEqual(store.tab, .experience)
        XCTAssertEqual(store.focusID, "m3")
    }
}
