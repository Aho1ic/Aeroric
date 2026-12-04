import Foundation

/// M4 (2026-12-04): 有事要你决定 on the phone — the Mac's `attention.list`,
/// settled from here: a delegation's criteria 通过 / 未通过
/// (`checkpoint.setObligation` on the child), a review's held findings sent
/// on (`review.send`), and a deliverable previewed (`artifacts.read`, up to
/// the Mac's limit). Approvals keep their own rows (`pendingApprovals`).
public struct CompanionAttentionItem: Identifiable, Equatable, Sendable {
    public struct Criterion: Identifiable, Equatable, Sendable {
        public var id: String
        public var text: String
        /// `open` `passed` `failed` `unknown`.
        public var state: String
        public var stale: Bool
        /// Not settled: unchecked, or a pass gone stale.
        public var isOpen: Bool { stale || !(state == "passed" || state == "failed") }
    }

    public struct Deliverable: Identifiable, Equatable, Sendable {
        public var artifactId: String
        public var path: String
        public var version: Int
        public var id: String { "\(artifactId)@\(version)" }
        public var name: String { path.split(separator: "/").last.map(String.init) ?? path }
    }

    public var id: String
    /// `approval` `question` `acceptance` `review`.
    public var kind: String
    public var taskId: String
    public var summary: String
    /// Acceptance: the child session the criteria belong to.
    public var childTaskId: String?
    public var criteria: [Criterion]
    public var deliverables: [Deliverable]
    /// Review: its state (`waitingSend` `escalated` `settled`), round and findings.
    public var reviewState: String?
    public var round: Int?
    public var findings: [String]

    public init(id: String, kind: String, taskId: String, summary: String, childTaskId: String? = nil,
                criteria: [Criterion] = [], deliverables: [Deliverable] = [], reviewState: String? = nil,
                round: Int? = nil, findings: [String] = []) {
        self.id = id
        self.kind = kind
        self.taskId = taskId
        self.summary = summary
        self.childTaskId = childTaskId
        self.criteria = criteria
        self.deliverables = deliverables
        self.reviewState = reviewState
        self.round = round
        self.findings = findings
    }

    /// From `attention.list`'s answer (`{items: [...]}`).
    public static func list(_ json: String) -> [CompanionAttentionItem] {
        guard let object = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any],
              let items = object["items"] as? [[String: Any]] else { return [] }
        return items.compactMap { f in
            guard let id = f["id"] as? String, let kind = f["kind"] as? String,
                  let task = f["taskId"] as? String else { return nil }
            let card = f["delegation"] as? [String: Any]
            let criteria = (card?["acceptance"] as? [[String: Any]] ?? []).compactMap { a -> Criterion? in
                guard let cid = a["id"] as? String else { return nil }
                return Criterion(id: cid, text: a["text"] as? String ?? "", state: a["state"] as? String ?? "open",
                                 stale: a["stale"] as? Bool ?? false)
            }
            let deliverables = (card?["artifacts"] as? [[String: Any]] ?? []).compactMap { a -> Deliverable? in
                guard let aid = a["artifactId"] as? String, let version = (a["version"] as? NSNumber)?.intValue
                else { return nil }
                return Deliverable(artifactId: aid, path: a["path"] as? String ?? aid, version: version)
            }
            let review = f["review"] as? [String: Any]
            let findings = (review?["findings"] as? [[String: Any]] ?? []).compactMap { $0["text"] as? String }
            return CompanionAttentionItem(
                id: id, kind: kind, taskId: task, summary: f["summary"] as? String ?? "",
                childTaskId: card?["childTaskId"] as? String, criteria: criteria, deliverables: deliverables,
                reviewState: review?["state"] as? String, round: (review?["round"] as? NSNumber)?.intValue,
                findings: findings)
        }
    }

    /// What the phone can do about it here; nil sends the user to the Mac.
    public var canSettleHere: Bool {
        switch kind {
        case "acceptance": childTaskId != nil && criteria.contains(where: \.isOpen)
        case "review": reviewState == "waitingSend"
        default: false
        }
    }

    /// Said under a row the phone cannot settle.
    public var elsewhere: String? {
        switch kind {
        case "review" where reviewState != "waitingSend": "在会话里回复写代码的 Agent，或到 Mac 上处理"
        case "question": "到 Mac 上回答"
        default: nil
        }
    }
}

/// M4: a deliverable being read for Quick Look.
public struct CompanionArtifactPreview: Equatable, Sendable {
    public enum State: Equatable, Sendable {
        case loading
        /// Written to this file.
        case ready(URL)
        case failed(String)
    }

    public var taskId: String
    public var artifactId: String
    public var version: Int
    public var name: String
    public var state: State
    var bytes: Data = Data()
}

extension CompanionStore {
    /// 通过 / 未通过 one of a delegation's criteria.
    public func settleCriterion(_ item: CompanionAttentionItem, criterionId: String, passed: Bool) throws {
        let epoch = try requireMacOnline()
        guard let child = item.childTaskId else { throw CompanionActionError.unknownTask(item.taskId) }
        let command = issueDecision("checkpoint.setObligation",
                                    ["taskId": child, "id": criterionId, "state": passed ? "passed" : "failed",
                                     "projectId": projectOfTask(child) ?? projectOfTask(item.taskId) ?? ""],
                                    epoch: epoch)
        attentionActions[item.id] = CompanionDecisionAction(commandId: command.commandId, state: .sending,
                                                            what: passed ? "标记通过" : "标记未通过")
    }

    /// 发给写代码的会话: a review's held findings go on.
    public func sendReview(_ item: CompanionAttentionItem) throws {
        let epoch = try requireMacOnline()
        let command = issueDecision("review.send",
                                    ["taskId": item.taskId, "projectId": projectOfTask(item.taskId) ?? ""],
                                    epoch: epoch)
        attentionActions[item.id] = CompanionDecisionAction(commandId: command.commandId, state: .sending,
                                                            what: "发出审查意见")
    }

    /// Read a deliverable slice by slice, then hand it to Quick Look.
    public func openDeliverable(_ item: CompanionAttentionItem, _ deliverable: CompanionAttentionItem.Deliverable) {
        guard let child = item.childTaskId else { return }
        artifactPreview = CompanionArtifactPreview(taskId: child, artifactId: deliverable.artifactId,
                                                   version: deliverable.version, name: deliverable.name,
                                                   state: .loading)
        onRead?(.artifact(taskId: child, artifactId: deliverable.artifactId, version: deliverable.version, offset: 0))
    }

    public func closeDeliverable() {
        artifactPreview = nil
    }

    func projectOfTask(_ taskId: String) -> String? {
        tasks.first { $0.id == taskId }?.projectId
    }

    /// `attention.list`'s answer.
    func applyAttention(_ answer: String) {
        attention = CompanionAttentionItem.list(answer)
        attentionError = nil
        // A row that is gone or settled needs no note any more.
        attentionActions = attentionActions.filter { key, action in
            action.state != .done && attention.contains { $0.id == key }
        }
    }

    /// One slice of the deliverable being read; the next is asked for until
    /// the end, then it is written where Quick Look can open it.
    func applyArtifactSlice(_ read: CompanionRead, answer: String) {
        guard case let .artifact(taskId, artifactId, version, _) = read, var preview = artifactPreview,
              preview.taskId == taskId, preview.artifactId == artifactId, preview.version == version,
              preview.state == .loading else { return }
        guard let object = (try? JSONSerialization.jsonObject(with: Data(answer.utf8))) as? [String: Any],
              let content = object["content"] as? String else {
            preview.state = .failed("Mac 的回答读不懂")
            artifactPreview = preview
            return
        }
        let encoding = object["encoding"] as? String ?? "utf8"
        let bytes = encoding == "base64" ? Data(base64Encoded: content) : Data(content.utf8)
        guard let bytes else {
            preview.state = .failed("内容解不开")
            artifactPreview = preview
            return
        }
        preview.bytes.append(bytes)
        if let next = (object["nextOffset"] as? NSNumber)?.intValue {
            artifactPreview = preview
            onRead?(.artifact(taskId: taskId, artifactId: artifactId, version: version, offset: next))
            return
        }
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("aeroric-artifacts", isDirectory: true)
            .appendingPathComponent("\(artifactId)@\(version)", isDirectory: true)
        do {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let file = dir.appendingPathComponent(preview.name)
            try preview.bytes.write(to: file, options: .atomic)
            preview.bytes = Data()
            preview.state = .ready(file)
        } catch {
            preview.state = .failed("存不下：\(error.localizedDescription)")
        }
        artifactPreview = preview
    }

    func artifactFailed(_ read: CompanionRead, message: String) {
        guard case let .artifact(taskId, artifactId, version, _) = read, var preview = artifactPreview,
              preview.taskId == taskId, preview.artifactId == artifactId, preview.version == version else { return }
        let tooLarge = "ARTIFACT_TOO_LARGE: "
        preview.state = .failed(message.contains(tooLarge)
            ? String(message[message.range(of: tooLarge)!.upperBound...]) : "读不到：\(message)")
        preview.bytes = Data()
        artifactPreview = preview
    }
}

/// M4: what became of a decision sent from the phone.
public struct CompanionDecisionAction: Equatable, Sendable {
    public var commandId: String
    public var state: CompanionTaskAction.State
    public var what: String

    public var note: String {
        switch state {
        case .sending: "正在\(what)…"
        case .done: "已\(what)"
        case let .failed(why): "没能\(what)：\(why)"
        }
    }
}
