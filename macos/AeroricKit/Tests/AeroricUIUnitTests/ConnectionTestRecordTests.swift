import AeroricClient
import AeroricProtocol
@testable import AeroricUI
import XCTest

/// C5: a connection test is kept with the exit it took; once the exit
/// changes the model row says 需要重测 and why.
final class ConnectionTestRecordTests: XCTestCase {
    func testKeptTestsDecodeAndSayWhenTheyNoLongerHold() throws {
        let snapshot = try AgentConnectionsClient.decodeSnapshot(.object([
            "document": .object(["version": .number("1"), "connections": .array([]), "pools": .array([]),
                                 "configs": .array([])]),
            "credentials": .object(["c1": .string("stored")]),
            "tests": .array([
                .object([
                    "connectionId": .string("c1"), "model": .string("m1"), "atMs": .number("5"),
                    "status": .number("200"), "elapsedMs": .number("1200"), "excerpt": .string("pong"),
                    "passed": .bool(true),
                    "egress": .object(["baseUrl": .string("https://api.example/v1"),
                                       "protocol": .string("chat_completions"),
                                       "proxy": .string("http://127.0.0.1:7890")]),
                ]),
                .object([
                    "connectionId": .string("c1"), "model": .string("m2"), "status": .number("0"),
                    "excerpt": .string("Global proxy is not configured"), "passed": .bool(false),
                    "egress": .object(["baseUrl": .string("https://api.example/v1"),
                                       "protocol": .string("chat_completions")]),
                ]),
                .object([
                    "connectionId": .string("c1"), "model": .string("m3"), "status": .number("200"),
                    "passed": .bool(true), "stale": .string("配置已变，需要重测（凭据换过）"),
                    "egress": .object([:]),
                ]),
            ]),
        ]))
        XCTAssertEqual(snapshot.tests.count, 3)
        let passed = try XCTUnwrap(snapshot.test(connectionId: "c1", model: "m1"))
        XCTAssertEqual(AgentConfigText.lastTest(passed).text, "上次通过")
        let help = AgentConfigText.lastTestHelp(passed)
        XCTAssertTrue(help.contains("HTTP 200 · 1.2 秒"), help)
        XCTAssertTrue(help.contains("经代理 http://127.0.0.1:7890"), help)
        XCTAssertTrue(help.contains("https://api.example/v1"), help)

        let failed = try XCTUnwrap(snapshot.test(connectionId: "c1", model: "m2"))
        XCTAssertEqual(AgentConfigText.lastTest(failed).text, "上次失败")
        let failedHelp = AgentConfigText.lastTestHelp(failed)
        XCTAssertTrue(failedHelp.contains("没有回应") && failedHelp.contains("直连"), failedHelp)
        XCTAssertTrue(failedHelp.contains("Global proxy is not configured"), failedHelp)

        let stale = try XCTUnwrap(snapshot.test(connectionId: "c1", model: "m3"))
        XCTAssertEqual(AgentConfigText.lastTest(stale).text, "需要重测")
        XCTAssertTrue(AgentConfigText.lastTestHelp(stale).hasPrefix("配置已变，需要重测（凭据换过）"))
        XCTAssertNil(snapshot.test(connectionId: "c2", model: "m1"))
    }

    /// 2026-12-12 (目检 1210i): a model that answers but does not call the
    /// offered tool reads "不能调工具", with what it said instead.
    func testAModelThatCannotCallToolsSaysSo() throws {
        let snapshot = try AgentConnectionsClient.decodeSnapshot(.object([
            "document": .object(["version": .number("1"), "connections": .array([]), "pools": .array([]),
                                 "configs": .array([])]),
            "tests": .array([
                .object([
                    "connectionId": .string("magpie"), "model": .string("gpt-6.2-astra"),
                    "status": .number("200"), "excerpt": .string("pong"), "passed": .bool(false),
                    "egress": .object(["protocol": .string("chat_completions")]),
                    "tools": .array([
                        .object(["protocol": .string("responses"), "status": .number("200"),
                                 "called": .bool(false), "excerpt": .string("我这里没有命令执行环境。")]),
                        .object(["protocol": .string("messages"), "status": .number("200"),
                                 "called": .bool(true)]),
                    ]),
                ]),
            ]),
        ]))
        let test = try XCTUnwrap(snapshot.test(connectionId: "magpie", model: "gpt-6.2-astra"))
        XCTAssertEqual(test.tools.count, 2)
        XCTAssertEqual(AgentConfigText.lastTest(test).text, "不能调工具")
        let help = AgentConfigText.lastTestHelp(test)
        XCTAssertTrue(help.contains("工具调用：Responses 没调用（我这里没有命令执行环境。） · Messages 通过"), help)

        let probe = AgentConnectionsClient.Probe(protocol: "chat_completions", elapsedMs: 12, status: 200, excerpt: "pong",
                                                 tools: test.tools)
        XCTAssertEqual(AgentConfigText.probeLine(probe),
                       "能回话，但模型没调用工具 · Chat Completions · 12 ms · pong\n"
                       + "工具调用：Responses 没调用（我这里没有命令执行环境。） · Messages 通过")
        XCTAssertEqual(AgentConfigText.probeChip(AgentConfigText.probeLine(probe)), "不能调工具")
        let ok = AgentConnectionsClient.Probe(protocol: "chat_completions", elapsedMs: 12, status: 200, excerpt: "pong",
                                              tools: [.init(protocolName: "responses", called: true)])
        XCTAssertEqual(AgentConfigText.probeLine(ok), "成功 · Chat Completions · 12 ms · pong\n工具调用：Responses 通过")
    }
}
