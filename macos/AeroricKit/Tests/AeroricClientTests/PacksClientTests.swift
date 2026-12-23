@testable import AeroricClient
@testable import AeroricProtocol
import XCTest

/// 2026-12-23: what `packs.saveServer` and `packs.setScope` send.
final class PacksClientTests: XCTestCase {
    func testTheScopeGoesAlongOnlyWhenItIsGiven() async throws {
        let server = ScriptedServer()
        addTeardownBlock { server.stop() }
        server.start { line, sender in
            guard case let .request(request)? = try? ProtocolCodec.parse(line).get(),
                  let reply = try? ProtocolCodec.encodeLine(.success(SuccessFrame(
                      id: request.id, result: .object(["clientId": .string("packs-test")]), additional: [:]
                  ))) else { return sender.close() }
            sender.full(reply.trimmingCharacters(in: .newlines))
        }
        let connection = HostConnection(socketPath: server.path, tokenProvider: { "packs-test-token" })
        addTeardownBlock { await connection.close() }
        try await connection.connect()
        let client = PacksClient(connection: connection)
        let docs = LivePackServer(name: "docs", url: "https://docs.example/mcp")
        try await client.saveServer(docs, replacing: false, scope: nil)
        try await client.saveServer(docs, replacing: true, scope: .projects(["p1"]))
        try await client.setScope(id: "team", scope: .all)

        let sent = server.recordedLines().compactMap { line -> RequestFrame? in
            guard case let .request(request)? = try? ProtocolCodec.parse(line).get(),
                  request.method.hasPrefix("packs.") else { return nil }
            return request
        }
        XCTAssertEqual(sent.map(\.method), ["packs.saveServer", "packs.saveServer", "packs.setScope"])
        XCTAssertEqual(sent.map(\.params), [
            .object(["server": docs.json, "replace": .bool(false)]),
            .object(["server": docs.json, "replace": .bool(true),
                     "scope": .object(["kind": .string("projects"), "ids": .array([.string("p1")])])]),
            .object(["id": .string("team"), "scope": .object(["kind": .string("all")])]),
        ])
    }
}
