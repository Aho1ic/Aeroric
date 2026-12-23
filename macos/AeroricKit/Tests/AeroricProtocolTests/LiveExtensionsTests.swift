import AeroricProtocol
import XCTest

/// 2026-12-22: the 扩展 page's replies.
final class LiveExtensionsTests: XCTestCase {
    private func json(_ text: String) throws -> JSONValue {
        JSONValue.from(try JSONSerialization.jsonObject(with: Data(text.utf8)))
    }

    func testAServersTestDecodes() throws {
        let good = LiveServerTest.decode(try json("""
        {"ok": true, "stage": "done", "elapsedMs": 1234, "cancelled": false, "serverName": "github-mcp",
         "serverVersion": "1.4.0", "tools": [{"name": "search", "description": "Search issues"}, {"name": "get"}]}
        """))
        XCTAssertEqual(good, LiveServerTest(ok: true, stage: "done", elapsedMs: 1234, tools: [
            LiveServerTool(name: "search", description: "Search issues"), LiveServerTool(name: "get"),
        ], serverName: "github-mcp", serverVersion: "1.4.0"))

        let bad = LiveServerTest.decode(try json("""
        {"ok": false, "stage": "initialize", "elapsedMs": 60000, "tools": [], "cancelled": false,
         "error": "没有回应", "stderr": "boom", "serverName": null}
        """))
        XCTAssertFalse(bad.ok)
        XCTAssertEqual(bad.stage, "initialize")
        XCTAssertEqual(bad.error, "没有回应")
        XCTAssertEqual(bad.stderr, "boom")
        XCTAssertNil(bad.serverName)
        XCTAssertFalse(LiveServerTest.decode(.null).ok, "an empty reply is not a success")
    }

    func testSourcesAreSentAsTheHostReadsThem() {
        XCTAssertEqual(LiveServerSource.text("{}").json, .object(["kind": .string("text"), "text": .string("{}")]))
        XCTAssertEqual(LiveServerSource.claude.json, .object(["kind": .string("claude")]))
        XCTAssertEqual(LiveServerSource.codex.json, .object(["kind": .string("codex")]))
        XCTAssertEqual(LiveServerSource.project("p1").json,
                       .object(["kind": .string("project"), "projectId": .string("p1")]))
    }

    func testThePreviewAndTheAddingDecode() throws {
        let preview = LiveServerPreview.decode(try json("""
        {"origin": "/Users/me/.claude.json", "servers": [
          {"name": "fs", "command": "npx", "args": ["-y", "fs server"], "env": {"TOKEN": "••••••••"}},
          {"name": "figma", "command": "", "args": [], "env": {}, "url": "https://mcp.figma.com/mcp",
           "headers": {"X-Team": "••••••••"}, "problem": "要网页登录，暂不支持"}]}
        """))
        XCTAssertEqual(preview.origin, "/Users/me/.claude.json")
        XCTAssertEqual(preview.servers[0].args, ["-y", "fs server"])
        XCTAssertEqual(preview.servers[0].env, ["TOKEN": LivePackServer.mask])
        XCTAssertNil(preview.servers[0].problem)
        XCTAssertNil(preview.servers[0].url)
        XCTAssertEqual(preview.servers[1], LiveServerCandidate(name: "figma", url: "https://mcp.figma.com/mcp",
                                                               headers: ["X-Team": LivePackServer.mask],
                                                               problem: "要网页登录，暂不支持"))
        XCTAssertNil(LiveServerPreview.decode(try json(#"{"servers": []}"#)).origin)

        let added = LiveServersAdded.decode(try json(#"{"added": ["fs"], "failed": [{"name": "x", "reason": "重名"}]}"#))
        XCTAssertEqual(added, LiveServersAdded(added: ["fs"], failed: [.init(name: "x", reason: "重名")]))
    }

    /// A server by URL goes out as the host reads it; a command's shape is as
    /// it was. A pack's projects: none said, some, or no project at all.
    func testAServerByURLAndAPacksProjects() throws {
        let pack = try XCTUnwrap(LivePack.decode(try json("""
        {"id": "docs", "name": "docs", "projects": ["p1", "gone"], "mcpServers": [
          {"name": "docs", "command": "", "args": [], "env": {}, "url": "https://docs.example/mcp",
           "headers": {"Authorization": "••••••••"}, "enabled": true}]}
        """)))
        XCTAssertEqual(pack.projects, ["p1", "gone"])
        let server = LivePackServer(name: "docs", url: "https://docs.example/mcp", headers: ["Authorization": LivePackServer.mask])
        XCTAssertEqual(pack.servers, [server])
        XCTAssertEqual(server.json, try json("""
        {"name": "docs", "description": "", "command": "", "args": [], "env": {}, "enabled": true,
         "url": "https://docs.example/mcp", "headers": {"Authorization": "••••••••"}}
        """))
        let command = LivePackServer(name: "fs", command: "npx").json
        XCTAssertNil(command["url"])
        XCTAssertNil(command["headers"])
        XCTAssertEqual(LivePack.decode(try json(#"{"id": "a", "projects": []}"#))?.projects, [], "for none, not for all")
        XCTAssertNil(try XCTUnwrap(LivePack.decode(try json(#"{"id": "a"}"#))).projects)
        XCTAssertEqual(LivePackScope.all.json, try json(#"{"kind": "all"}"#))
        XCTAssertEqual(LivePackScope.projects(["p1"]).json, try json(#"{"kind": "projects", "ids": ["p1"]}"#))
    }

    func testHooksDecodeWithWhoRunsThem() throws {
        let groups = LiveHookGroup.decodeAll(try json("""
        {"groups": [
          {"source": "user", "harness": "claude", "title": "你自己的 Claude 设置", "path": "/Users/me/.claude/settings.json",
           "hooks": [{"event": "PreToolUse", "matcher": "Bash", "command": "check.sh", "enabled": false, "note": "已关",
                      "runs": [{"place": "Claude", "runs": true, "why": "直连"}, {"place": "OMP", "runs": false, "why": "没有入口"}]},
                     {"event": "Stop", "command": "say done", "enabled": true, "runs": []}]},
          {"source": "user", "harness": "codex", "title": "Codex", "problem": "读不懂", "hooks": []}]}
        """))
        XCTAssertEqual(groups.count, 2)
        XCTAssertEqual(groups[0].hooks[0], LiveHook(event: "PreToolUse", matcher: "Bash", command: "check.sh", enabled: false,
                                                    note: "已关", runs: [
                                                        LiveHookRun(place: "Claude", runs: true, why: "直连"),
                                                        LiveHookRun(place: "OMP", runs: false, why: "没有入口"),
                                                    ]))
        XCTAssertNil(groups[0].hooks[1].matcher)
        XCTAssertNil(groups[0].problem)
        XCTAssertEqual(groups[1].problem, "读不懂")
        XCTAssertNil(groups[1].path)
        XCTAssertTrue(LiveHookGroup.decodeAll(.null).isEmpty)
    }

    func testPluginsDecodeWithHowMuchTheyBring() throws {
        let list = LivePluginList.decode(try json("""
        {"plugins": [
          {"name": "tools", "marketplace": "official", "version": "1.2.0", "scope": "user", "path": "/p", "enabled": true,
           "skills": 3, "commands": 0, "agents": 1, "hooks": 2, "mcpServers": 1},
          {"name": "gone", "marketplace": "", "version": "", "scope": "project", "path": "", "enabled": false,
           "skills": 0, "commands": 0, "agents": 0, "hooks": 0, "mcpServers": 0, "problem": "文件夹不在"}]}
        """))
        XCTAssertNil(list.problem)
        XCTAssertEqual(list.plugins[0], LivePlugin(name: "tools", marketplace: "official", version: "1.2.0", scope: "user",
                                                   path: "/p", enabled: true, skills: 3, agents: 1, hooks: 2, servers: 1))
        XCTAssertFalse(list.plugins[1].enabled)
        XCTAssertEqual(list.plugins[1].problem, "文件夹不在")
        XCTAssertEqual(LivePluginList.decode(.object(["problem": .string("没装 Claude Code")])).problem, "没装 Claude Code")
    }

    /// A server on its own is never called a pack; a folder with one server is.
    func testWhatIsAServerAndWhatIsAPack() {
        let server = LivePackServer(name: "fs", command: "npx")
        func pack(_ origin: String, kind: String = "local", skills: [String] = []) -> LivePack {
            LivePack(id: "fs", name: "fs", sourceKind: kind, sourceOrigin: origin, skills: skills, servers: [server])
        }
        XCTAssertTrue(pack("aeroric").isSingleServer)
        XCTAssertTrue(pack("/Users/me/demo/.mcp.json").isSingleServer)
        XCTAssertFalse(pack("/Users/me/demo/.mcp.json").isOwnServer)
        XCTAssertFalse(pack("/Users/me/team").isSingleServer)
        XCTAssertFalse(pack("/Users/me/demo/.mcp.json", skills: ["a"]).isSingleServer)
        XCTAssertFalse(pack("x/.mcp.json", kind: "builtin").isSingleServer)

        let hook = LivePack.decode(.object(["id": .string("t"), "hooks": .array([
            .object(["event": .string("stop"), "command": .string("say done")]),
        ])]))
        XCTAssertEqual(hook?.hooks, [LivePackHook(event: "stop", command: "say done")])
    }

    /// `packs.saveHook` and `plugins.*` as the host takes and gives them.
    func testHooksAndPluginsOnTheWire() throws {
        XCTAssertEqual(LiveOwnHook(name: "n", events: ["stop"], command: "c").fields.keys.sorted(), ["command", "events", "name"])
        let all = LiveOwnHook(id: "hook-1", name: "n", events: ["stop"], matcher: "Bash", command: "c", timeoutSecs: 5).fields
        XCTAssertEqual(all["timeoutSecs"], .number("5"))
        XCTAssertEqual(all["matcher"], .string("Bash"))
        XCTAssertEqual(LivePluginSource.git(url: "o/r", reference: nil, subdir: "a").json,
                       .object(["kind": .string("git"), "url": .string("o/r"), "subdir": .string("a")]))
        XCTAssertEqual(LivePluginSource.update(id: "x").json, .object(["kind": .string("update"), "id": .string("x")]))

        let found = LivePluginPreview.decode(try json("""
        {"previewId": "p1", "upToDate": false, "id": "tools", "name": "Tools", "version": "1.2", "description": "d",
         "source": {"kind": "git", "origin": "https://github.com/o/r", "reference": "main", "revision": "abc"},
         "contentHash": "h", "choices": [], "skills": ["a"], "commands": ["b"], "roles": [],
         "servers": [{"name": "s", "command": "node", "args": ["x.js"], "env": {}}],
         "hooks": [{"event": "preToolUse", "matcher": "Bash", "command": "c", "timeoutSecs": 30},
                   {"event": "stop", "command": "c", "claude": {"if": "Bash(git *)", "new": [1, null]}}],
         "leftOut": [{"kind": "hook", "name": "Stop", "reason": "r"}],
         "changes": {"added": ["x"], "removed": [], "changed": [], "files": 2, "needsConfirm": false}}
        """))
        XCTAssertEqual(found.revision, "abc")
        XCTAssertEqual(found.servers.map(\.name), ["s"])
        XCTAssertEqual(found.hooks, [LivePackHook(event: "preToolUse", command: "c", matcher: "Bash", timeoutSecs: 30),
                                     LivePackHook(event: "stop", command: "c",
                                                  claude: ["if": .string("Bash(git *)"), "new": .array([.number("1"), .null])])])
        XCTAssertEqual(found.leftOut, [LiveLeftOut(kind: "hook", name: "Stop", reason: "r")])
        XCTAssertEqual(found.changes, LivePluginPreview.Changes(added: ["x"], files: 2, needsConfirm: false))
        XCTAssertNil(found.problem)
        XCTAssertTrue(LivePluginPreview.decode(.object(["changes": .object([:])])).changes?.needsConfirm ?? false,
                      "a change that says nothing has to be looked at")
        let pack = LivePack.decode(try json("""
        {"id": "tools", "version": "aabb", "source": {"kind": "git", "origin": "o", "reference": "main"}, "leftOut": [{"kind": "x", "name": "y", "reason": "z"}]}
        """))
        XCTAssertEqual(pack?.version, "aabb")
        XCTAssertEqual(pack?.reference, "main")
        XCTAssertEqual(pack?.leftOut.count, 1)
    }
}
