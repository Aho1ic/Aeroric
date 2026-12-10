import AppKit
@testable import AeroricUI
import XCTest

/// 2026-12-10: files and pages named in a session open in the app.
final class MessageLinkTests: XCTestCase {
    func testWhatALinkPointsAt() throws {
        XCTAssertEqual(MessageLink.target(try XCTUnwrap(URL(string: "https://example.com/a"))),
                       .web(try XCTUnwrap(URL(string: "https://example.com/a"))))
        XCTAssertEqual(MessageLink.target(try XCTUnwrap(URL(string: "src/app.swift"))), .file("src/app.swift"))
        XCTAssertEqual(MessageLink.target(URL(fileURLWithPath: "/tmp/a.md")), .file("/tmp/a.md"))
        XCTAssertEqual(MessageLink.target(try XCTUnwrap(MessageLink.fileURL("docs/读我.md:12"))), .file("docs/读我.md:12"))
        XCTAssertNil(MessageLink.target(try XCTUnwrap(URL(string: "mailto:a@b.c"))))
        XCTAssertNil(MessageLink.target(try XCTUnwrap(URL(string: "#top"))))
    }

    func testInlineCodeThatNamesAFile() {
        for path in ["src/main.rs", "Package.swift", "a/b/c.txt:12:4", "./scripts/run.sh", "README.md"] {
            XCTAssertTrue(MessageLink.looksLikePath(path), path)
        }
        for code in ["store.save", "1.2.3", "git status", "https://x.y/z.md", "foo()", "a=b.c", "-v", "obj.method"] {
            XCTAssertFalse(MessageLink.looksLikePath(code), code)
        }
    }

    func testTreePathInsideTheProjectOrALinkedFolder() {
        XCTAssertEqual(MessageLink.treePath("src/a.swift:3", projectPath: "/p", linked: []), "src/a.swift")
        XCTAssertEqual(MessageLink.treePath("./src/a.swift", projectPath: "/p", linked: []), "src/a.swift")
        XCTAssertEqual(MessageLink.treePath("/p/src/a.swift", projectPath: "/p/", linked: []), "src/a.swift")
        XCTAssertEqual(MessageLink.treePath("/l/x.md", projectPath: "/p", linked: ["/l"]),
                       LinkedFolderPath.node(folder: "/l", relative: "x.md"))
        XCTAssertNil(MessageLink.treePath("/elsewhere/x.md", projectPath: "/p", linked: []))
        XCTAssertNil(MessageLink.treePath("../up.md", projectPath: "/p", linked: []))
    }

    func testMessagesLinkFileNamesAndBareAddresses() {
        let text = MarkdownAttributed.build("看 `src/a.swift` 和 https://example.com 以及 `store.save`", size: 13)
        var links: [String] = []
        text.enumerateAttribute(.link, in: NSRange(location: 0, length: text.length)) { value, _, _ in
            if let url = value as? URL { links.append(url.absoluteString) }
        }
        XCTAssertEqual(links.count, 2, "\(links)")
        XCTAssertTrue(links.contains("https://example.com"))
        XCTAssertTrue(links.contains { $0.hasPrefix("aeroric-file:") })
    }

    func testRemoteProjectPathsCopyTheirFolder() {
        XCTAssertEqual(ProjectSidebar.absolutePath("ssh://ABC/home/me"), "/home/me")
        XCTAssertEqual(ProjectSidebar.absolutePath("/Users/me/p"), "/Users/me/p")
    }
}
