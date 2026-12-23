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
          {"name": "figma", "command": "", "args": [], "env": {}, "problem": "网址类的还不支持"}]}
        """))
        XCTAssertEqual(preview.origin, "/Users/me/.claude.json")
        XCTAssertEqual(preview.servers[0].args, ["-y", "fs server"])
        XCTAssertEqual(preview.servers[0].env, ["TOKEN": LivePackServer.mask])
        XCTAssertNil(preview.servers[0].problem)
        XCTAssertEqual(preview.servers[1].problem, "网址类的还不支持")
        XCTAssertNil(LiveServerPreview.decode(try json(#"{"servers": []}"#)).origin)

        let added = LiveServersAdded.decode(try json(#"{"added": ["fs"], "failed": [{"name": "x", "reason": "重名"}]}"#))
        XCTAssertEqual(added, LiveServersAdded(added: ["fs"], failed: [.init(name: "x", reason: "重名")]))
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
}
