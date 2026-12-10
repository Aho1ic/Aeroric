@testable import AeroricUI
import XCTest

/// 2026-11-02: an unsent new-session page and the last choices survive a restart.
final class NewSessionMemoTests: XCTestCase {
    func testAnUnsentPageComesBackAndASendingOneDoesNot() throws {
        var book = NewSessionDraftBook()
        book.open(.project("p1"))
        book.edit(.project("p1")) {
            $0.selectHarness("codex")
            $0.task.model = "gpt-6"
            $0.task.effort = "high"
            $0.selectPermission("plan")
            $0.task.prompt = "修好超时"
        }
        book.open(.project("p2"))
        book.edit(.project("p2")) { $0.task.prompt = "正在发" }
        _ = book.begin(.project("p2"))

        let data = try JSONEncoder().encode(book.memos)
        var next = NewSessionDraftBook()
        next.restore(try JSONDecoder().decode(NewSessionMemos.self, from: data))
        let back = try XCTUnwrap(next[.project("p1")])
        XCTAssertEqual(back.task.prompt, "修好超时")
        XCTAssertEqual(back.task.model, "gpt-6")
        XCTAssertEqual(back.task.effort, "high")
        XCTAssertEqual(back.task.permissionMode, "plan")
        XCTAssertEqual(back.selectedHarness, "codex")
        XCTAssertNotEqual(back.submissionID, NewSessionDraft.placeholderID)
        XCTAssertNil(next[.project("p2")], "a page that was sending is not brought back")
    }

    private func entry(_ id: String, _ harness: String, title: String? = nil, version: String = "1",
                       models: [String] = ["gpt-6", "glm-5"], efforts: [String] = ["low", "high"],
                       modes: [String] = ["ask", "full_access"]) -> SessionConfiguration {
        SessionConfiguration(id: id, version: version, title: title ?? id, agent: harness, model: models.first,
                             effort: efforts.first,
                             options: .init(agents: [harness], models: models, efforts: efforts, permissionModes: modes),
                             harness: harness)
    }

    /// 1123: switching harness keeps the choices, in the new harness's terms.
    func testSwitchingHarnessCarriesTheChoicesOver() {
        let catalogue = [
            entry("codex", "codex"), entry("claude", "claude"),
            entry("agent-config:via-codex-0123", "codex"), entry("agent-config:via-claude-0123", "claude"),
            entry("agent-config:via-claude-9999", "claude"),
            entry("agent-config:mine", "codex", title: "GPT 5.5 · Codex"),
            entry("agent-config:mine-c", "claude", title: "GPT 5.5 · Claude", efforts: []),
        ]
        var draft = NewSessionDraft()
        draft.switchHarness("codex", configurations: catalogue)
        draft.apply(catalogue[2])
        draft.task.model = "glm-5"
        draft.task.effort = "high"
        draft.selectPermission("full_access")
        draft.switchHarness("claude", configurations: catalogue)
        XCTAssertEqual(draft.configurationID, "agent-config:via-claude-0123", "the same connection")
        XCTAssertEqual(draft.task.agent, "claude")
        XCTAssertEqual(draft.task.model, "glm-5")
        XCTAssertEqual(draft.task.effort, "high")
        XCTAssertEqual(draft.task.permissionMode, "full_access")
        XCTAssertTrue(draft.blockingReasons(scope: .project("p"), configurations: catalogue, projectExists: true)
            .allSatisfy { !$0.contains("权限") })
        draft.switchHarness("codex", configurations: catalogue)
        XCTAssertEqual(draft.configurationID, "agent-config:via-codex-0123")

        draft.apply(catalogue[5])
        draft.task.effort = "high"
        draft.switchHarness("claude", configurations: catalogue)
        XCTAssertEqual(draft.configurationID, "agent-config:mine-c", "the same name")
        XCTAssertEqual(draft.task.effort, nil, "an effort the entry does not offer is not kept")
        // Review 1124b: back on Codex the effort chosen there returns, not the entry's default.
        draft.switchHarness("codex", configurations: catalogue)
        XCTAssertEqual(draft.configurationID, "agent-config:mine")
        XCTAssertEqual(draft.task.effort, "high")
        XCTAssertNil(draft.heldEffort)

        draft.apply(catalogue[0])
        draft.switchHarness("claude", configurations: catalogue)
        XCTAssertEqual(draft.configurationID, "claude", "own login for own login")
    }

    /// 1123: choices are the project's as soon as they are made; a page
    /// opened before the saved ones are read back yields to them.
    func testChoicesAreRememberedWhenMadeAndSurviveARestart() throws {
        var book = NewSessionDraftBook()
        book.open(.project("p1"))
        book.edit(.project("p1")) {
            $0.switchHarness("claude", configurations: [self.entry("claude", "claude")])
            $0.task.model = "glm-5"
            $0.selectPermission("full_access")
        }
        let data = try JSONEncoder().encode(book.memos)
        let memos = try JSONDecoder().decode(NewSessionMemos.self, from: data)
        XCTAssertEqual(memos.preferences["p1"]?.model, "glm-5", "kept without sending")

        var next = NewSessionDraftBook()
        next.open(.project("p1"))
        next.open(.project("p2"))
        next.restore(memos)
        XCTAssertEqual(next[.project("p1")]?.task.model, "glm-5", "an untouched page takes the saved one")
        XCTAssertEqual(next[.project("p1")]?.selectedHarness, "claude")

        var sent = NewSessionDraftBook()
        sent.restore(memos)
        sent.edit(.project("p1")) { $0.task.prompt = "go" }
        let begun = try XCTUnwrap(sent.begin(.project("p1")))
        XCTAssertTrue(sent.acknowledge(.project("p1"), submissionID: begun.submissionID))
        sent.open(.project("p1"))
        XCTAssertEqual(sent[.project("p1")]?.task.model, "glm-5", "the next new session opens with them")
        XCTAssertEqual(sent[.project("p1")]?.task.permissionMode, "full_access")
        XCTAssertEqual(sent[.project("p1")]?.task.prompt, "")
    }

    /// 2026-12-09 (user): what was picked by hand on a new-session page is
    /// never replaced by a project's memory or the defaults: another
    /// project, a new one, a page opened before, and after a restart.
    func testTheLatestChoiceByHandWinsEverywhere() throws {
        var book = NewSessionDraftBook()
        book.edit(.project("old")) {
            $0.switchHarness("codex", configurations: [self.entry("codex", "codex")])
            $0.task.model = "gpt-6.2-sol"
            $0.recipeID = "old-recipe"
        }
        book.edit(.project("p1")) {
            $0.switchHarness("claude", configurations: [self.entry("claude", "claude")])
            $0.task.model = "glm-5"
            $0.task.effort = "high"
        }
        book.open(.project("new"))
        XCTAssertEqual(book[.project("new")]?.selectedHarness, "claude")
        XCTAssertEqual(book[.project("new")]?.task.model, "glm-5")
        XCTAssertEqual(book[.project("new")]?.task.effort, "high")
        book.open(.global)
        XCTAssertEqual(book[.global]?.selectedHarness, "claude", "the page without a project too")
        book.open(.project("old"))
        XCTAssertEqual(book[.project("old")]?.selectedHarness, "claude", "a page opened before takes it too")
        XCTAssertEqual(book[.project("old")]?.recipeID, "old-recipe", "a recipe stays with its project")
        book.edit(.project("new")) { $0.task.prompt = "hi" }
        book.edit(.project("new")) { $0.task.model = "gpt-6" }
        book.open(.project("p1"))
        XCTAssertEqual(book[.project("p1")]?.task.model, "gpt-6", "the newest pick, wherever it was made")

        let memos = try JSONDecoder().decode(NewSessionMemos.self, from: JSONEncoder().encode(book.memos))
        var next = NewSessionDraftBook()
        next.open(.project("later"))
        next.restore(memos)
        XCTAssertEqual(next[.project("later")]?.selectedHarness, "claude", "and after a restart")
        XCTAssertEqual(next[.project("later")]?.task.model, "gpt-6")
        XCTAssertEqual(next[.project("new")]?.task.prompt, "hi", "a saved page keeps its words")
    }

    /// Review 1209b V2 c: the host's version of an entry names the project, so
    /// going back to a project must not bring another project's version.
    func testEachProjectKeepsItsOwnVersionOfTheSameChoice() {
        var book = NewSessionDraftBook()
        book.edit(.project("p1")) {
            $0.switchHarness("claude", configurations: [self.entry("magpie", "claude", version: "p1v")])
            $0.task.model = "glm-5"
        }
        book.open(.project("p2"))
        XCTAssertEqual(book[.project("p2")]?.configurationID, "magpie")
        // The page brings it to p2's version; that is not a new choice.
        book.edit(.project("p2")) { $0.refresh(from: [self.entry("magpie", "claude", version: "p2v")]) }
        XCTAssertEqual(book[.project("p2")]?.configurationVersion, "p2v")
        book.open(.project("p1"))
        XCTAssertEqual(book[.project("p1")]?.configurationVersion, "p1v", "p1 keeps its own version")
        XCTAssertEqual(book[.project("p1")]?.task.model, "glm-5")

        book.edit(.project("p2")) { $0.task.model = "gpt-6" }
        book.open(.project("p1"))
        XCTAssertEqual(book[.project("p1")]?.task.model, "gpt-6", "a real change still carries over")
        XCTAssertEqual(book[.project("p1")]?.configurationVersion, "p1v")
    }

    /// Review 1209c: after a send, the page left on screen fills the
    /// placeholder with the defaults; that must not become the latest choice.
    func testThePageLeftAfterASendDoesNotChooseForYou() throws {
        var book = NewSessionDraftBook()
        book.edit(.project("p1")) {
            $0.switchHarness("claude", configurations: [self.entry("magpie", "claude")])
            $0.task.model = "glm-5"
            $0.task.prompt = "go"
        }
        let sent = try XCTUnwrap(book.begin(.project("p1")))
        XCTAssertTrue(book.acknowledge(.project("p1"), submissionID: sent.submissionID))
        var stray = NewSessionDraft.placeholder
        stray.switchHarness("codex", configurations: [entry("codex", "codex")])
        book.edit(.project("p1")) { $0 = stray }
        XCTAssertEqual(book[.project("p1")]?.selectedHarness, "claude", "the next page keeps the choice")
        book.open(.project("p2"))
        XCTAssertEqual(book[.project("p2")]?.selectedHarness, "claude")
        XCTAssertEqual(book[.project("p2")]?.task.model, "glm-5")
    }

    /// Review 1210a: the page without a project, opened before, wrote back
    /// what it still held (only its version moved) right after it was given
    /// the latest choice, and its old Harness became the latest everywhere.
    func testAPageWritingBackWhatItHeldKeepsTheLatestChoice() throws {
        var book = NewSessionDraftBook()
        book.edit(.global) { $0.switchHarness("omp", configurations: [self.entry("magpie-omp", "omp")]) }
        let held = try XCTUnwrap(book[.global])
        book.edit(.project("p1")) {
            $0.switchHarness("codex", configurations: [self.entry("magpie-codex", "codex")])
            $0.task.effort = "high"
        }
        var stale = held
        stale.configurationVersion = "2"
        book.edit(.global) { $0 = stale }
        XCTAssertEqual(book[.global]?.selectedHarness, "codex")
        book.open(.project("p2"))
        XCTAssertEqual(book[.project("p2")]?.selectedHarness, "codex", "the latest stays the one chosen by hand")
        XCTAssertEqual(book[.project("p2")]?.task.effort, "high")

        // A real choice made on such a page still counts.
        var chosen = try XCTUnwrap(book[.project("p1")])
        book.edit(.project("p2")) { $0.switchHarness("claude", configurations: [self.entry("magpie-claude", "claude")]) }
        chosen.switchHarness("omp", configurations: [entry("magpie-omp", "omp")])
        book.edit(.project("p1")) { $0 = chosen }
        XCTAssertEqual(book[.project("p1")]?.selectedHarness, "omp")
    }

    func testANewerVersionOfTheChosenEntryIsTakenQuietly() {
        var draft = NewSessionDraft()
        draft.switchHarness("codex", configurations: [entry("agent-config:x", "codex")])
        draft.task.model = "glm-5"
        draft.refresh(from: [entry("agent-config:x", "codex", version: "2")])
        XCTAssertEqual(draft.configurationVersion, "2")
        XCTAssertEqual(draft.task.model, "glm-5")
    }

    func testSlashOffersOnlyWhatWorksBeforeASession() {
        XCTAssertEqual(SlashCommand.newSessionSuggestions(for: "/", harness: "claude").map(\.command),
                       ["/记住", "/plan", "/goal"])
        XCTAssertEqual(SlashCommand.newSessionSuggestions(for: "/pl", harness: "claude").map(\.command), ["/plan"])
        XCTAssertTrue(SlashCommand.newSessionSuggestions(for: "/记住 x", harness: "claude").isEmpty)
        XCTAssertFalse(SlashCommand.newSessionSuggestions(for: "/goal", harness: "codex")[0].enabled)
    }
}
