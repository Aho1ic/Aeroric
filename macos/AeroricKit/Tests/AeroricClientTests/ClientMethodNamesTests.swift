import Foundation
import XCTest

/// A5 (2026-11-17): every RPC method the Swift clients name must be one the host
/// has. The notebook client had called `notebook.rag.search`, `notebook.sync.run`, …
/// for months while the host registered `notebook.rag_search`, `notebook.sync_run`,
/// so each call came back "method not found".
///
/// 2026-12-22: the Mac's names are checked against the published list
/// (`methods.schema.json`, which a host test keeps equal to what the host
/// registers). The phone talks to the remote plane, whose own names are not in
/// it, so its calls are still looked up in the Rust sources.
final class ClientMethodNamesTests: XCTestCase {
    private static let repoRoot: URL = {
        var url = URL(fileURLWithPath: #filePath)
        // file -> AeroricClientTests -> Tests -> AeroricKit -> macos -> repo root
        for _ in 0..<5 { url.deleteLastPathComponent() }
        return url
    }()

    /// Capability and approval-kind names: dotted like a method, starting with a
    /// service's word, and never sent as one.
    private static let notMethods: Set<String> = [
        "agentConnections.legacyCleanup", "browser.commit", "browser.site", "computer.app",
        "computer.commit", "computer.foreground", "power.keepAwake", "session.live", "terminal.replay",
    ]

    /// Methods the app names although its own host does not offer them; each
    /// call would come back UNSUPPORTED_CAPABILITY. A new one needs a reason.
    private static let notOfferedByTheAppsHost: Set<String> = [
        "adapters.capabilities", "session.control",
        "maintenance.generate_weekly_report", "maintenance.get_notifications",
        "maintenance.get_pending_release_update", "maintenance.mark_all_notifications_read",
        "maintenance.mark_notification_read", "maintenance.prepare_release_update",
    ]

    private static let dotted = #""([A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z0-9_]+)+)""#

    /// Functions that take a method name first.
    private static let calls = #"\b(?:request|call|requestRaw|stream|subscribe|mutate|act|all|"#
        + #"memoryCall|memoryAction|delegationAction|reviewAction|skillAction)\(\s*"([^"\\]+)""#

    /// Files under `relative` (recursively) with the extension.
    private func files(_ relative: String, ext: String) -> [URL] {
        let root = Self.repoRoot.appendingPathComponent(relative)
        guard let walker = FileManager.default.enumerator(at: root, includingPropertiesForKeys: nil) else {
            return []
        }
        return walker.compactMap { $0 as? URL }.filter { $0.pathExtension == ext }
    }

    private func matches(_ pattern: String, in text: String) -> [String] {
        guard let regex = try? NSRegularExpression(pattern: pattern) else { return [] }
        let range = NSRange(text.startIndex..., in: text)
        return regex.matches(in: text, range: range).compactMap { match in
            Range(match.range(at: 1), in: text).map { String(text[$0]) }
        }
    }

    /// The first group of `pattern` in every Swift file under `roots`.
    private func names(_ pattern: String, under roots: [String]) throws -> [(name: String, file: String)] {
        try roots.flatMap { files($0, ext: "swift") }.flatMap { file in
            matches(pattern, in: try String(contentsOf: file, encoding: .utf8))
                .map { ($0, file.lastPathComponent) }
        }
    }

    /// The published methods: name -> `product` or `injected`.
    private func published() throws -> [String: String] {
        struct Document: Decodable {
            struct Row: Decodable { let name: String, offered: String }
            let methods: [Row]
        }
        let url = Self.repoRoot.appendingPathComponent("contracts/native/v1/methods.schema.json")
        let document = try JSONDecoder().decode(Document.self, from: Data(contentsOf: url))
        return Dictionary(uniqueKeysWithValues: document.methods.map { ($0.name, $0.offered) })
    }

    /// Dotted string literals in the Rust crates: registered names, `*_METHOD`
    /// constants, `service_ctx!` names.
    private func rustNames() throws -> Set<String> {
        var names = Set<String>()
        let crates = Self.repoRoot.appendingPathComponent("core/crates")
        for crate in try FileManager.default.contentsOfDirectory(atPath: crates.path) {
            for file in files("core/crates/\(crate)/src", ext: "rs") {
                names.formUnion(matches(Self.dotted, in: try String(contentsOf: file, encoding: .utf8)))
            }
        }
        return names
    }

    private func assertNone(_ unknown: [(name: String, file: String)], line: UInt = #line) {
        let lines = Set(unknown.map { "\($0.name)（\($0.file)）" }).sorted()
        XCTAssertTrue(lines.isEmpty, "宿主没有这些方法名：\n" + lines.joined(separator: "\n"), line: line)
    }

    /// Every name handed to a call, in the package and in the app. Interpolated
    /// names (`"discussion.\(action)"`) are skipped.
    func testEveryMethodTheMacCallsIsPublished() throws {
        let methods = try published()
        let calls = try names(Self.calls, under: ["macos/AeroricKit/Sources", "macos/AeroricApp/Sources"])
            .filter { $0.name.contains(".") }
        // The scan itself found something: a moved directory must not pass silently.
        XCTAssertGreaterThan(methods.count, 500, "methods.schema.json holds too few methods")
        XCTAssertGreaterThan(calls.count, 400, "Swift client calls not found")
        XCTAssertTrue(calls.contains { $0.file == "LiveSessions.swift" }, "the app's calls are not read")
        assertNone(calls.filter { methods[$0.name] == nil })
    }

    /// In the client and protocol modules a dotted literal that starts with a
    /// service's word is a method wherever it stands: a constant, a table, one
    /// side of a `? :`.
    func testEveryMethodNameInTheClientModulesIsPublished() throws {
        let methods = try published()
        let services = Set(methods.keys.filter { $0.contains(".") }.map { $0.prefix { $0 != "." } })
        let named = try names(Self.dotted, under: [
            "macos/AeroricKit/Sources/AeroricClient", "macos/AeroricKit/Sources/AeroricProtocol",
        ]).filter { services.contains($0.name.prefix { $0 != "." }) }
        XCTAssertGreaterThan(named.count, 350, "Swift client names not found")
        assertNone(named.filter { methods[$0.name] == nil && !Self.notMethods.contains($0.name) })
        XCTAssertTrue(Self.notMethods.isDisjoint(with: methods.keys), "one of the exceptions is a method now")

        let missing = Set(named.map(\.name).filter { methods[$0].map { $0 != "product" } ?? false })
        XCTAssertEqual(missing, Self.notOfferedByTheAppsHost)
    }

    func testEveryMethodThePhoneCallsIsSpelledInRust() throws {
        let rust = try rustNames()
        let calls = try names(Self.calls, under: ["ios/AeroricCompanionKit/Sources"])
            .filter { $0.name.contains(".") }
        XCTAssertGreaterThan(rust.count, 500, "Rust sources not found under \(Self.repoRoot.path)")
        XCTAssertTrue(rust.contains("notebook.rag_search"))
        XCTAssertFalse(calls.isEmpty, "the phone's calls are not read")
        assertNone(calls.filter { !rust.contains($0.name) })
    }
}
