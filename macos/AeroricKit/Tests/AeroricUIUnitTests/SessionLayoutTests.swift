@testable import AeroricUI
import SwiftUI
import XCTest

/// E: where messages sit and what the session card and the loader rest on.
final class SessionLayoutTests: XCTestCase {
    func testTheUsersBubbleHugsTheRightEdgeAndAgentProseTheLeft() {
        XCTAssertEqual(MessageBubble.alignment(role: "user"), .trailing)
        XCTAssertEqual(MessageBubble.alignment(role: "assistant"), .leading)
        XCTAssertEqual(MessageBubble.userWidthRatio, 0.70)
    }

    /// 2026-12-08: 会话信息 is a card with a context meter.
    func testTheContextMeterNeedsBothNumbersAndStopsAtFull() {
        XCTAssertNil(SessionInfoCard.contextShare(used: 10, limit: nil))
        XCTAssertNil(SessionInfoCard.contextShare(used: 10, limit: 0))
        XCTAssertEqual(SessionInfoCard.contextShare(used: 50, limit: 200), 0.25)
        XCTAssertEqual(SessionInfoCard.contextShare(used: 300, limit: 200), 1)
    }

    func testEveryHarnessHasItsOwnSpirit() {
        XCTAssertEqual(Set(["codex", "claude", "dsh", "omp"].map { SpriteKind(agent: $0) }).count, 4)
        XCTAssertEqual(SpriteKind(agent: "claude_gpt55"), .bloom)
    }

    /// The loader morphs ribbon → drop → ribbon: Core Animation needs the
    /// same curves in every key shape, and the loop must close.
    func testTheLoadersKeyShapesMatch() {
        for ribbon in RibbonGeometry.ribbons {
            let shapes = RibbonGeometry.keyShapes(ribbon)
            XCTAssertEqual(shapes.count, RibbonGeometry.times.count)
            XCTAssertEqual(Set(shapes.map(\.count)), [ribbon.points.count])
            XCTAssertEqual(shapes.first, shapes.last)
        }
    }
}
