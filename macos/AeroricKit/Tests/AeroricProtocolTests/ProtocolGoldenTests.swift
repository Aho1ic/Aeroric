import XCTest

@testable import AeroricProtocol

/// The Swift half of the P2-01 three-language contract test. Every case reads a
/// committed `contracts/native/v1/` document — the same bytes the Rust DTOs and
/// `src/lib/nativeHostProtocol.ts` decode — so a rule that only one language
/// enforces shows up here instead of in a user's session.
///
/// A missing artifact fails the test rather than skipping it: `Data(contentsOf:)`
/// throws, and a golden test that silently no-ops is how a contract goes untested.
final class ProtocolGoldenTests: XCTestCase {
    private static let repoRoot: URL = {
        var url = URL(fileURLWithPath: #filePath)
        // file -> AeroricProtocolTests -> Tests -> AeroricKit -> macos -> repo root
        for _ in 0..<5 { url.deleteLastPathComponent() }
        return url
    }()

    private func document(_ relative: String) throws -> JSONValue {
        let url = Self.repoRoot.appendingPathComponent("contracts/native/v1/\(relative)")
        let data = try Data(contentsOf: url)
        return JSONValue.from(try JSONSerialization.jsonObject(with: data, options: [.fragmentsAllowed]))
    }

    private func fixture(_ name: String) throws -> JSONValue { try document("fixtures/\(name)") }

    /// A JSON number read as an `Int` without the type checker having to unwind a
    /// chain of optionals, `??` and arithmetic in one expression.
    private func number(_ value: JSONValue?) -> Int { value?.numberText.flatMap(Int.init) ?? -1 }

    // MARK: - constants

    func testConstantsMatchThePublishedArtifact() throws {
        let envelope = try document("envelope.schema.json")
        let constants = envelope["constants"]?.fields ?? [:]
        // `versionPolicy` sits at the document root, not inside `constants`.
        let policy = envelope["versionPolicy"]?.fields ?? [:]
        let texts: (String) -> [String] = { key in
            (constants[key]?.arrayValue ?? []).compactMap(\.stringValue)
        }
        XCTAssertEqual(constants["protocolVersion"]?.numberText, "1")
        XCTAssertEqual(ProtocolCodec.protocolVersion, 1)
        XCTAssertEqual(texts("taskStatuses"), TaskStatus.allCases.map(\.rawValue))
        XCTAssertEqual(texts("protocolFamilies"), ProtocolFamily.allCases.map(\.rawValue))
        XCTAssertEqual(texts("permissionModes"), PermissionMode.allCases.map(\.rawValue))
        XCTAssertEqual(texts("builtInAgents"), BuiltInAgent.allCases.map(\.rawValue))
        XCTAssertEqual(texts("errorCodes"), WireErrorCode.emittable.map(\.text))
        XCTAssertEqual(constants["errorDetailAllowedKeys"]?.arrayValue?.compactMap(\.stringValue),
                       ProtocolCodec.errorDetailAllowedKeys)
        XCTAssertFalse(ProtocolCodec.errorDetailAllowedKeys.contains("token"),
                       "a secret-shaped key must never be on the allowlist")
        XCTAssertEqual(policy["acceptsSameMajor"]?.boolValue, true)
        XCTAssertEqual(policy["rejectsAnyOtherVersion"]?.boolValue, true)
        XCTAssertTrue(ProtocolCodec.handshakeAllowsPeer(ProtocolCodec.protocolVersion))
        for other in [0, 2, 255] {
            XCTAssertFalse(ProtocolCodec.handshakeAllowsPeer(other), "v\(other) must be refused")
        }
        XCTAssertEqual(constants["limits"]?["maxFrameBytes"]?.numberText,
                       String(ProtocolCodec.maxFrameBytes))
        XCTAssertEqual(constants["limits"]?["maxTerminalChunkRawBytes"]?.numberText,
                       String(BytesBase64.maxRawBytes))
        XCTAssertEqual(constants["limits"]?["replay"]?["maxEvents"]?.numberText,
                       String(ProtocolCodec.replayMaxEvents))
    }

    func testPublishedNamesDecodeIntoRealCases() throws {
        // Drift in either direction breaks a client: a published name the types
        // reject, or a case the types have that nothing advertises.
        let constants = try document("envelope.schema.json")["constants"]?.fields ?? [:]
        for text in (constants["taskStatuses"]?.arrayValue ?? []).compactMap(\.stringValue) {
            XCTAssertEqual(TaskStatus(rawValue: text)?.rawValue, text)
        }
        for text in (constants["builtInAgents"]?.arrayValue ?? []).compactMap(\.stringValue) {
            XCTAssertNotNil(BuiltInAgent(rawValue: text), text)
        }
        for text in (constants["protocolFamilies"]?.arrayValue ?? []).compactMap(\.stringValue) {
            XCTAssertNotNil(ProtocolFamily(rawValue: text), text)
        }
        XCTAssertEqual(TaskStatus.allCases.filter(\.isLive).map(\.rawValue),
                       ["pending", "running", "input_required", "detached"])
        for code in WireErrorCode.emittable {
            XCTAssertEqual(WireErrorCode(text: code.text), code, "\(code.text) must not fall back")
        }
    }

    // MARK: - envelope

    func testSuccessAndFailureFrames() throws {
        let success = try fixture("success.json")
        guard case .success(.request(let request)) = ProtocolCodec.frame(success["request"] ?? .null)
        else { return XCTFail("the success fixture's request must decode as a request") }
        XCTAssertEqual(request.method, "task.run")
        XCTAssertEqual(request.idempotencyKey, "op-1")
        XCTAssertEqual(request.params["expectedRevision"]?.stringValue, "7",
                       "a revision must arrive as a decimal string")

        guard case .success(let answer) = ProtocolCodec.frame(success["response"] ?? .null),
              case .success(let body) = answer else {
            return XCTFail("the response must decode as a success frame")
        }
        XCTAssertEqual(body.result["revision"]?.stringValue, "8")
        XCTAssertEqual(body.result["generation"]?.stringValue, "2")

        let error = try fixture("error.json")
        guard case .success(let refusal) = ProtocolCodec.frame(error["response"] ?? .null),
              case .failure(let failure) = refusal else {
            return XCTFail("the response must decode as a failure frame")
        }
        XCTAssertEqual(failure.error.code, .revisionConflict)
        XCTAssertFalse(failure.error.retryable, "a conflict must not be retried blindly")
        XCTAssertEqual(failure.error.detail?["actualRevision"]?.stringValue, "9")
        for case let .string(key) in failure.error.detail?.fields.keys.sorted().map { JSONValue.string($0) } ?? [] {
            XCTAssertTrue(ProtocolCodec.errorDetailAllowedKeys.contains(key), "\(key) is not allowed")
        }
    }

    func testUnknownFieldsCodesAndTopicsSurvive() throws {
        let case1 = try fixture("unknown.json")
        guard case .success(let extra) = ProtocolCodec.frame(case1["frameWithUnknownFields"] ?? .null),
              case .success(let body) = extra else { return XCTFail("expected a success frame") }
        XCTAssertEqual(body.additional["hostFeature"], .object(["enabled": .bool(true)]),
                       "a newer host's addition must be carried, not dropped")

        guard let decoded = RpcError.decode(case1["unknownCode"] ?? .null) else {
            return XCTFail("the unknown code object must still decode")
        }
        XCTAssertEqual(decoded.code, .other("QUOTA_EXHAUSTED"))
        XCTAssertEqual(decoded.code.text, "QUOTA_EXHAUSTED", "the text is what the user gets told")
        XCTAssertFalse(decoded.code.isRetryableByDefault)
        XCTAssertEqual(decoded.json["code"]?.stringValue, "QUOTA_EXHAUSTED")

        guard case .success(let later) = ProtocolCodec.frame(case1["unknownEvent"] ?? .null),
              case .event(let event) = later else { return XCTFail("expected an event frame") }
        XCTAssertEqual(event.event, "some.newer.topic")
        XCTAssertEqual(event.seq, Quantity("42"))
        XCTAssertEqual(case1["refusedUnknownMutating"]?["method"]?.stringValue,
                       "terminal.frobnicate_task")
    }

    func testRejectedFrameShapes() throws {
        let rejected = try fixture("terminal.json")["frameVectors"]?["rejected"]?.fields ?? [:]
        // The blank-line rule lives in the byte path, where size and UTF-8 are known.
        let blank = Data((rejected["empty"]?.stringValue ?? "   ").utf8)
        XCTAssertEqual(ProtocolCodec.decodeLine(blank), .failure(.empty))
        for key in ["noMethod", "noVersion", "numericSeq"] {
            guard case .failure(let failure) = ProtocolCodec.frame(rejected[key] ?? .null) else {
                return XCTFail("\(key) must be refused")
            }
            guard case .malformed = failure else {
                return XCTFail("\(key) failed as \(failure), expected malformed")
            }
        }
        // A status nobody knows stays verbatim in `result` rather than defaulting.
        guard case .success(let parsed) = ProtocolCodec.frame(rejected["unknownStatus"] ?? .null),
              case .success(let body) = parsed else { return XCTFail("expected success") }
        XCTAssertEqual(body.result["status"]?.stringValue, "vibrating")
        XCTAssertNil(TaskSnapshot.decode(.object([
            "id": .string("t"), "projectId": .string("p"),
            "status": .string("vibrating"), "agent": .object(["builtIn": .string("codex")]),
        ])), "an unrecognised status must be refused, never defaulted")
    }

    func testTransportLimits() throws {
        let oversized = Data(repeating: 0x20, count: ProtocolCodec.maxFrameBytes + 1)
        XCTAssertEqual(ProtocolCodec.decodeLine(oversized),
                       .failure(.tooLarge(bytes: ProtocolCodec.maxFrameBytes + 1,
                                          limit: ProtocolCodec.maxFrameBytes)))
        XCTAssertEqual(ProtocolCodec.decodeLine(Data([0xFF, 0xFE, 0x00, 0x01])), .failure(.notUtf8))
        XCTAssertEqual(ProtocolCodec.decodeLine(Data()), .failure(.empty))
    }

    func testMax64BitCursorRoundTripsExactly() throws {
        let accepted = try fixture("terminal.json")["frameVectors"]?["accepted"]?["maxU64Seq"] ?? .null
        guard case .success(let decoded) = ProtocolCodec.frame(accepted),
              case .event(let event) = decoded else { return XCTFail("expected an event frame") }
        XCTAssertEqual(event.seq.text, "18446744073709551615")
        XCTAssertEqual(event.seq.uint64Value, .max)
        let line = try ProtocolCodec.encodeLine(.event(event))
        guard case .success(let again) = ProtocolCodec.parse(line), case .event(let second) = again else {
            return XCTFail("re-decode must work")
        }
        XCTAssertEqual(second, event, "a cursor that loses precision is silent data loss")
    }

    // MARK: - terminal

    func testBase64VectorsFromTheArtifact() throws {
        let vectors = try fixture("terminal.json")["base64"]?.fields ?? [:]
        for vector in vectors["valid"]?.arrayValue ?? [] {
            let text = vector["text"]?.stringValue ?? ""
            let expected = (vector["bytes"]?.arrayValue ?? []).compactMap(\.numberText).map { UInt8($0)! }
            XCTAssertEqual(BytesBase64(text)?.bytes, expected, "\(text) decoded wrongly")
        }
        for case let .string(text) in vectors["invalid"]?.arrayValue ?? [] {
            XCTAssertNil(BytesBase64(text), "\(text) must not decode")
        }
        // The runtime's own reader is the counter-example: it accepts what the
        // published table refuses, which is why the table is shared rather than each
        // language paraphrasing its own idea of base64.
        XCTAssertNil(BytesBase64("Y WJj"))
        XCTAssertEqual(Data(base64Encoded: "Y WJj", options: [.ignoreUnknownCharacters])?.count, 3)
    }

    func testTerminalPlane() throws {
        let case1 = try fixture("terminal.json")
        guard case .success(let outputFrame) = ProtocolCodec.frame(case1["output"] ?? .null),
              case .event(let event) = outputFrame,
              let output = TerminalOutput.decode(event.data) else {
            return XCTFail("terminal.output must decode")
        }
        XCTAssertEqual(output.identity.taskId, "t")
        XCTAssertEqual(output.identity.generation.uint64Value, 2)
        XCTAssertEqual(output.bytes?.bytes, Array("abc".utf8))
        XCTAssertNil(output.reset, "an absent flag stays absent")

        guard case .success(let gapFrame) = ProtocolCodec.frame(case1["gap"] ?? .null),
              case .event(let event) = gapFrame,
              let gap = TerminalGap.decode(event.data) else {
            return XCTFail("terminal.gap must decode")
        }
        XCTAssertEqual(gap.reason, .snapshotRequired)
        XCTAssertTrue(gap.reset, "a compaction must tell the renderer to reset")
        XCTAssertEqual(gap.truncated, true)

        guard let lease = TerminalLease.decode(case1["lease"] ?? .null) else {
            return XCTFail("the lease must decode")
        }
        XCTAssertEqual(lease.holder, "swiftui-window-3")
        XCTAssertEqual(lease.acquiredAt, "1760000000000", "kept as text so no bit is lost")
        XCTAssertFalse(TerminalResize(cols: 0, rows: 24).isMeaningful)
        XCTAssertTrue(TerminalResize(cols: 80, rows: 24).isMeaningful)
    }

    // MARK: - tasks and sessions

    func testResumeTableFromTheArtifact() throws {
        let rule = try fixture("legacy-task.json")["resumeRule"]?.fields ?? [:]
        let record = { (status: String, transcript: Bool, discarded: Bool) in
            var fields: [String: JSONValue] = [
                "id": .string("t"), "projectId": .string("p"), "status": .string(status),
                "agent": .object(["builtIn": .string("codex")]),
            ]
            if transcript {
                fields["sessionOwner"] = .object([
                    "family": .string("codex"), "sessionId": .string("s1"),
                ])
            }
            if discarded { fields["worktreeDiscarded"] = .bool(true) }
            return TaskSnapshot.decode(.object(fields))
        }
        var checked = 0
        for (key, transcript) in [("withTranscript", true), ("withoutTranscript", false)] {
            for (status, expected) in rule[key]?.fields ?? [:] {
                XCTAssertEqual(record(status, transcript, false)?.canResume, expected.boolValue,
                               "\(status) transcript=\(transcript)")
                checked += 1
            }
        }
        XCTAssertGreaterThanOrEqual(checked, 13)
        XCTAssertEqual(record("done", true, true)?.canResume,
                       rule["discardedWorktreeWithTranscript"]?.boolValue)
    }

    /// ADR-028: an agent carries two families. `content-derived` is deliberately not a
    /// family name — if it ever decoded as one, the split would collapse back into the
    /// single field that made `claude_gpt55` ambiguous to begin with.
    func testFamilySplitNamesThreeFieldsAndRejectsAFakeFamily() throws {
        let case1 = try fixture("legacy-task.json")
        let split = case1["familySplit"] ?? .null
        XCTAssertEqual(split["fields"]?["launch"]?.stringValue, "launchFamily")
        XCTAssertEqual(split["fields"]?["session"]?.stringValue, "sessionFamily")
        XCTAssertEqual(split["fields"]?["resume"]?.stringValue, "resumeFamily")
        let names = [split["fields"]?["launch"]?.stringValue,
                     split["fields"]?["session"]?.stringValue,
                     split["fields"]?["resume"]?.stringValue]
        XCTAssertEqual(Set(names.compactMap { $0 }).count, 3,
                       "one field carrying two of these answers is what ADR-028/029 prevent")

        let builtIn = split["builtIn"]?.objectValue ?? [:]
        XCTAssertEqual(Set(builtIn.keys), Set(BuiltInAgent.allCases.map(\.rawValue)),
                       "every built-in agent must carry all three answers")
        for agent in BuiltInAgent.allCases {
            guard let row = builtIn[agent.rawValue]?.objectValue else {
                XCTFail("missing familySplit row for \(agent.rawValue)"); continue
            }
            for key in ["launch", "session", "resume"] {
                let value = row[key]?.stringValue ?? ""
                XCTAssertTrue(value == "content-derived" || ProtocolFamily(rawValue: value) != nil,
                              "\(agent.rawValue).\(key) = \"\(value)\" is neither a family nor the placeholder")
            }
            XCTAssertEqual(row["session"]?.stringValue, agent.family.rawValue,
                           "Swift's own family must be the session half, not the launch half")
        }
        let gpt55 = builtIn["claude_gpt55"]?.objectValue ?? [:]
        XCTAssertEqual(gpt55["resume"]?.stringValue, "codex",
                       "Claude transcript, codex --resume: this is why the switch is a handoff")
        XCTAssertNotEqual(gpt55["resume"]?.stringValue, gpt55["session"]?.stringValue)
        XCTAssertNil(ProtocolFamily(rawValue: "content-derived"))
        XCTAssertEqual(split["missingFieldRule"]?.stringValue,
                       "derive-from-host then backfill-on-write; never a batch rewrite of stored tasks")
    }

    func testLegacyTaskReadsWithoutAMigration() throws {
        let case1 = try fixture("legacy-task.json")
        guard let task = TaskSnapshot.decode(case1["stored"] ?? .null) else {
            return XCTFail("a legacy record must read")
        }
        XCTAssertEqual(task.status, .interrupted)
        XCTAssertEqual(task.agent.declaredFamily, .codex)
        XCTAssertFalse(task.hasSession)
        XCTAssertFalse(task.canResume, "no transcript means nothing to resume")
        XCTAssertNil(task.sessionOwner)
        XCTAssertEqual(task.additional["sessionCodexLike"], .bool(true),
                       "legacy fields survive in `additional`")
        XCTAssertEqual(case1["expectations"]?["canResume"]?.boolValue, task.canResume)
        XCTAssertEqual(task.revision, Quantity("0"), "an absent counter reads as 0, not a guess")

        let pathOnly = TaskSnapshot.decode(.object([
            "id": .string("t"), "projectId": .string("p"), "status": .string("done"),
            "agent": .object(["builtIn": .string("omp")]),
            "sessionOwner": .object([
                "family": .string("omp"), "sessionId": .string(""), "path": .string("/s.jsonl"),
            ]),
        ]))
        XCTAssertEqual(pathOnly?.hasSession, true, "an id or a path counts, as on the shipping client")
        XCTAssertEqual(pathOnly?.canResume, true)
    }

    func testSessionOwnershipAndOpaqueContent() throws {
        let case1 = try fixture("session.json")
        let owner = SessionOwner.decode(case1["owner"] ?? .null)
        XCTAssertEqual(owner?.family, .omp)
        XCTAssertEqual(owner?.source, .native)
        XCTAssertEqual(owner?.recordedBy, "my-codex-like-profile")
        let handoff = SessionOwner.decode(case1["handoff"] ?? .null)
        XCTAssertEqual(handoff?.source, .handoff)
        XCTAssertEqual(handoff?.originSessionId, "s1")
        XCTAssertNil(handoff?.path, "an absent path stays absent, not null")

        guard let page = SessionPage.decode(case1["page"] ?? .null) else {
            return XCTFail("the page must decode")
        }
        XCTAssertEqual(page.nextCursor, "opaque-cursor-2")
        XCTAssertTrue(page.hasMore)
        let blocks = page.messages.first?.blocks ?? []
        XCTAssertEqual(blocks.count, 2)
        XCTAssertEqual(blocks.first, .text(kind: "text", text: "kept verbatim"))
        guard case .some(.unknown(let opaque)) = blocks.last else {
            return XCTFail("an unrecognised block must stay opaque")
        }
        XCTAssertEqual(opaque.kind, "mystery_tool")
        XCTAssertEqual(opaque.sourceId, "b7")
        XCTAssertEqual(opaque.originFamily, .claude)
    }

    // MARK: - surfaces

    private func methodRows() throws -> [[String: JSONValue]] {
        (try document("methods.schema.json")["methods"]?.arrayValue ?? []).map(\.fields)
    }

    /// The list is `aeroric-protocol/src/methods.rs`; each name fits the pattern
    /// the envelope publishes for `method`.
    func testMethodSurfaceIsTheRustTable() throws {
        let methods = try document("methods.schema.json")
        let rows = try methodRows()
        XCTAssertEqual(number(methods["count"]), rows.count)
        XCTAssertGreaterThan(rows.count, 500)
        let names = rows.compactMap { $0["name"]?.stringValue }
        XCTAssertEqual(names.count, rows.count, "row without a name")
        XCTAssertEqual(Set(names).count, names.count, "two methods share a wire name")
        let request = try document("envelope.schema.json")["frameKinds"]?["request"]
        let pattern = try XCTUnwrap(request?["properties"]?["method"]?["pattern"]?.stringValue)
        for name in names {
            XCTAssertNotNil(name.range(of: pattern, options: .regularExpression), name)
        }
        for wrong in ["", "task/run", "task.", ".run", "task..run", "task run"] {
            XCTAssertNil(wrong.range(of: pattern, options: .regularExpression), wrong)
        }
        for name in ["handshake", "canvas.boards.create", "agentConnections.load", "task.run"] {
            XCTAssertTrue(names.contains(name), name)
        }
        XCTAssertFalse(names.contains("terminal.run_task"), "the host registers `task.run`")
    }

    /// A row that names a schema file is described there, and every method such a
    /// file describes has a row that says so.
    func testDescribedMethodsPointAtTheirSchema() throws {
        var pointed: [String: Set<String>] = [:]
        for row in try methodRows() {
            if let file = row["schema"]?.stringValue, let name = row["name"]?.stringValue {
                pointed[file, default: []].insert(name)
            }
        }
        XCTAssertEqual(Set(pointed.keys), [
            "session-submission.schema.json", "legacy-cleanup.schema.json", "session-live.schema.json",
        ])
        for (file, names) in pointed {
            let described = Set((try document(file)["methods"]?.fields ?? [:]).keys)
            XCTAssertEqual(names, described, file)
        }
    }

    /// `injected` rows are the ones the app's own host does not answer. Never a
    /// third word, and no row for a method every host refuses (deleted 2026-12-22).
    func testEachMethodSaysWhichHostsOfferIt() throws {
        var byOffer: [String: Set<String>] = [:]
        for row in try methodRows() {
            byOffer[row["offered"]?.stringValue ?? "?", default: []].insert(row["name"]?.stringValue ?? "?")
        }
        XCTAssertEqual(Set(byOffer.keys), ["product", "injected"])
        XCTAssertTrue(byOffer["product"]?.contains("session.list") ?? false)
        let injected = byOffer["injected"] ?? []
        for name in injected {
            XCTAssertTrue(["maintenance", "ide", "adapters", "session"].contains(name.prefix { $0 != "." }), name)
        }
        XCTAssertTrue(injected.contains("maintenance.get_notifications"))
        XCTAssertTrue(injected.contains("ide.lsp_hover"))
        XCTAssertFalse(byOffer.values.contains { $0.contains("connections.run_wsl_task") })
    }

    func testHostCapabilityReportDrivesTheUI() throws {
        let report = HostCapabilities.decode(.object([
            "protocolVersion": .number("1"), "buildVersion": .string("1.4.9"),
            "capabilities": .object([
                "wsl": .object(["name": .string("wsl"), "enabled": .bool(false),
                                "note": .string("本机没有 WSL")]),
                "ssh": .object(["name": .string("ssh"), "enabled": .bool(true)]),
            ]),
        ]))
        XCTAssertEqual(report?.protocolVersion, 1)
        XCTAssertEqual(report?.enabled("wsl"), false)
        XCTAssertEqual(report?.reason(for: "wsl"), "本机没有 WSL")
        XCTAssertEqual(report?.reason(for: "absent"), "absent is not reported by this host")
        XCTAssertEqual(report?.enabled("ssh"), true)
    }

    /// ADR-007 in Swift: the bridge table must cover each of the 38 legacy channels
    /// exactly once, and an undecided row must not look decided. `events[]` 里以 v1
    /// 主题名直接发出的字面量（P8-03 刀六起的双发接线）不属于"旧通道"，不参与这条
    /// 覆盖判据——与 `aeroric-protocol` 的 `export-schema` 同一口径（P8-04 刀三）。
    func testEventTopicTableBridgesEveryLegacyChannel() throws {
        let topics = try document("event-topics.schema.json")
        let rows = topics["rows"]?.arrayValue ?? []
        XCTAssertEqual(rows.count, 39)
// P8-02 刀六 agent 两条+P8-03 刀六 remote 四条 mapped(3→9)
        // +P8-04 刀二/刀三两条(usage.statistics_updated / weekly.report_progress,9→11);
        // P8-05 切片九十七/九十九/一百零三 三条(dbx.production_confirm_requested /
        // notebook.rag_index_progress / dbx.transfer_progress,11→14),pending 27→24;
        // remote.task_request not-forwarded。
        XCTAssertEqual(number(topics["mapped"]), 14)
        XCTAssertEqual(number(topics["pending"]), 24)
        var claimed: [String: Int] = [:]
        for row in rows {
            let fields = row.fields
            let topic = fields["topic"]?.stringValue ?? "?"
            XCTAssertNotNil(topic.range(of: "^[a-z0-9_]+\\.[a-z0-9_]+$", options: .regularExpression), topic)
            for case let .string(channel) in fields["legacyChannels"]?.arrayValue ?? [] {
                claimed[channel, default: 0] += 1
            }
            if fields["status"]?.stringValue == "mapped" {
                XCTAssertTrue(fields["source"]?.stringValue?.contains("§") ?? false, "\(topic) is mapped without a source")
                let payload = fields["payload"]?.stringValue ?? ""
                XCTAssertTrue(payload.hasPrefix("reshaped:") || payload.hasPrefix("verbatim"), "\(topic) has no payload statement")
            } else {
                XCTAssertTrue((fields["plannedDirection"]?.stringValue ?? "").hasPrefix("pending"),
                              "\(topic) is undecided yet states a direction")
            }
        }
        XCTAssertEqual(claimed.count, 38)
        let topicNames = Set(rows.compactMap { $0.fields["topic"]?.stringValue })
        for case let .object(fields) in try document("events.schema.json")["events"]?.arrayValue ?? [] {
            guard let name = fields["name"]?.stringValue else { continue }
            if topicNames.contains(name) { continue }
            XCTAssertEqual(claimed[name], 1, "\(name) must be claimed by exactly one topic")
        }
    }

    func testEventSurfaceIsCountable() throws {
        let events = try document("events.schema.json")
        let rows = events["events"]?.arrayValue ?? []
        XCTAssertEqual(number(events["count"]), rows.count)
        // P8-03 刀六两条 v1 字面量＋P8-04 刀三一条（`weekly.report_progress`）：38→41。
        XCTAssertEqual(rows.count, 41)
        let names = rows.compactMap { $0.fields["name"]?.stringValue }
        XCTAssertEqual(Set(names).count, names.count)
        XCTAssertTrue(names.contains("task-status"))
    }

    func testPublishedStorageRejectionsMatchSwiftTable() throws {
        // ADR-011: three refusals, two answers. Row order is part of the contract, so a
        // renamed or reordered rejection fails here rather than in a user's retry loop.
        let envelope = try document("envelope.schema.json")
        let constants = envelope["constants"]?.fields ?? [:]
        let rows = constants["storageRejections"]?.arrayValue ?? []
        XCTAssertEqual(rows.count, ProtocolCodec.storageRejections.count)
        XCTAssertEqual(rows.count, 3)
        for (row, swift) in zip(rows, ProtocolCodec.storageRejections) {
            let fields = row.fields
            XCTAssertEqual(fields["rejection"]?.stringValue, swift.rejection)
            XCTAssertEqual(fields["code"]?.stringValue, swift.code.text)
            XCTAssertEqual(fields["detailKeys"]?.arrayValue?.compactMap(\.stringValue),
                           swift.detailKeys)
            XCTAssertEqual(fields["retryable"]?.boolValue, swift.retryable)
            for key in swift.detailKeys {
                XCTAssertTrue(ProtocolCodec.errorDetailAllowedKeys.contains(key),
                              "\(key) is not in the ADR-008 allowlist")
            }
        }
        XCTAssertTrue(ProtocolCodec.storageRejectionIsRetryable("BUSY"))
        XCTAssertFalse(ProtocolCodec.storageRejectionIsRetryable("IO_ERROR"),
                       "moving a data directory is not something a retry can do")
        XCTAssertFalse(ProtocolCodec.storageRejectionIsRetryable("REVISION_CONFLICT"))
        XCTAssertFalse(ProtocolCodec.storageRejectionIsRetryable("SOMETHING_NEW"))
    }

}
