import AeroricProtocol
@testable import AeroricUI
import XCTest

/// R1-2: the delivery bar says nothing while things arrive, and one line for
/// the most pressing group otherwise.
final class DeliveryTests: XCTestCase {
    private func item(_ id: String, _ state: String, kind: String = "delegation", reason: String? = nil,
                      at: UInt64 = 1) -> LiveDelivery {
        LiveDelivery(id: id, taskId: "t", kind: kind, label: "委派 · 结果", state: state, reason: reason,
                     createdMs: at, updatedMs: at)
    }

    func testNothingIsSaidWhileEverythingArrives() {
        XCTAssertNil(DeliveryText.notice([item("a", "delivered"), item("b", "sending"), item("c", "waiting")]))
    }

    func testFailedComesFirstThenUnknownThenPaused() {
        let failed = DeliveryText.notice([item("p", "paused"), item("f", "failed", reason: "Claude 未登录")])
        XCTAssertEqual(failed?.text, "没送达：Claude 未登录")
        XCTAssertEqual(failed?.ids, ["f"])
        XCTAssertEqual(failed?.actions.map(\.title), ["重试", "丢弃"])
        let unknown = DeliveryText.notice([item("p", "paused"), item("u", "unknown", reason: "会话记录里没找到")])
        XCTAssertEqual(unknown?.text, "委派 · 结果 不确定是否送达 · 会话记录里没找到")
        let paused = DeliveryText.notice([item("p", "paused"), item("q", "paused", at: 2)])
        XCTAssertEqual(paused?.text, "2 条未发出（你按了停止）")
        XCTAssertEqual(paused?.ids, ["p", "q"])
        XCTAssertEqual(DeliveryText.method(.resume), "delivery.resume")
    }

    /// R1-3a: the slash menu and the permission picker read the table.
    @MainActor func testTheCapabilityTableGreysWhatIsNotSupported() {
        let claude = LiveCapabilities([
            LiveCapabilityEntry(feature: "review", state: "no", note: "Claude 没有内置审查"),
            LiveCapabilityEntry(feature: "compact", state: "yes"),
            LiveCapabilityEntry(feature: "permAsk", state: "yes", note: "由 Claude 把关 · 无沙盒"),
        ])
        let review = SlashCommand.suggestions(for: "/re", family: "claude", capabilities: claude).first
        XCTAssertEqual(review?.enabled, false)
        XCTAssertEqual(review?.detail, "Claude 没有内置审查")
        let codexReview = SlashCommand.suggestions(for: "/re", family: "codex").first
        XCTAssertEqual(codexReview?.enabled, true, "no table: the old answer")
        let ask = LivePickerOptions.permissions(current: "ask", capabilities: claude).sections.first?.options.first
        XCTAssertEqual(ask?.trailing, "由 Claude 把关 · 无沙盒")
        XCTAssertTrue(ask?.isEnabled ?? false)
        let plan = SlashCommand.newSessionSuggestions(
            for: "/pl", harness: "omp",
            capabilities: LiveCapabilities([LiveCapabilityEntry(feature: "planMode", state: "unknown")])).first
        XCTAssertEqual(plan?.detail, "以只读规划开始：先出方案再动手 · 未确认")
    }

    /// R1-3a: the login list decodes what the host sends.
    func testAnExpiredLoginMatchesOnlyItsOwnConfiguration() {
        let gateway = ExpiredLogin(id: "claude|local|cfg-x", family: "claude", label: "x", reason: "401", atMs: 1,
                                   configId: "cfg-x")
        let own = ExpiredLogin(id: "claude|local|own", family: "claude", label: "Claude（本机）", reason: "401",
                               atMs: 1, command: "claude")
        XCTAssertNil(NewSessionLayout.expiredLogin([gateway], harness: "claude", configID: "claude"))
        XCTAssertEqual(NewSessionLayout.expiredLogin([gateway], harness: "claude", configID: "agent-config:cfg-x")?.id,
                       gateway.id)
        XCTAssertEqual(NewSessionLayout.expiredLogin([gateway, own], harness: "claude", configID: nil)?.id, own.id)
        XCTAssertNil(NewSessionLayout.expiredLogin([own], harness: "codex", configID: nil))
    }

    func testATurnRecordMatchesTheTranscriptTurnItStartedIn() {
        let records = [LiveTurnRecord(turnId: "u1", startedMs: 10_000, endedMs: 40_000, files: ["a"]),
                       LiveTurnRecord(turnId: "u2", startedMs: 100_000, endedMs: 120_000, files: ["b"], state: "undone")]
        let first = SessionTranscriptStats.TurnStat(startedAt: 11_000, endedAt: 39_000, tokens: 0)
        let far = SessionTranscriptStats.TurnStat(startedAt: 60_000, endedAt: 70_000, tokens: 0)
        XCTAssertEqual(TurnLedgerText.record(for: first, in: records)?.turnId, "u1")
        XCTAssertNil(TurnLedgerText.record(for: far, in: records), "no guess when nothing fits")
        XCTAssertEqual(TurnLedgerText.pending(records), 1)
        XCTAssertEqual(TurnLedgerText.badge("undone"), "已撤销")
        XCTAssertEqual(TurnLedgerText.summary(LiveTurnRecord(turnId: "x", startedMs: 0, endedMs: 0, files: ["a", "b"],
                                                             additions: 18, deletions: 4)), "2 个文件 +18 −4")
    }

    func testAReviewDiffDecodesAndBigFilesFold() {
        let diff = LiveReviewDiff.decode(.object([
            "files": .array([.object([
                "path": .string("a.rs"), "additions": .number("401"), "deletions": .number("0"),
                "hunks": .array([.object([
                    "id": .string("h1"), "header": .string("@@ -1 +1 @@"), "state": .string("stale"),
                    "comment": .string("改名"),
                    "lines": .array([.object(["kind": .string("+"), "text": .string("x"), "new": .number("1")])]),
                ])]),
            ])]),
            "unsent": .number("1"),
        ]))
        let file = diff.files[0]
        XCTAssertEqual(file.hunks[0].lines[0], .init(kind: "+", text: "x", new: 1))
        XCTAssertEqual(diff.unsent, 1)
        XCTAssertTrue(ChangesText.folds(file))
        XCTAssertEqual(ChangesText.state("stale"), "已过期，无法单独拒绝")
        XCTAssertNil(ChangesText.state("pending"))
        XCTAssertEqual(ChangesText.range("@@ -22,7 +22,7 @@ fn client() {"), "@@ -22,7 +22,7 @@")
        XCTAssertEqual(ChangesText.range("no header"), "no header")
        XCTAssertEqual(LiveTurnRecord.decode(.object(["turnId": .string("u"), "rejected": .number("2")]))?.rejected, 2)
    }

    func testATurnPlanDecodes() {
        let plan = LiveTurnPlan.decode(.object([
            "files": .array([.object(["path": .string("a.rs")]), .object(["path": .string("b.rs"), "delete": .bool(true)])]),
            "skipped": .array([.object(["path": .string("c.rs"), "reason": .string("这一轮之后又改过")])]),
        ]))
        XCTAssertEqual(plan.files, [.init(path: "a.rs"), .init(path: "b.rs", delete: true)])
        XCTAssertEqual(plan.skipped.first?.reason, "这一轮之后又改过")
        XCTAssertNil(plan.blocked)
    }

    func testExpiredLoginsDecode() {
        let list = ExpiredLogin.decodeList(.array([.object([
            "id": .string("claude|local|own"), "family": .string("claude"), "label": .string("Claude（本机）"),
            "reason": .string("401"), "atMs": .number("5"), "command": .string("claude"),
        ])]))
        XCTAssertEqual(list.first?.label, "Claude（本机）")
        XCTAssertEqual(list.first?.command, "claude")
        XCTAssertNil(list.first?.configId)
    }

    /// R1-2b Q3: what waits for the turn shows on its own bubble, not the bar.
    func testAUserMessageWaitingForTheTurnIsOnItsBubble() {
        var waiting = item("w", "waiting", kind: "user")
        waiting.mode = "afterTurn"
        XCTAssertNil(DeliveryText.notice([waiting]))
        XCTAssertEqual(DeliveryText.userState(waiting), "等这轮结束后发送")
        XCTAssertNil(DeliveryText.userState(item("d", "delivered", kind: "user")))
    }

    /// R1-2b (Q-S7): after a restart the user's message waits for them.
    func testAfterARestartTheUsersMessageIsUnsent() {
        let unsent = DeliveryText.notice([item("u", "paused", kind: "user", reason: DeliveryText.restarted)])
        XCTAssertEqual(unsent?.text, "1 条消息未发送（Aeroric 重启了）")
        XCTAssertEqual(unsent?.actions.map(\.title), ["发送", "修改", "丢弃"])
        XCTAssertEqual(DeliveryText.userState(item("u", "paused", kind: "user", reason: DeliveryText.restarted)),
                       "未发送")
        let failed = DeliveryText.notice([item("f", "failed", kind: "user", reason: "Claude 未登录")])
        XCTAssertEqual(failed?.actions.map(\.title), ["重试", "修改"])
    }

    /// R1-2b: the echo is bound to its delivery, a queued one survives
    /// history taking over, and a withdrawn one goes.
    func testAQueuedMessageStaysUntilItLandsAndGoesWhenWithdrawn() {
        var model = LiveSessionModel(state: LiveSessionState(
            taskId: "t", live: true, structured: true, family: "codex", sessionId: "th", turnActive: true,
            pending: [], plan: [], model: "gpt-5", permission: "ask", effort: nil, contextUsed: nil,
            contextLimit: nil, inputTokens: nil, outputTokens: nil, latestSeq: 0))
        var queued = item("dv-1", "waiting", kind: "user", at: 1)
        queued.mode = "afterTurn"
        queued.text = "稍后"
        model.restoreDeliveries([queued])
        XCTAssertEqual(model.items.count, 1, "adopted from the queue")
        model.echo("稍后", afterTurn: true, delivery: "dv-1")
        XCTAssertEqual(model.items.count, 1, "not echoed twice")
        model.clearItems()
        XCTAssertEqual(model.items.count, 1, "still queued: kept")
        queued.state = "withdrawn"
        queued.updatedMs = 2
        model.restoreDeliveries([queued])
        XCTAssertTrue(model.items.isEmpty)
    }

    func testDeliveryUpdatesDecodeAndTheLatestWins() throws {
        let update = try LiveSessionUpdate.decode(.object([
            "taskId": .string("t"), "seq": .number("3"), "atMs": .number("5"), "type": .string("delivery"),
            "delivery": .object(["id": .string("dv-1"), "taskId": .string("t"), "state": .string("delivered"),
                                 "evidence": .string("echo"), "label": .string("审查 · 意见"),
                                 "updatedMs": .number("9")]),
        ]))
        guard case let .delivery(delivery) = update.kind else { return XCTFail("\(update.kind)") }
        XCTAssertEqual(DeliveryText.evidence(delivery), "Claude 回显")
        XCTAssertEqual(DeliveryText.state(delivery), "已送达")
        let receipt = try LiveSessionUpdate.decode(.object([
            "taskId": .string("t"), "seq": .number("4"), "atMs": .number("6"), "type": .string("deliveryReceipt"),
            "id": .string("dv-1"), "outcome": .string("delivered"),
        ]))
        guard case .deliveryReceipt = receipt.kind else { return XCTFail("\(receipt.kind)") }
    }

    // R2-3a
    func testABatchUndoNamesItsTurnsAndAStaleConclusionSaysWhy() {
        XCTAssertEqual(TurnLedgerText.span([2, 4, 3]), "第 2–4 轮")
        XCTAssertEqual(TurnLedgerText.span([3]), "第 3 轮")
        XCTAssertNil(TurnLedgerText.span([]))
        let plan = LiveTurnPlan.decode(.object([
            "files": .array([]), "skipped": .array([]), "turns": .array([.string("u2"), .string("u3")]),
        ]))
        XCTAssertEqual(plan.turns, ["u2", "u3"])
        let record = LiveTurnRecord.decode(.object([
            "turnId": .string("u3"), "startedMs": .number("1"), "endedMs": .number("2"),
            "state": .string("undone"), "undoGroup": .string("u2"),
        ]))
        XCTAssertEqual(record?.undoGroup, "u2")

        let stale = LiveStaleConclusion.decodeList(.array([.object([
            "kind": .string("effect"), "key": .string("u1"),
            "files": .array([
                .object(["path": .string("a.txt"), "sinceTurn": .string("u2")]),
                .object(["path": .string("b.txt")]),
                .object(["path": .string("c.txt"), "sinceTurn": .string("u1")]),
            ]),
        ])]))
        XCTAssertEqual(stale.count, 1)
        var cp = LiveCheckpoint(taskId: "t")
        cp.effects = [
            LiveEffect(summary: "a.txt", kind: "changes", turn: 1, status: "verified",
                       evidence: [LiveEvidenceRef(kind: "turnChanges", detail: "u1")]),
            LiveEffect(summary: "a.txt", kind: "changes", turn: 5, status: "verified",
                       evidence: [LiveEvidenceRef(kind: "turnChanges", detail: "u2")]),
        ]
        XCTAssertEqual(StaleText.turnID(of: cp.effects[0]), "u1")
        XCTAssertEqual(StaleText.find(stale, kind: "effect", key: "u1")?.files.count, 3)
        XCTAssertNil(StaleText.find(stale, kind: "obligation", key: "u1"))
        XCTAssertEqual(StaleText.help(stale[0], checkpoint: cp),
                       "依据的文件变了：\na.txt · 第 5 轮起变了\nb.txt · 手动修改或已撤销\nc.txt · 这一轮已撤销")
        XCTAssertEqual(StaleText.header(2), "2 条结论可能已过时")
    }

    // R2-3b
    func testACopyDecodesAndOriginWordsRead() {
        let copy = LiveCopyInfo.decode(.object([
            "copy": .object(["path": .string("/r/.aeroric/worktrees/t"), "origin": .string("/r"),
                             "createdMs": .number("0")]),
            "pending": .number("3"),
        ]))
        XCTAssertEqual(copy?.pending, 3)
        XCTAssertEqual(copy?.origin, "/r")
        XCTAssertNil(LiveCopyInfo.decode(.object(["copy": .null])))
        XCTAssertEqual(ChangesText.state("applied", origin: true), "已带回")
        XCTAssertEqual(ChangesText.state("conflict", origin: true), "冲突")
        XCTAssertEqual(ChangesText.state("rejected", origin: true), "已丢弃")
        XCTAssertEqual(ChangesText.state("rejected"), "已拒绝")
        let diff = LiveReviewDiff(files: [LiveReviewDiff.File(path: "a", hunks: [
            .init(id: "1", header: "", lines: [], state: "pending"),
            .init(id: "2", header: "", lines: [], state: "conflict"),
            .init(id: "3", header: "", lines: [], state: "applied"),
        ])])
        XCTAssertEqual(ChangesText.pending(diff), 2)
        XCTAssertEqual(ChangeScopeChoice.origin.title, "相对原目录")
        XCTAssertEqual(DelegationText.workspace("copy", permission: "auto_edit").hasPrefix("独立副本"), true)
    }

    func testAnIsolatedSubmissionHashesDifferentlyAndReportsItsOption() {
        let plain = NativeTaskSubmission(submissionId: "s", projectId: "p", configurationId: "c",
                                         configurationVersion: "1", agent: "codex", prompt: "hi",
                                         permissionMode: "ask", permissionAgent: "codex", selectedModel: nil)
        let copy = NativeTaskSubmission(submissionId: "s", projectId: "p", configurationId: "c",
                                        configurationVersion: "1", agent: "codex", prompt: "hi",
                                        permissionMode: "ask", permissionAgent: "codex", selectedModel: nil,
                                        isolated: true)
        XCTAssertNotEqual(plain.fingerprint, copy.fingerprint)
        XCTAssertEqual(copy.fingerprintMaterial.last, 2)
        XCTAssertEqual(plain.fingerprintMaterial.last, 0, "evolution=false is the last byte without options")
        XCTAssertEqual(copy.json.fields["isolated"]?.boolValue, true)
        XCTAssertNil(plain.json.fields["isolated"])
    }

    /// 2026-11-06: a project on an SSH host is labelled with its host and path.
    func testARemoteProjectIsLabelledWithItsHost() {
        let id = "0A53E42C-EDEF-4B4F-B16A-89E3E8DA569A"
        XCTAssertEqual(SidebarPreferences.remoteLabel("ssh://\(id)/home", names: [id: "gpu-box"]), "远程项目 · gpu-box · /home")
        XCTAssertEqual(SidebarPreferences.remoteLabel("ssh://\(id)/home"), "远程项目（SSH）· /home", "the id is never shown")
        XCTAssertEqual(SidebarPreferences.remoteLabel("ssh://\(id)"), "远程项目（SSH）")
        XCTAssertNil(SidebarPreferences.remoteLabel("/Users/me/app"))
        XCTAssertNil(SidebarPreferences.remoteLabel(nil))
        XCTAssertEqual(SidebarPreferences.showImportedKey, "sidebar.showImported")
    }
}

/// M3 (2026-12-04): a delivered message says which turn it went into when it
/// did not simply start its own — the same words as the phone's receipt.
final class DeliveredTurnTests: XCTestCase {
    func testASteerOrAQueuedMessageSaysWhichTurnItWentInto() {
        let read = LiveDelivery.decode(.object([
            "id": .string("dv-1"), "taskId": .string("t"), "kind": .string("user"), "mode": .string("now"),
            "state": .string("delivered"), "evidence": .string("protocol"),
            "turn": .object(["turnId": .string("u3"), "steered": .bool(true), "number": .number("3")]),
        ]))
        XCTAssertEqual(read?.turn, LiveDeliveredTurn(turnId: "u3", steered: true, number: 3))
        XCTAssertEqual(read.flatMap(DeliveryText.landed), "已送达 · 插进了第 3 轮")
        XCTAssertNil(LiveDelivery.decode(.object(["id": .string("dv-2"), "state": .string("waiting")]))?.turn)

        var queued = LiveDelivery(id: "dv-3", kind: "user", mode: "afterTurn", state: "delivered")
        XCTAssertNil(DeliveryText.landed(queued), "no turn known, nothing said")
        queued.turn = LiveDeliveredTurn(turnId: "u4", steered: false, number: 4)
        XCTAssertEqual(DeliveryText.landed(queued), "已送达 · 开了第 4 轮")
        var plain = queued
        plain.mode = "now"
        XCTAssertNil(DeliveryText.landed(plain), "sent while idle: it started its own turn")
        queued.state = "accepted"
        XCTAssertNil(DeliveryText.landed(queued))
        XCTAssertEqual(DeliveryText.landedLine(LiveDeliveredTurn(turnId: "x", steered: true)),
                       "已送达 · 插进了正在跑的那一轮")
    }

    /// 1204a V5: history took the live row's place when the turn ended; the
    /// steer's line stays under the same message there.
    func testTheReceiptStaysUnderTheMessageOnceHistoryHoldsIt() {
        var model = LiveSessionModel(state: LiveSessionState(
            taskId: "t", live: true, structured: true, family: "codex", sessionId: "th", turnActive: true,
            pending: [], plan: [], model: "gpt-5", permission: "ask", effort: nil, contextUsed: nil,
            contextLimit: nil, inputTokens: nil, outputTokens: nil, latestSeq: 0))
        var steer = LiveDelivery(id: "dv-1", taskId: "t", kind: "user", mode: "now", text: "Also say STEERED.",
                                 state: "delivered", evidence: "protocol", createdMs: 1, updatedMs: 1)
        steer.turn = LiveDeliveredTurn(turnId: "u2", steered: true, number: 2)
        let plain = LiveDelivery(id: "dv-0", taskId: "t", kind: "user", mode: "now", text: "sleep 90",
                                 state: "delivered", createdMs: 0, updatedMs: 0)
        model.restoreDeliveries([plain, steer])
        model.clearItems()
        let found = model.landedDelivery(forHistoryText: "Also say STEERED.\n")
        XCTAssertEqual(found.flatMap(DeliveryText.landed), "已送达 · 插进了第 2 轮")
        XCTAssertNil(model.landedDelivery(forHistoryText: "sleep 90"), "it started its own turn: nothing to say")
        XCTAssertNil(model.landedDelivery(forHistoryText: "something else"))
    }
}
