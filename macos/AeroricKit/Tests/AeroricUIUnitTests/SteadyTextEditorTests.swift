@testable import AeroricUI
import AppKit
import SwiftUI
import XCTest

/// 2026-12-08: the candidates of an input method vanished while typing fast.
/// Each test composes in a real text view inside an offscreen window.
@MainActor
final class SteadyTextEditorTests: XCTestCase {
    private final class Page: ObservableObject {
        @Published var text = ""
        @Published var redraws = 0
    }

    private struct Composer: View {
        @ObservedObject var page: Page
        var body: some View {
            VStack {
                Text("\(page.redraws)")
                ComposerCard(text: $page.text, placeholder: "写点什么", sendState: .ready, identifierPrefix: "t",
                             onSend: {}) { Text("\(page.redraws)") }
            }
            .frame(width: 400, height: CGFloat(200 + page.redraws))
        }
    }

    private var window: NSWindow!
    private var page: Page!
    private var view: SteadyTextView!
    private let here = NSRange(location: NSNotFound, length: 0)

    override func setUp() async throws {
        page = Page()
        window = NSWindow(contentRect: NSRect(x: -4000, y: -4000, width: 400, height: 260), styleMask: [.titled],
                          backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: Composer(page: page))
        spin(0.2)
        view = try XCTUnwrap(Self.find(window.contentView!))
        window.makeFirstResponder(view)
    }

    override func tearDown() async throws { window.close() }

    private static func find(_ view: NSView) -> SteadyTextView? {
        (view as? SteadyTextView) ?? view.subviews.lazy.compactMap(find).first
    }

    private func spin(_ seconds: Double) { RunLoop.main.run(until: Date().addingTimeInterval(seconds)) }

    private func compose(_ letters: String) {
        view.setMarkedText(letters, selectedRange: NSRange(location: letters.count, length: 0), replacementRange: here)
    }

    func testANextWordStartedRightAfterAPickKeepsItsCandidates() {
        compose("ni")
        view.insertText("你", replacementRange: here)
        spin(0.04)
        compose("h")
        spin(0.04)
        compose("hao")
        spin(0.4)
        XCTAssertTrue(view.hasMarkedText(), "the composition survives the hand-over")
        XCTAssertEqual(view.string, "你hao")
        XCTAssertEqual(page.text, "你", "letters being composed are not text yet")
        view.insertText("好", replacementRange: here)
        spin(0.3)
        XCTAssertEqual(page.text, "你", "2026-12-09: a picked word waits for a pause")
        spin(1.2)
        XCTAssertEqual(page.text, "你好")
    }

    /// 2026-12-09: the page hears at once only what it shows at once.
    func testWhatThePageShowsAtOnceIsHandedOverAtOnce() {
        XCTAssertTrue(ComposerCard<EmptyView>.handsOverNow(from: "", to: "你"), "the send button")
        XCTAssertTrue(ComposerCard<EmptyView>.handsOverNow(from: "你", to: ""))
        XCTAssertTrue(ComposerCard<EmptyView>.handsOverNow(from: "/", to: "/pl"), "the command list")
        XCTAssertTrue(ComposerCard<EmptyView>.handsOverNow(from: "看 @", to: "看 @任务"), "the task list")
        XCTAssertTrue(ComposerCard<EmptyView>.handsOverNow(from: "交给 #rev", to: "交给 #rev "), "a list closing")
        XCTAssertFalse(ComposerCard<EmptyView>.handsOverNow(from: "你", to: "你好"))
        XCTAssertFalse(ComposerCard<EmptyView>.handsOverNow(from: "a@b.c 你", to: "a@b.c 你好"))
    }

    /// 2026-12-09: built-in feature words share one colour.
    func testBuiltinWordsAreFound() {
        let words = BuiltinSkillBook.callWords(["brainstorming", "tdd"])
        let text = "$brainstorming 先想清楚，再 /aeroric:tdd，别动 $other 和 a$tdd"
        let found = SteadyTextView.builtinRanges(in: text, builtins: words).map { (text as NSString).substring(with: $0) }
        XCTAssertEqual(found, ["$brainstorming", "/aeroric:tdd"])
        XCTAssertTrue(SteadyTextView.builtinRanges(in: "/tdd", builtins: []).isEmpty)
    }

    func testTheBoxGrowsWithItsLines() throws {
        let card = try XCTUnwrap(view.enclosingScrollView)
        let one = card.frame.height
        view.insertText("一\n二\n三\n四", replacementRange: here)
        spin(0.3)
        XCTAssertEqual(view.lineCount(), 4)
        XCTAssertGreaterThan(card.frame.height, one + 30, "taller by three lines")
        view.selectAll(nil)
        view.insertText("", replacementRange: here)
        spin(0.3)
        XCTAssertEqual(card.frame.height, one, accuracy: 1)
    }

    func testARedrawOfThePageDoesNotTouchTheComposition() {
        view.insertText("你", replacementRange: here)
        spin(0.3)
        compose("hao")
        for _ in 0..<5 { page.redraws += 1; spin(0.03) }
        XCTAssertTrue(view.hasMarkedText())
        XCTAssertEqual(view.string, "你hao")
    }

    func testAChangeFromOutsideReplacesTheText() {
        view.insertText("草稿", replacementRange: here)
        spin(0.3)
        page.text = ""
        spin(0.1)
        XCTAssertEqual(view.string, "")
        page.text = "/plan "
        spin(0.1)
        XCTAssertEqual(view.string, "/plan ")
    }
}
