import XCTest
import AeroricClient
@testable import AeroricUI
import AppKit
import SwiftUI

final class CanvasGeometryTests: XCTestCase {
    private func node(_ id: String, _ x: Double, _ y: Double, _ w: Double = 100, _ h: Double = 100,
                      kind: CanvasClient.Kind = .note) -> CanvasClient.Node {
        CanvasClient.Node(id: id, boardId: "b", kind: kind, x: x, y: y, width: w, height: h)
    }

    func testScreenAndWorldAreInverse() {
        let viewport = CanvasViewport(scale: 1.5, offset: CGPoint(x: 40, y: -20))
        let world = CGPoint(x: 100, y: 200)
        XCTAssertEqual(viewport.toWorld(viewport.toScreen(world)), world)
        XCTAssertEqual(viewport.toScreen(world), CGPoint(x: 190, y: 280))
    }

    func testZoomKeepsTheAnchorFixedAndClamps() {
        let viewport = CanvasViewport(scale: 1, offset: CGPoint(x: 10, y: 10))
        let anchor = CGPoint(x: 300, y: 200)
        let before = viewport.toWorld(anchor)
        let zoomed = viewport.zoomed(by: 1.6, around: anchor)
        XCTAssertEqual(zoomed.scale, 1.6, accuracy: 1e-9)
        XCTAssertEqual(zoomed.toWorld(anchor).x, before.x, accuracy: 1e-9)
        XCTAssertEqual(zoomed.toWorld(anchor).y, before.y, accuracy: 1e-9)
        XCTAssertEqual(viewport.zoomed(by: 100, around: anchor).scale, CanvasViewport.maxScale)
        XCTAssertEqual(viewport.zoomed(by: 0.001, around: anchor).scale, CanvasViewport.minScale)
    }

    func testFitShowsEverythingAndNeverMagnifies() {
        let fit = CanvasViewport.fitting(CGRect(x: 100, y: 100, width: 200, height: 100), in: CGSize(width: 1000, height: 600))
        XCTAssertEqual(fit.scale, 1, "small content is not blown up")
        let screen = fit.toScreen(CGRect(x: 100, y: 100, width: 200, height: 100))
        XCTAssertEqual(screen.midX, 500, accuracy: 1e-9)
        XCTAssertEqual(screen.midY, 300, accuracy: 1e-9)
        let big = CanvasViewport.fitting(CGRect(x: 0, y: 0, width: 4000, height: 1000), in: CGSize(width: 1000, height: 600))
        XCTAssertLessThan(big.scale, 1)
    }

    func testCullingKeepsVisibleNodesPlusMargin() {
        let nodes = [node("in", 0, 0), node("near", 1100, 0), node("far", 5000, 5000)]
        let visible = CanvasGeometry.visible(nodes, in: CGRect(x: 0, y: 0, width: 1000, height: 800))
        XCTAssertEqual(visible.map(\.id), ["in", "near"])
    }

    func testSnapMarqueeAndContainment() {
        XCTAssertEqual(CanvasGeometry.snap(13), 16)
        XCTAssertEqual(CanvasGeometry.snap(11), 8)
        XCTAssertEqual(CanvasGeometry.snap(13, enabled: false), 13)

        let nodes = [node("a", 0, 0), node("b", 300, 0), node("c", 600, 0)]
        XCTAssertEqual(CanvasGeometry.hits(nodes, marquee: CGRect(x: 50, y: 50, width: 300, height: 10)), ["a", "b"])

        let region = node("r", -10, -10, 450, 200, kind: .region)
        let inside = CanvasGeometry.contained(in: region, among: nodes + [region])
        XCTAssertEqual(inside.map(\.id), ["a", "b"], "only fully contained nodes move with a region")
    }

    func testMinimapMapsBothWays() {
        let nodes = [node("a", 0, 0, 1000, 500)]
        let map = CanvasGeometry.minimap(nodes: nodes, visible: CGRect(x: 0, y: 0, width: 500, height: 300),
                                         size: CGSize(width: 180, height: 120))
        let mapped = map.toMap(CGRect(x: 0, y: 0, width: 1000, height: 500))
        XCTAssertLessThanOrEqual(mapped.maxX, 180.0001)
        let back = map.toWorld(CGPoint(x: mapped.midX, y: mapped.midY))
        XCTAssertEqual(back.x, 500, accuracy: 1e-6)
        XCTAssertEqual(back.y, 250, accuracy: 1e-6)
    }

    func testNewNodesDropAtTheViewCentreOnTheGrid() {
        let origin = CanvasGeometry.dropOrigin(for: .note, viewport: CanvasViewport(), viewSize: CGSize(width: 1000, height: 600))
        XCTAssertEqual(origin, CGPoint(x: 392, y: 224))
        XCTAssertEqual(origin.x.truncatingRemainder(dividingBy: CanvasGeometry.grid), 0)
    }
}

/// Holds the host's answer to a write until the test lets it go.
@MainActor private final class Gate {
    private var closed = false
    private var waiting: [CheckedContinuation<Void, Never>] = []
    var isHolding: Bool { !waiting.isEmpty }

    func close() { closed = true }
    func open() {
        closed = false
        waiting.forEach { $0.resume() }
        waiting = []
    }
    func pass() async {
        if closed { await withCheckedContinuation { waiting.append($0) } }
    }
}

/// In-memory host stand-in; `failNext` makes the next write throw.
private final class FakeCanvas: CanvasWriting, @unchecked Sendable {
    var boardList: [CanvasClient.Board] = []
    var store: [String: [CanvasClient.Node]] = [:]
    var failNext = false
    var counter = 0
    var gate: Gate?
    var upserts: [String] = []

    struct Failure: Error {}

    private func maybeFail() async throws {
        await gate?.pass()
        if failNext { failNext = false; throw Failure() }
    }

    func boards() async throws -> [CanvasClient.Board] { boardList }
    func createBoard(name: String?) async throws -> CanvasClient.Board {
        counter += 1
        let board = CanvasClient.Board(id: "b\(counter)", name: name, color: nil, updatedAtMs: UInt64(counter), nodeCount: 0)
        boardList.insert(board, at: 0)
        store[board.id] = []
        return board
    }
    func renameBoard(id: String, name: String?) async throws {
        if let i = boardList.firstIndex(where: { $0.id == id }) { boardList[i].name = name }
    }
    func deleteBoard(id: String) async throws { boardList.removeAll { $0.id == id } }
    func nodes(boardId: String) async throws -> (nodes: [CanvasClient.Node], revision: UInt64) { (store[boardId] ?? [], 1) }
    func upsert(_ node: CanvasClient.Node) async throws -> CanvasClient.Node {
        try await maybeFail()
        upserts.append(node.id)
        var saved = node
        if saved.id.isEmpty { counter += 1; saved.id = "n\(counter)" }
        store[node.boardId, default: []].removeAll { $0.id == saved.id }
        store[node.boardId, default: []].append(saved)
        return saved
    }
    func move(boardId: String, _ moves: [CanvasClient.Move]) async throws { try await maybeFail() }
    func delete(boardId: String, ids: [String]) async throws { try await maybeFail() }
}

@MainActor
final class CanvasBookTests: XCTestCase {
    func testLoadCreatesAFirstBoardAndAddsNodes() async {
        let fake = FakeCanvas()
        let book = CanvasBook()
        book.attach(client: fake, capabilityEnabled: true)
        await book.load()
        XCTAssertEqual(book.boards.map(\.name), ["我的画布"])
        XCTAssertNotNil(book.boardID)
        let saved = await book.add(CanvasClient.Node(boardId: "", kind: .note, content: "想法", x: 0, y: 0, width: 220, height: 160))
        XCTAssertEqual(saved?.boardId, book.boardID, "the open board is filled in")
        XCTAssertEqual(book.nodes.count, 1)
    }

    func testFailedWritesRollBack() async {
        let fake = FakeCanvas()
        let book = CanvasBook()
        book.attach(client: fake, capabilityEnabled: true)
        await book.load()
        let node = await book.add(CanvasClient.Node(boardId: "", kind: .note, x: 0, y: 0, width: 220, height: 160))!

        fake.failNext = true
        await book.move([CanvasClient.Move(id: node.id, x: 400, y: 400)])
        XCTAssertEqual(book.nodes.first?.x, 0, "a rejected move restores the previous layout")
        XCTAssertNotNil(book.lastError)

        fake.failNext = true
        var edited = node
        edited.content = "改过"
        await book.update(edited)
        XCTAssertNil(book.nodes.first?.content)

        fake.failNext = true
        await book.delete([node.id])
        XCTAssertEqual(book.nodes.count, 1)

        await book.move([CanvasClient.Move(id: node.id, x: 64, y: 32, width: 300)])
        XCTAssertEqual(book.nodes.first.map { [$0.x, $0.y, $0.width] }, [64, 32, 300])
    }

    // MARK: Another board opened in the meantime (2026-12-22)

    /// Board `one` with five notes, open; board `two` with one.
    private func twoBoards() async -> (FakeCanvas, CanvasBook) {
        let fake = FakeCanvas()
        for (id, count) in [("one", 5), ("two", 1)] {
            fake.boardList.append(.init(id: id, name: id, color: nil, updatedAtMs: 0, nodeCount: count))
            fake.store[id] = (0..<count).map {
                .init(id: "\(id)-\($0)", boardId: id, kind: .note, content: "旧", x: Double($0) * 240, y: 0, width: 220, height: 160)
            }
        }
        let book = CanvasBook()
        book.attach(client: fake, capabilityEnabled: true)
        await book.load()
        XCTAssertEqual(book.boardID, "one")
        return (fake, book)
    }

    private func edited(_ node: CanvasClient.Node) -> CanvasClient.Node {
        var node = node
        node.content = "新"
        return node
    }

    private func content(_ fake: FakeCanvas, _ id: String) -> String? {
        fake.store.values.joined().first { $0.id == id }?.content
    }

    /// A note's edit ends as the other board takes its place.
    func testANoteIsSavedOnItsOwnBoardOnceAnotherIsOpen() async {
        let (fake, book) = await twoBoards()
        let note = edited(book.nodes[4])
        await book.select("two")
        await book.update(note)
        XCTAssertEqual(content(fake, "one-4"), "新")
        XCTAssertEqual(book.nodes, fake.store["two"], "the open board is left alone")
        await book.select("one")
        XCTAssertEqual(book.nodes.first { $0.id == "one-4" }?.content, "新")
    }

    /// What was deleted on purpose is not written again.
    func testADeletedNoteOrBoardIsNotWritten() async {
        let (fake, book) = await twoBoards()
        let (gone, other) = (edited(book.nodes[0]), edited(book.nodes[1]))
        await book.delete([gone.id])
        await book.update(gone)
        XCTAssertEqual(fake.upserts, [])
        await book.deleteBoard("one")
        await book.update(other)
        XCTAssertEqual(fake.upserts, [])
        XCTAssertEqual(book.boardID, "two")
        XCTAssertNil(book.lastError)
    }

    /// The host answers (`failing`: refuses) after board `two` was opened.
    private func finishLate(failing: Bool, _ write: @escaping @MainActor (CanvasBook) async -> Void) async -> (FakeCanvas, CanvasBook) {
        let (fake, book) = await twoBoards()
        let gate = Gate()
        fake.gate = gate
        fake.failNext = failing
        gate.close()
        let writing = Task { await write(book) }
        while !gate.isHolding { await Task.yield() }
        await book.select("two")
        gate.open()
        await writing.value
        return (fake, book)
    }

    func testAWriteThatFinishesLateLeavesTheOpenBoardAlone() async {
        let writes: [(String, @MainActor (CanvasBook) async -> Void)] = [
            ("update", { await $0.update(self.edited($0.nodes[4])) }),
            ("add", { await $0.add(.init(boardId: "", kind: .note, x: 0, y: 0, width: 220, height: 160)) }),
            ("move", { await $0.move([.init(id: "one-0", x: 400, y: 400)]) }),
            ("delete", { await $0.delete(["one-0"]) }),
        ]
        for (name, write) in writes {
            for failing in [false, true] {
                let (fake, book) = await finishLate(failing: failing, write)
                XCTAssertEqual(book.boardID, "two")
                XCTAssertEqual(book.nodes, fake.store["two"], "\(name), failing \(failing)")
                XCTAssertEqual(book.lastError != nil, failing, name)
            }
        }
        let (fake, _) = await finishLate(failing: false, writes[0].1)
        XCTAssertEqual(content(fake, "one-4"), "新")
    }

    /// Until `done`, at most 20 seconds: on a busy machine the first text field
    /// to take the focus can hold the main thread for many.
    private func wait(until done: () -> Bool) async throws {
        for _ in 0..<400 where !done() { try await Task.sleep(for: .milliseconds(50)) }
    }

    /// The real page: a note is being written, letters still composed, when
    /// another board is chosen (or made) in the 画布 menu.
    func testChoosingAnotherBoardSavesTheNoteBeingWritten() async throws {
        for next in ["two", nil] {
            let (fake, book) = await twoBoards()
            let resolver = CanvasResolver(task: { _ in nil }, imported: { _ in nil }, projects: { [] }, allTasks: { [] },
                                          allImported: { [] }, readFile: { _, _ in .success("") })
            let window = NSWindow(contentRect: NSRect(x: -4000, y: -4000, width: 900, height: 600), styleMask: [.titled],
                                  backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = NSHostingView(rootView: CanvasPage(book: book, resolver: resolver, editing: "one-0"))
            defer { window.close() }
            func views(in view: NSView) -> [NSView] { [view] + view.subviews.flatMap(views) }
            func editor() -> NSTextView? {
                views(in: window.contentView!).lazy.compactMap { $0 as? NSTextView }
                    .first { $0.accessibilityIdentifier() == "canvas.note.editor" }
            }
            try await wait { editor() != nil }
            // A moment for the page to finish: it gives the note its text.
            try await Task.sleep(for: .milliseconds(300))
            let view = try XCTUnwrap(editor())
            window.makeFirstResponder(view)
            let here = NSRange(location: NSNotFound, length: 0)
            view.insertText("你", replacementRange: here)
            view.setMarkedText("hao", selectedRange: NSRange(location: 3, length: 0), replacementRange: here)
            if let next { await book.select(next) } else { await book.createBoard(name: nil) }
            try await wait { !fake.upserts.isEmpty }
            // A second save would come in this time.
            try await Task.sleep(for: .milliseconds(300))
            XCTAssertEqual(content(fake, "one-0"), "旧你hao")
            XCTAssertEqual(fake.upserts, ["one-0"], "once")
            XCTAssertNotEqual(book.boardID, "one")
            XCTAssertFalse(book.nodes.contains { $0.boardId == "one" })
        }
    }

    func testWithoutTheCapabilityNothingIsAvailable() async {
        let book = CanvasBook()
        book.attach(client: FakeCanvas(), capabilityEnabled: false)
        await book.load()
        XCTAssertFalse(book.isAvailable)
        XCTAssertTrue(book.boards.isEmpty)
    }
}
