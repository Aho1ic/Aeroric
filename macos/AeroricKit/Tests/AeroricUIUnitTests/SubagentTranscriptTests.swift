@testable import AeroricUI
import XCTest

final class SubagentTranscriptTests: XCTestCase {
    /// 2026-12-11: a native subagent's record reads as its task, one line per
    /// tool it ran, and its answer.
    func testRowsAreTheTaskToolsAndAnswer() {
        let messages = [
            SessionMessage(role: "user", content: [.text(text: "查 Thunderbird 上游")]),
            SessionMessage(role: "assistant", content: [
                .thinking(thinking: "想一想"),
                .toolUse(id: "t1", name: "Bash", input: #"{"command":"gh issue list\n--limit 5"}"#),
                .toolUse(id: "t2", name: "Read", input: #"{"file_path":"/a/b.rs"}"#),
            ]),
            SessionMessage(role: "user", content: [
                .toolResult(id: "t1", output: "ok"),
                .toolResult(id: "t2", output: "no such file", failed: true),
            ]),
            SessionMessage(role: "assistant", content: [.text(text: "找到 3 处\n")]),
        ]
        let rows = SubagentTranscriptRow.rows(messages)
        XCTAssertEqual(rows.map(\.kind), [.ask, .tool(failed: false), .tool(failed: true), .answer])
        XCTAssertEqual(rows[1].text, "Bash · gh issue list --limit 5")
        XCTAssertEqual(rows[2].text, "Read · /a/b.rs")
        XCTAssertEqual(rows[3].text, "找到 3 处")
    }
}
