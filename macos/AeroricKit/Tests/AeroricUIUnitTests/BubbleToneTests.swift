@testable import AeroricUI
import XCTest

/// 2026-12-10: the colour of the person's own messages (外观 › 我的消息颜色).
final class BubbleToneTests: XCTestCase {
    func testPresetsAreReadableInTheirOwnAppearance() {
        for tone in BubbleTone.allCases {
            XCTAssertTrue(BubbleTone.readable(tone.preset(dark: false), dark: false), "\(tone) light")
            XCTAssertTrue(BubbleTone.readable(tone.preset(dark: true), dark: true), "\(tone) dark")
        }
    }

    func testTheDefaultIsSky() {
        XCTAssertEqual(BubbleTone.pair(raw: "", customLight: "", customDark: "", dark: false),
                       BubbleTone.sky.preset(dark: false))
    }

    func testCustomColoursAndTheirFallback() {
        let pair = BubbleTone.pair(raw: "custom", customLight: "#ABCDEF", customDark: "", dark: false)
        XCTAssertEqual(pair.start, 0xABCDEF)
        XCTAssertEqual(BubbleTone.pair(raw: "custom", customLight: "", customDark: "oops", dark: true),
                       BubbleTone.sky.preset(dark: true), "an unreadable value falls back")
        XCTAssertFalse(BubbleTone.readable(.init(start: 0xEEEEEE, end: 0xEEEEEE), dark: true))
    }

    func testHexRoundTripsAndMixing() {
        XCTAssertEqual(BubbleTone.string(0x0A0B0C), "#0A0B0C")
        XCTAssertEqual(BubbleTone.hex("#0a0b0c"), 0x0A0B0C)
        XCTAssertEqual(BubbleTone.hex(of: BubbleTone.color(0x123456)), 0x123456)
        XCTAssertEqual(BubbleTone.mix(0x000000, 1), 0xFFFFFF)
        XCTAssertEqual(BubbleTone.mix(0xFFFFFF, -1), 0x000000)
    }
}

/// 2026-12-10: the harness running mark at the head of a moving work line.
final class HarnessRunningMarkTests: XCTestCase {
    func testTheCometLapsAndTheLogoBreathes() {
        let start = HarnessRunningMark.pose(at: 0)
        XCTAssertEqual(start.angle, 0, accuracy: 0.001)
        let half = HarnessRunningMark.pose(at: HarnessRunningMark.lap / 2)
        XCTAssertEqual(half.angle, 180, accuracy: 0.5)
        let lapped = HarnessRunningMark.pose(at: HarnessRunningMark.lap * 3)
        XCTAssertEqual(lapped.angle.truncatingRemainder(dividingBy: 360), 0, accuracy: 0.5)
        for step in 0..<40 {
            let scale = HarnessRunningMark.pose(at: Double(step) * 0.1).scale
            XCTAssertTrue((0.86...1.0).contains(scale), "\(scale)")
        }
    }
}
