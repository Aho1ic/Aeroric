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
}
