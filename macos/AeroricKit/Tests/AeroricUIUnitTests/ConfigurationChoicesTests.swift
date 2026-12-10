@testable import AeroricUI
import XCTest

/// 2026-12-08: picking an Agent configuration brings back its model and effort.
@MainActor
final class ConfigurationChoicesTests: XCTestCase {
    private var defaults: UserDefaults!

    override func setUp() async throws {
        defaults = UserDefaults(suiteName: "choices-\(UUID().uuidString)")
    }

    private func entry(_ id: String, _ harness: String, models: [String], efforts: [String] = ["low", "high"],
                       title: String = "Magpie") -> SessionConfiguration {
        SessionConfiguration(id: id, version: "1", title: title, agent: harness, model: nil, effort: nil,
                             options: .init(agents: [harness], models: models, efforts: efforts,
                                            permissionModes: ["ask", "full_access"]),
                             requiresModel: true, requiresPermissionIdentity: true)
    }

    func testAConnectionRemembersOneChoiceInEveryHarnessAndCanBeSent() {
        let codex = entry("agent-config:via-codex-9f", "codex", models: ["a", "b"])
        let claude = entry("agent-config:via-claude-9f", "claude", models: ["a", "b"])
        let other = entry("agent-config:via-codex-77", "codex", models: ["x", "y"], title: "Other")
        let all = [codex, claude, other]
        let choices = ConfigurationChoices(defaults: defaults)
        var draft = NewSessionDraft()
        draft.task.prompt = "go"
        draft.pick(codex, choices: choices)
        draft.task.model = "b"
        draft.task.effort = "high"
        draft.selectPermission("full_access")
        choices.note(draft, in: all)

        draft.pick(other, choices: choices)
        XCTAssertEqual(draft.task.model, "x", "nothing remembered: the first model, so it can be sent")
        draft.pick(claude, choices: ConfigurationChoices(defaults: defaults))
        XCTAssertEqual(draft.task.model, "b", "the same connection, opened in another harness, after a restart")
        XCTAssertEqual(draft.task.effort, "high")
        XCTAssertEqual(draft.task.permissionMode, "ask", "full access given to Codex is not handed to Claude")
        XCTAssertEqual(draft.blockingReasons(scope: .project("p"), configurations: all, projectExists: true), [])
    }

    func testAFixedModelWinsUntilItIsNoLongerOffered() {
        let choices = ConfigurationChoices(defaults: defaults)
        let entry = entry("agent-config:via-codex-9f", "codex", models: ["a", "b"])
        var draft = NewSessionDraft()
        draft.pick(entry, choices: choices)
        draft.task.model = "a"
        choices.note(draft, in: [entry])
        choices.fix(model: "b", for: entry)
        draft.pick(entry, choices: choices)
        XCTAssertEqual(draft.task.model, "b")
        let smaller = self.entry("agent-config:via-codex-9f", "codex", models: ["a"])
        draft.pick(smaller, choices: choices)
        XCTAssertEqual(draft.task.model, "a")
    }

    /// Review 1210b: back from Claude Code (no efforts) to Codex, the effort
    /// was empty; the configuration remembers "high".
    func testAnEmptyEffortTakesTheOneThisConfigurationRemembers() {
        let choices = ConfigurationChoices(defaults: defaults)
        let codex = entry("agent-config:via-codex-9f", "codex", models: ["a"])
        let claude = entry("agent-config:via-claude-9f", "claude", models: ["a"], efforts: [])
        var draft = NewSessionDraft()
        draft.pick(codex, choices: choices)
        draft.task.effort = "high"
        choices.note(draft, in: [codex])
        draft.pick(claude, choices: choices)
        draft.task.effort = nil
        draft.selectHarness("codex")
        draft.apply(codex)
        draft.task.effort = nil
        draft.complete(codex, choices: choices)
        XCTAssertEqual(draft.task.effort, "high")
    }

    func testCompletingNeverReplacesAValidChoice() {
        let choices = ConfigurationChoices(defaults: defaults)
        let entry = entry("agent-config:via-codex-9f", "codex", models: ["a", "b"])
        choices.fix(model: "a", for: entry)
        var draft = NewSessionDraft()
        draft.pick(entry, choices: choices)
        draft.task.model = "b"
        draft.complete(entry, choices: choices)
        XCTAssertEqual(draft.task.model, "b")
        draft.task.model = "gone"
        draft.complete(entry, choices: choices)
        XCTAssertEqual(draft.task.model, "a")
    }

    func testSettingsListAConnectionOnce() {
        let rows = ConfigurationDefaultsCard.rows([
            entry("agent-config:via-codex-9f", "codex", models: ["a"]),
            entry("agent-config:via-claude-9f", "claude", models: ["a", "c"]),
        ])
        XCTAssertEqual(rows.map(\.title), ["Magpie"])
        XCTAssertEqual(rows.first?.models, ["a", "c"])
    }
}
