import AeroricProtocol
@testable import AeroricUI
import XCTest

private let packsListed: JSONValue = .object([
    "packs": .array([.object([
        "pack": .object([
            "id": .string("github"), "name": .string("github"), "confirmed": .bool(true), "enabled": .bool(true),
            "source": .object(["kind": .string("local"), "origin": .string("aeroric")]),
            "mcpServers": .array([.object([
                "name": .string("github"), "command": .string("gh-mcp"), "args": .array([.string("--stdio")]),
                "env": .object(["GH_TOKEN": .string(LivePackServer.mask), "GH_HOST": .string("github.com")]),
            ])]),
        ]),
        "trusted": .bool(true),
        "places": .array([
            .object(["place": .string("Claude"), "items": .array([.object([
                "kind": .string("mcpServer"), "name": .string("github"), "ready": .bool(true),
                "basis": .string("已写进本次启动的 MCP 配置（--mcp-config）"),
            ])])]),
            .object(["place": .string("DSH"), "items": .array([.object([
                "kind": .string("hook"), "name": .string("sessionStart"), "ready": .bool(false),
                "basis": .string("DSH 没有事件处理的入口"),
            ])])]),
        ]),
    ])]),
    "broken": .array([.object(["folder": .string("bad"), "reason": .string("pack.json 不是有效的能力包清单")])]),
])

/// H6 step 3 (2026-11-21): the packs behind 扩展 → MCP 服务器 and 插件.
@MainActor
final class CapabilityPacksTests: XCTestCase {
    func testTheListReadsAsThePageShowsIt() {
        let overview = LivePackOverview.decode(packsListed)
        XCTAssertEqual(overview.packs.count, 1)
        let view = overview.packs[0]
        XCTAssertTrue(view.trusted)
        XCTAssertTrue(view.pack.isOwnServer)
        XCTAssertEqual(view.pack.servers[0].args, ["--stdio"])
        XCTAssertEqual(PackText.contents(view.pack), "1 个 MCP 服务器")
        XCTAssertEqual(PackText.source(view.pack), "你添加的")
        XCTAssertEqual(view.places.map(PackText.place), ["Claude：1/1 项可用", "DSH：0/1 项可用"])
        XCTAssertEqual(PackText.item(view.places[1].items[0]), "Hook sessionStart：DSH 没有事件处理的入口")
        XCTAssertEqual(overview.broken.first?.folder, "bad")

        let imported = LivePack(id: "team", name: "团队包", sourceKind: "local", sourceOrigin: "/Users/me/team",
                                revision: "r1", confirmed: false, skills: ["a", "b"], commands: ["c"],
                                hooks: [LivePackHook(event: "stop", command: "say done")])
        XCTAssertEqual(PackText.source(imported), "从 /Users/me/team 导入 · 版本 r1")
        XCTAssertEqual(PackText.contents(imported), "2 个技能 · 1 个命令 · 1 个 Hook")
        XCTAssertFalse(imported.isOwnServer)
        XCTAssertEqual(PackText.contents(LivePack(id: "e", name: "e")), "空包")
    }

    /// The form reads args and env by lines; an edit keeps masked values as they are.
    func testTheServerFormMakesAServer() {
        var draft = PackServerDraft()
        XCTAssertFalse(draft.ready)
        draft.name = " github "
        draft.command = " npx "
        draft.args = "-y\n\n@modelcontextprotocol/server-github\n--root=/Users/me/My Notes\n"
        draft.env = "GH_TOKEN=abc=def\n\n GH_HOST = github.com"
        XCTAssertTrue(draft.ready)
        let server = draft.server
        XCTAssertEqual(server.name, "github")
        XCTAssertEqual(server.command, "npx")
        XCTAssertEqual(server.args, ["-y", "@modelcontextprotocol/server-github", "--root=/Users/me/My Notes"])
        XCTAssertEqual(server.env, ["GH_TOKEN": "abc=def", "GH_HOST": " github.com"])

        let editing = PackServerDraft(LivePackOverview.decode(packsListed).packs[0].pack.servers[0])
        XCTAssertTrue(editing.editing)
        XCTAssertEqual(editing.env, "GH_HOST=github.com\nGH_TOKEN=\(LivePackServer.mask)")
        XCTAssertEqual(editing.server.env["GH_TOKEN"], LivePackServer.mask, "sent back masked, kept by the host")
        XCTAssertEqual(server.json["args"]?.arrayValue?.count, 3)
    }

    /// A line that cannot be read, and a key that would be lost, are said
    /// before saving: nothing is dropped while the form reports success.
    func testTheEnvironmentBoxSaysWhatItCannotSave() {
        let token = LivePackServer.mask
        var draft = PackServerDraft(LivePackServer(name: "gh", command: "gh", env: ["GITHUB_TOKEN": token, "NOTE": "a • b"]))
        XCTAssertNil(draft.envProblem)
        func problem(_ env: String) -> String? { draft.env = env; return draft.envProblem }

        XCTAssertNil(problem("GITHUB_TOKEN=\(token)\nNOTE=a • b\nHOST=github.com\n"), "the mask under its own name keeps the key")
        XCTAssertEqual(draft.server.env, ["GITHUB_TOKEN": token, "NOTE": "a • b", "HOST": "github.com"])
        XCTAssertEqual(problem("GH_TOKEN=\(token)"), "GH_TOKEN 的值要重新填：名字或 •••••••• 改过了", "the host has no old GH_TOKEN")
        XCTAssertNotNil(problem("GITHUB_TOKEN=\(token) "), "the dots would become the key")
        XCTAssertNotNil(problem("GITHUB_TOKEN=•••"))
        XCTAssertNil(problem("GH_TOKEN=ghp_new"), "typed again under the new name")
        XCTAssertEqual(problem("HOST=x\n\nGITHUB_TOKEN: ghp_abc"), "第 3 行要写成 名字=值")
        XCTAssertNotNil(problem("=x"))
        XCTAssertEqual(problem("A=1\nA=2"), "A 写了两次")
        XCTAssertNil(problem("EMPTY="), "an empty value is one")
        XCTAssertEqual(draft.server.env, ["EMPTY": ""])
        XCTAssertNil(problem(""))
        XCTAssertEqual(draft.server.env, [:])
    }

    /// Adding a line does not cut what holds line breaks of its own.
    func testAddingALineKeepsWhatHasSeveralLines() {
        var draft = PackServerDraft(LivePackServer(name: "n", command: "n", args: ["--text", "a\nb", "z"],
                                                   env: ["PEM": "one\ntwo\n\nthree", "Z": "1"]))
        draft.env += "\nMORE=2"
        draft.args += "\n--v"
        XCTAssertNil(draft.envProblem)
        XCTAssertEqual(draft.server.env, ["PEM": "one\ntwo\n\nthree", "Z": "1", "MORE": "2"])
        XCTAssertEqual(draft.server.args, ["--text", "a\nb", "z", "--v"])
        draft.env = draft.env.replacingOccurrences(of: "two", with: "2")
        XCTAssertEqual(draft.envProblem, "第 2 行要写成 名字=值", "changed inside, it cannot be told from other lines")
    }

    /// An argument with a space in it survives an edit of something else, and
    /// so does what lines cannot spell.
    func testEditingLeavesTheArgumentsAsTheyWere() {
        let kept = LivePackServer(name: "notes", command: "node", args: ["my server.js", "", " --lead", "a\nb"],
                                  env: ["TEXT": "one\ntwo"], enabled: false)
        var draft = PackServerDraft(kept)
        draft.description = "笔记"
        XCTAssertEqual(draft.server.args, kept.args)
        XCTAssertEqual(draft.server.env, kept.env)
        XCTAssertFalse(draft.server.enabled, "saving does not switch it on")

        var spaced = PackServerDraft(LivePackServer(name: "notes", command: "node", args: ["my server.js", "--v"]))
        XCTAssertEqual(spaced.args, "my server.js\n--v")
        spaced.args += "\n--port 8080"
        XCTAssertEqual(spaced.server.args, ["my server.js", "--v", "--port 8080"], "one line is one argument")
    }

    /// A change reads the packs again; a failure says what failed and keeps the page.
    func testTheBookReadsAgainAfterAChangeAndSaysWhatFailed() async {
        let book = PackBook()
        let calls = Counter()
        book.attach(PackBook.Calls(
            list: { await calls.bump(); return LivePackOverview.decode(packsListed) },
            saveServer: { _, _ in },
            importFolder: { _ in throw Failure() },
            setEnabled: { _, _ in }, setConfirmed: { _, _ in }, remove: { _ in }))
        await book.refresh()
        XCTAssertTrue(book.loaded)
        let saved = await book.save(LivePackServer(name: "x", command: "y"))
        XCTAssertTrue(saved)
        let lists = await calls.count
        XCTAssertEqual(lists, 2)
        let imported = await book.importFolder("/tmp/x")
        XCTAssertFalse(imported)
        XCTAssertTrue(book.errorText?.hasPrefix("导入失败") ?? false)
        XCTAssertEqual(book.overview.packs.count, 1)
    }

    private struct Failure: Error {}

    private actor Counter {
        var count = 0
        func bump() { count += 1 }
    }
}
