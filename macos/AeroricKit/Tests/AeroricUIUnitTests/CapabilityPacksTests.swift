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
        XCTAssertEqual(PackText.counts(view.pack).map { "\($0.what) \($0.count)" }, ["MCP 服务器 1"])
        XCTAssertEqual(PackText.source(view.pack), "你添加的")
        XCTAssertEqual(view.places.map(\.place), ["Claude", "DSH"])
        XCTAssertEqual(view.places[1].items[0].basis, "DSH 没有事件处理的入口")
        XCTAssertEqual(overview.broken.first?.folder, "bad")

        let imported = LivePack(id: "team", name: "团队包", sourceKind: "local", sourceOrigin: "/Users/me/team",
                                revision: "r1", confirmed: false, skills: ["a", "b"], commands: ["c"],
                                hooks: [LivePackHook(event: "stop", command: "say done")])
        XCTAssertEqual(PackText.source(imported), "从 /Users/me/team 导入 · 版本 r1")
        XCTAssertEqual(PackText.source(LivePack(id: "s", name: "s", sourceKind: "git", sourceOrigin: "https://github.com/o/r.git", revision: "1a2b3c4d5e6f", version: "aabbccddeeff")),
                       "从 github.com/o/r 安装 · 提交 1a2b3c4")
        XCTAssertEqual(PackText.source(LivePack(id: "s", name: "s", sourceOrigin: "/x", version: "aabbccddeeff")), "从 /x 安装 · 版本 aabbccd")
        XCTAssertEqual(PackText.counts(imported).map(\.kind), ["skill", "command", "hook"])
        XCTAssertFalse(imported.isOwnServer)
        XCTAssertTrue(PackText.counts(LivePack(id: "e", name: "e")).isEmpty)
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

    private let kept = LivePackServer(name: "docs", url: "https://docs.example/mcp",
                                      headers: ["authorization": LivePackServer.mask, "X-Team": LivePackServer.mask],
                                      enabled: false)

    /// 怎么连接: only the boxes of the chosen kind are looked at and sent.
    func testTheFormMakesAServerByURL() {
        var draft = PackServerDraft()
        draft.name = "docs"
        draft.command = "npx"
        draft.env = "not a pair"
        draft.kind = .url
        XCTAssertFalse(draft.ready, "the command is not the URL")
        draft.url = " https://docs.example/mcp\n"
        draft.key = " sk-1 "
        draft.headers = "X-Team: demo\n\n X-Trace :a: b \n"
        XCTAssertTrue(draft.ready)
        XCTAssertNil(draft.problem)
        XCTAssertEqual(draft.server, LivePackServer(name: "docs", url: "https://docs.example/mcp", headers: [
            "Authorization": "Bearer sk-1", "X-Team": "demo", "X-Trace": "a: b",
        ]))
        for pasted in ["Bearer sk-1", "bearer  sk-1"] {
            draft.key = pasted
            XCTAssertEqual(draft.server.headers["Authorization"], "Bearer sk-1", "not doubled")
        }
        for wrong in ["docs.example/mcp", "ftp://docs.example", "https://"] {
            draft.url = wrong
            XCTAssertNotNil(draft.problem, wrong)
        }

        draft.kind = .command
        XCTAssertEqual(draft.problem, "第 1 行要写成 名字=值")
        draft.env = ""
        XCTAssertEqual(draft.server, LivePackServer(name: "docs", command: "npx"), "no key goes with a command")
    }

    func testTheHeadersBoxSaysWhatItCannotSave() {
        let mask = LivePackServer.mask
        var draft = PackServerDraft(kept)
        XCTAssertEqual(draft.kind, .url)
        XCTAssertEqual(draft.headers, "X-Team: \(mask)", "the key has its own field")
        func problem(_ headers: String) -> String? { draft.headers = headers; return draft.headersProblem }
        XCTAssertNil(problem("X-Team:\(mask) "), "the whole mask under its own name")
        XCTAssertEqual(problem("X-Group: \(mask)"), "X-Group 的值要重新填：名字或 •••••••• 改过了")
        XCTAssertNotNil(problem("X-Team: •••"))
        XCTAssertEqual(problem("X-Team: a\nX-Flag"), "第 2 行要写成 名字: 值")
        XCTAssertEqual(problem("X-Flag:"), "第 1 行要写成 名字: 值", "an empty value is a line left half done")
        XCTAssertNotNil(problem(": a"))
        XCTAssertEqual(problem("X-Team: a\nx-team: b"), "x-team 写了两次")
        XCTAssertNil(problem(""))
        draft.key = "sk-2"
        XCTAssertEqual(problem("authorization: Basic abc"), "已经填了密钥，这里不用再写 Authorization")
    }

    /// The key the server has: kept while nothing new is given, else one new
    /// `Authorization` in its place, or none.
    func testTheKeyIsKeptReplacedOrCleared() {
        let mask = LivePackServer.mask
        var draft = PackServerDraft(kept)
        draft.url = "https://docs.example:443/v2/mcp"
        XCTAssertTrue(draft.ready, "the same place, another path")
        XCTAssertEqual(draft.server.headers, kept.headers, "sent back masked, under the name it had")
        XCTAssertFalse(draft.server.enabled, "saving does not switch it on")
        draft.key = "sk-2"
        XCTAssertEqual(draft.server.headers, ["Authorization": "Bearer sk-2", "X-Team": mask])
        draft.key = ""
        draft.headers = "Authorization: Basic abc"
        XCTAssertNil(draft.headersProblem)
        XCTAssertEqual(draft.server.headers, ["Authorization": "Basic abc"])
        draft.headers = ""
        XCTAssertEqual(draft.server.headers, ["authorization": mask])
        draft.keepsKey = false
        XCTAssertEqual(draft.server.headers, [:])
        XCTAssertEqual(draft.server.json["headers"], .object([:]), "and told so")
    }

    /// The field hides what is typed, so the scheme it goes out under is said
    /// as soon as something is, and one typed with the key is not doubled.
    func testTheFormSaysHowTheKeyIsSent() {
        let bearer = "作为 Authorization: Bearer 发送"
        XCTAssertEqual(PackServerDraft().keyNote, bearer)
        var draft = PackServerDraft(kept)
        XCTAssertNil(draft.keyNote, "the stored one stays as it is")
        XCTAssertEqual(draft.keyPlaceholder, "已保存，留空不改")
        draft.key = "sk-2"
        XCTAssertEqual(draft.keyNote, bearer, "the stored one may have had another scheme")
        draft.key = "bearer sk-2"
        XCTAssertEqual(draft.keyNote, bearer)
        draft.key = " Basic YTpi "
        XCTAssertEqual(draft.keyNote, "作为 Authorization 原样发送")
        XCTAssertEqual(draft.server.headers["Authorization"], "Basic YTpi")
    }

    /// Back from the Trash its values are gone, though the host still lists
    /// them masked: none can be left alone, and the form says so at once.
    func testLostValuesAreTypedAgain() {
        var draft = PackServerDraft(kept, lost: true)
        draft.description = "查文档"
        XCTAssertEqual(draft.lostKeyProblem, "原来的没有了，要重新填")
        XCTAssertEqual(draft.keyPlaceholder, "粘贴密钥")
        XCTAssertNotNil(draft.lostHeadersProblem)
        XCTAssertFalse(draft.ready, "the host would refuse it")
        draft.key = "sk-2"
        XCTAssertNil(draft.lostKeyProblem)
        XCTAssertNotNil(draft.lostHeadersProblem)
        XCTAssertFalse(draft.ready)
        draft.headers = "X-Team: demo"
        XCTAssertNil(draft.lostHeadersProblem)
        XCTAssertTrue(draft.ready)
        draft.key = ""
        XCTAssertFalse(draft.ready)
        draft.keepsKey = false
        XCTAssertTrue(draft.ready, "or taken off")

        let here = PackServerDraft(kept)
        XCTAssertNil(here.lostKeyProblem)
        XCTAssertNil(here.lostHeadersProblem)
        XCTAssertTrue(here.ready)
    }

    /// The host hands a kept value to no other place, so each is typed again
    /// or taken off before the new URL can be saved.
    func testAnotherPlaceNeedsTheKeyAgain() {
        for other in ["http://docs.example/mcp", "https://docs.example:8443/mcp", "https://docs.example.org/mcp"] {
            var draft = PackServerDraft(kept)
            draft.url = other
            XCTAssertEqual(draft.movedProblem, "换了网址，密钥和请求头要重新填", other)
            XCTAssertFalse(draft.ready)
            draft.key = "sk-2"
            XCTAssertFalse(draft.ready, "the other header is still the old one")
            draft.headers = "X-Team: demo"
            XCTAssertNil(draft.movedProblem)
            XCTAssertTrue(draft.ready)
            draft.key = ""
            XCTAssertFalse(draft.ready)
            draft.keepsKey = false
            XCTAssertTrue(draft.ready)
        }
        var back = PackServerDraft(kept)
        back.url = "HTTPS://Docs.Example/other"
        XCTAssertFalse(back.moved)
        back.url = "https://"
        XCTAssertNil(back.movedProblem, "still being typed")
        var open = PackServerDraft(LivePackServer(name: "docs", url: "https://docs.example/mcp"))
        open.url = "http://localhost:3000"
        XCTAssertTrue(open.ready, "nothing is kept, nothing to type again")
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
            saveServer: { _, _, _ in },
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
