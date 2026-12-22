import Foundation

/// Window-owned presentation state. No persistence, discovery or business writes.
public enum SessionDraftScope: Hashable, Sendable {
    case global
    case project(String)

    public var projectID: String? {
        if case let .project(id) = self { return id }
        return nil
    }
}

public struct SessionCapabilities: Equatable, Sendable {
    public var team = false
    public var review = false
    public var evolution = false
    /// B4′ 开工前澄清: the first turn only proposes acceptance criteria. Wired
    /// to the host, so it is not among the not-yet-wired `enabledNames`.
    public var clarify = false
    public init() {}
    /// 目检 1204a: `review` (审查回环) is wired too: the task starts with
    /// its review loop on.
    public var enabledNames: [String] {
        [(team, "团队协作"), (evolution, "任务工具进化")]
            .compactMap { $0.0 ? $0.1 : nil }
    }
}

/// Sanitized configuration projection supplied by the App. This is not a
/// configuration-file parser, profile directory or a new wire protocol.
public struct SessionConfiguration: Identifiable, Equatable, Sendable {
    public var id: String
    public var version: String
    public var title: String
    public var agent: String
    public var harness: String
    public var model: String?
    public var effort: String?
    public var options: TaskDraft.Options
    public var blockedReasons: [String]
    public var requiresModel: Bool
    public var requiresPermissionIdentity: Bool
    /// Third-party models (2026-10-29): the connection serving each, and a
    /// one-line note (context window, known limits) for the menus.
    public var modelConnections: [String: String] = [:]
    public var modelNotes: [String: String] = [:]
    public var modelWindows: [String: UInt64] = [:]

    public init(id: String, version: String, title: String, agent: String,
                model: String?, effort: String?, options: TaskDraft.Options,
                harness: String? = nil, blockedReasons: [String] = [],
                requiresModel: Bool = false, requiresPermissionIdentity: Bool = false) {
        self.id = id
        self.version = version
        self.title = title
        self.agent = agent
        self.harness = harness ?? agent
        self.model = model
        self.effort = effort
        self.options = options
        self.blockedReasons = blockedReasons
        self.requiresModel = requiresModel
        self.requiresPermissionIdentity = requiresPermissionIdentity
    }
}

public struct NewSessionDraft: Equatable, Sendable {
    public enum Submission: Equatable, Sendable {
        case editing
        case sending
        case failed(String)
        case unknown(String)
    }

    public var task = TaskDraft(agent: "", permissionMode: "", prompt: "")
    public var configurationID: String?
    public var configurationVersion: String?
    public var recipeID: String?
    public var capabilities = SessionCapabilities()
    /// Minted before I/O and retained through failure/unknown, never by runTask.
    public private(set) var submissionID: String
    public private(set) var submission: Submission = .editing
    public private(set) var harnessIdentity: String?
    public private(set) var permissionAgent: String?
    /// Review 1124b: a model or effort the entry switched to does not offer
    /// (Claude's entry has no effort), kept so switching back restores it.
    public private(set) var heldModel: String?
    public private(set) var heldEffort: String?
    public var selectedHarness: String { harnessIdentity ?? task.agent }

    public init(submissionID: String = UUID().uuidString) {
        self.submissionID = submissionID
    }

    /// What the composer shows before its scope has a draft. Never a real
    /// identity: CU 2026-10-31 found the whole-value binding writing it into
    /// the book, so a second send reused "unopened" and the host answered
    /// revisionConflict for good.
    public static let placeholderID = "unopened"
    public static var placeholder: NewSessionDraft { NewSessionDraft(submissionID: placeholderID) }

    /// An edit that came from the placeholder keeps the book's identity.
    fileprivate mutating func keepIdentity(of previous: NewSessionDraft) {
        guard submissionID == Self.placeholderID else { return }
        submissionID = previous.submissionID
        submission = previous.submission
    }

    public var isEditable: Bool {
        switch submission {
        case .editing, .failed: true
        case .sending, .unknown: false
        }
    }

    /// Selecting a harness does not choose a profile or import defaults.
    /// Keep the previous choices visible until explicitly selecting a profile.
    public mutating func selectHarness(_ agent: String) {
        guard isEditable, selectedHarness != agent else { return }
        harnessIdentity = agent
        task.agent = agent
    }

    /// 1123: switching harness keeps what the person picked, in the new
    /// harness's terms. The same connection's entry for that harness (a
    /// Codex connection reached over `/v1/responses` becomes its Claude entry
    /// over `/v1/messages`; the gateway converts), else an entry with the
    /// same name, else the harness's first usable one. The model, effort and
    /// a permission the person chose carry over when the new entry offers them.
    public mutating func switchHarness(_ harness: String, configurations: [SessionConfiguration]) {
        guard isEditable else { return }
        let before = (configuration: configurationID, model: task.model, effort: task.effort,
                      permission: task.permissionMode,
                      permissionChosen: !task.permissionMode.isEmpty && permissionAgent == task.agent)
        selectHarness(harness)
        guard let target = Self.counterpart(of: before.configuration, harness: harness, in: configurations)
                ?? NewSessionLayout.firstConfiguration(for: harness, in: configurations) else { return }
        apply(target)
        let model = before.model ?? heldModel
        let effort = before.effort ?? heldEffort
        carry(model: model, effort: effort, into: target)
        heldModel = target.options.models.contains(model ?? "") ? nil : model
        heldEffort = target.options.efforts.contains(effort ?? "") ? nil : effort
        if before.permissionChosen, target.options.permissionModes.contains(before.permission) {
            selectPermission(before.permission)
        }
    }

    /// The configuration's newer version, or after a restart the same entry
    /// again: the id is what the person chose; the version only moves when
    /// the entry is edited. Keeps the model and effort when still offered.
    public mutating func refresh(from configurations: [SessionConfiguration]) {
        guard isEditable, let id = configurationID,
              !configurations.contains(where: { $0.id == id && $0.version == configurationVersion }),
              let current = configurations.first(where: { $0.id == id && $0.harness == selectedHarness }) else { return }
        let before = (model: task.model, effort: task.effort)
        apply(current)
        carry(model: before.model, effort: before.effort, into: current)
    }

    private mutating func carry(model: String?, effort: String?, into configuration: SessionConfiguration) {
        if let model, configuration.options.models.contains(model) { task.model = model }
        if let effort, configuration.options.efforts.contains(effort) { task.effort = effort }
    }

    /// `harness`'s entry for the configuration `id` names, if it has one.
    static func counterpart(of id: String?, harness: String,
                            in configurations: [SessionConfiguration]) -> SessionConfiguration? {
        guard let id else { return nil }
        let usable = configurations.filter { $0.harness == harness && $0.blockedReasons.isEmpty }
        if usable.contains(where: { $0.id == id }) { return usable.first { $0.id == id } }
        // `agent-config:via-<harness>-<connection>`: the same connection.
        let via = NewSessionLayout.connectionPrefix
        if id.hasPrefix(via) {
            let rest = id.dropFirst(via.count)
            if let dash = rest.firstIndex(of: "-"),
               let same = usable.first(where: { $0.id == via + harness + rest[dash...] }) {
                return same
            }
        }
        guard let old = configurations.first(where: { $0.id == id }) else { return nil }
        // A harness's own login stands for the other's own login.
        if !NewSessionLayout.isAgentConfig(old) {
            return usable.first { !NewSessionLayout.isAgentConfig($0) }
        }
        let name = baseTitle(old.title)
        return usable.first { NewSessionLayout.isAgentConfig($0) && baseTitle($0.title) == name }
    }

    /// A title without the harness it names ("GPT 5.5 · Claude" → "GPT 5.5").
    static func baseTitle(_ title: String) -> String {
        let harnesses: Set<String> = ["codex", "claude", "claude code", "dsh", "deepseek harness", "omp"]
        return title.components(separatedBy: " · ")
            .filter { !harnesses.contains($0.trimmingCharacters(in: .whitespaces).lowercased()) }
            .joined(separator: " · ")
    }

    public mutating func apply(_ configuration: SessionConfiguration) {
        guard isEditable, configuration.harness == selectedHarness else { return }
        task.agent = configuration.agent
        harnessIdentity = configuration.harness
        configurationID = configuration.id
        configurationVersion = configuration.version
        task.model = configuration.model
        task.effort = configuration.effort
        // Permissions, prompt, attachments and role choices are independent.
    }

    public mutating func selectPermission(_ mode: String) {
        guard isEditable else { return }
        task.permissionMode = mode
        permissionAgent = task.agent
    }

    fileprivate mutating func renewAfterKnownFailure() {
        guard case .failed = submission else { return }
        submissionID = UUID().uuidString
        submission = .editing
    }

    fileprivate mutating func reconcileRejection(_ reason: String) {
        guard case .unknown = submission else { return }
        submission = .failed(reason)
    }

    public func blockingReasons(scope: SessionDraftScope,
                                configurations: [SessionConfiguration],
                                projectExists: Bool) -> [String] {
        var reasons: [String] = []
        if scope.projectID == nil { reasons.append(TaskDraft.noProjectMessage) }
        else if !projectExists { reasons.append("原项目不可用；草稿已保留，请核对原目标。") }
        guard let configuration = configurations.first(where: {
            $0.id == configurationID && $0.version == configurationVersion && $0.agent == task.agent
        }) else {
            reasons.append(Self.unmatchedReason(configurationID: configurationID, configurations: configurations))
            return reasons + unsupportedReasons
        }
        reasons += configuration.blockedReasons
        if configuration.requiresModel && task.model == nil {
            reasons.append("请明确选择此配置支持的模型；不会假设默认值。")
        }
        if configuration.requiresPermissionIdentity && permissionAgent != task.agent {
            reasons.append("请为当前 Agent 明确选择权限；不会继承其他 Agent 的授权。")
        }
        reasons += task.validate(against: configuration.options).sorted { $0.key < $1.key }.map(\.value)
        if !configuration.options.agents.contains(task.agent)
            || !configuration.options.permissionModes.contains(task.permissionMode) {
            reasons.append("当前配置尚未确认 Harness 或权限能力。")
        }
        if let model = task.model, !configuration.options.models.contains(model) {
            reasons.append("此配置不支持已选模型；请明确重新选择。")
        }
        if let effort = task.effort, !configuration.options.efforts.contains(effort) {
            reasons.append("此配置不支持已选推理强度；请明确重新选择。")
        }
        return reasons + unsupportedReasons
    }

    /// Why no configuration matches, in the words of what the person can do
    /// (round-2 review C1: a project whose draft never picked one read as if
    /// the host were broken).
    static func unmatchedReason(configurationID: String?, configurations: [SessionConfiguration]) -> String {
        if configurations.isEmpty { return "宿主尚未提供 Agent 配置，当前不能发送。" }
        guard let configurationID else { return "请先选一个 Agent 配置。" }
        if configurations.contains(where: { $0.id == configurationID }) {
            return "选的配置已更新到新版本，请重新选一次。"
        }
        return "选的配置已不存在，请重新选择。"
    }

    private var unsupportedReasons: [String] {
        var reasons = capabilities.enabledNames.map { "\($0)尚未接通真实交办能力。" }
        if recipeID != nil { reasons.append("工作配方尚未接通真实交办能力。") }
        if !task.attachmentPaths.isEmpty { reasons.append("附件引用尚未有宿主消费回执，不能随交办忽略。") }
        if task.worktree != nil { reasons.append("工作目录覆盖尚未有宿主消费回执，不能随交办忽略。") }
        return reasons
    }

    public mutating func beginSubmission() -> Bool {
        guard isEditable else { return false }
        submission = .sending
        return true
    }

    public mutating func fail(_ reason: String, acceptanceUnknown: Bool) {
        guard submission == .sending else { return }
        submission = acceptanceUnknown ? .unknown(reason) : .failed(reason)
    }
}

/// A project's form choices only (1123: kept on every choice, not only on a
/// successful submission). Do not keep a copy of the prompt, attachment
/// references, submission identity or worktree.
private struct SuccessfulSessionPreferences: Equatable, Sendable {
    let agent: String
    let harness: String
    let model: String?
    let effort: String?
    let permissionMode: String
    let configurationID: String?
    let configurationVersion: String?
    let recipeID: String?
    let capabilities: SessionCapabilities
    let permissionAgent: String?

    init(_ draft: NewSessionDraft) {
        agent = draft.task.agent
        harness = draft.selectedHarness
        model = draft.task.model
        effort = draft.task.effort
        permissionMode = draft.task.permissionMode
        configurationID = draft.configurationID
        configurationVersion = draft.configurationVersion
        recipeID = draft.recipeID
        capabilities = draft.capabilities
        permissionAgent = draft.permissionAgent
    }

    /// Harness, Agent config, model, effort and permission only. The host's
    /// version of an entry differs by project (the project is part of it), so
    /// a page that already holds the same entry keeps its own version; the
    /// page brings any other up to date (`NewSessionDraft.refresh`).
    /// Review 1209b V2 c: a choice carried from another project read as
    /// "Magpie（已更新，需重选）".
    func restoreWhoAndHow(into draft: inout NewSessionDraft) {
        let ownVersion = draft.configurationID == configurationID ? draft.configurationVersion : nil
        draft.task.agent = agent
        draft.restorePresentationIdentity(harness: harness, permissionAgent: permissionAgent)
        draft.task.model = model
        draft.task.effort = effort
        draft.task.permissionMode = permissionMode
        draft.configurationID = configurationID
        draft.configurationVersion = ownVersion ?? configurationVersion
    }

    func restoreChoices(into draft: inout NewSessionDraft) {
        draft.task.agent = agent
        draft.restorePresentationIdentity(harness: harness, permissionAgent: permissionAgent)
        draft.task.model = model
        draft.task.effort = effort
        draft.task.permissionMode = permissionMode
        draft.configurationID = configurationID
        draft.configurationVersion = configurationVersion
        draft.recipeID = recipeID
        draft.capabilities = capabilities
    }
}

private extension NewSessionDraft {
    /// Harness, Agent config and its version, model, effort and permission.
    mutating func takeWhoAndHow(from other: NewSessionDraft) {
        task.agent = other.task.agent
        harnessIdentity = other.harnessIdentity
        task.model = other.task.model
        task.effort = other.task.effort
        task.permissionMode = other.task.permissionMode
        permissionAgent = other.permissionAgent
        configurationID = other.configurationID
        configurationVersion = other.configurationVersion
    }

    mutating func restorePresentationIdentity(harness: String, permissionAgent: String?) {
        harnessIdentity = harness
        // A retained form choice, never an execution approval or credential.
        self.permissionAgent = permissionAgent
    }
}

/// 2026-11-02: what of a new-session page survives a restart — the words
/// and the choices, never a submission's identity or state.
public struct NewSessionMemo: Codable, Equatable, Sendable {
    public var prompt: String
    public var agent: String
    public var harness: String
    public var model: String?
    public var effort: String?
    public var permissionMode: String
    public var permissionAgent: String?
    public var configurationID: String?
    public var configurationVersion: String?

    init(_ draft: NewSessionDraft) {
        prompt = draft.task.prompt
        agent = draft.task.agent
        harness = draft.selectedHarness
        model = draft.task.model
        effort = draft.task.effort
        permissionMode = draft.task.permissionMode
        permissionAgent = draft.permissionAgent
        configurationID = draft.configurationID
        configurationVersion = draft.configurationVersion
    }

    func draft() -> NewSessionDraft {
        var next = NewSessionDraft()
        next.task.agent = agent
        next.restorePresentationIdentity(harness: harness, permissionAgent: permissionAgent)
        next.task.model = model
        next.task.effort = effort
        next.task.permissionMode = permissionMode
        next.configurationID = configurationID
        next.configurationVersion = configurationVersion
        next.task.prompt = prompt
        return next
    }
}

/// Everything `NewSessionDraftBook` keeps across restarts.
public struct NewSessionMemos: Codable, Equatable, Sendable {
    /// Unsent pages, by project id ("" for the global page).
    public var drafts: [String: NewSessionMemo] = [:]
    /// The last started session's choices, by project id; "" holds the
    /// latest choice made on any page (2026-12-09).
    public var preferences: [String: NewSessionMemo] = [:]
    public init() {}
}

public struct NewSessionDraftBook: Equatable, Sendable {
    private var drafts: [SessionDraftScope: NewSessionDraft] = [:]
    /// Each project's latest choices. 1123: taken on every choice the person
    /// makes, not only when a session starts, so the next new session, a
    /// return to the page and a restart all open with them.
    private var successfulPreferences: [String: SuccessfulSessionPreferences] = [:]
    /// 2026-12-09 (user): who runs the session and how (harness, Agent
    /// config, model, effort, permission) follows the latest choice made on
    /// any new-session page. Picking another project or making a new one
    /// keeps it; a project's own memory and the defaults only fill a page
    /// when nothing was chosen yet. (A scenario recipe and the capability
    /// switches stay per project.)
    private var latestPreferences: SuccessfulSessionPreferences?
    /// Bumped on every change of those choices; a page that saw an older
    /// one takes the latest when it is opened again.
    private var choiceSerial = 0
    private var seenSerial: [SessionDraftScope: Int] = [:]
    /// Pages opened but not touched yet: a restart's saved page replaces them
    /// (the page can open before the saved pages are read back).
    private var untouched: Set<SessionDraftScope> = []
    public init() {}

    public mutating func open(_ scope: SessionDraftScope) {
        guard var next = drafts[scope] else {
            var next = NewSessionDraft()
            if let own = scope.projectID.flatMap({ successfulPreferences[$0] }) { own.restoreChoices(into: &next) }
            latestPreferences?.restoreWhoAndHow(into: &next)
            drafts[scope] = next
            seenSerial[scope] = choiceSerial
            untouched.insert(scope)
            return
        }
        guard let latestPreferences, seenSerial[scope, default: -1] < choiceSerial, next.isEditable else { return }
        latestPreferences.restoreWhoAndHow(into: &next)
        drafts[scope] = next
        seenSerial[scope] = choiceSerial
    }

    public subscript(scope: SessionDraftScope) -> NewSessionDraft? { drafts[scope] }

    /// A page still being edited counts once it has an Agent config; a sent
    /// one always does.
    private mutating func remember(_ draft: NewSessionDraft, in scope: SessionDraftScope, sent: Bool = false) {
        guard sent || draft.configurationID != nil else { return }
        if let projectID = scope.projectID { successfulPreferences[projectID] = SuccessfulSessionPreferences(draft) }
        var carried = draft
        carried.recipeID = nil
        carried.capabilities = SessionCapabilities()
        latestPreferences = SuccessfulSessionPreferences(carried)
    }

    /// Who runs it and how, as `latestPreferences` carries it. Not the
    /// entry's version: that is the project's copy of the same choice, and a
    /// page moving to it is not a new choice.
    private static func whoAndHow(_ draft: NewSessionDraft) -> [String?] {
        [draft.task.agent, draft.selectedHarness, draft.task.model, draft.task.effort, draft.task.permissionMode,
         draft.permissionAgent, draft.configurationID]
    }

    /// Pages being edited (or that failed before sending) and the last choices.
    /// A page that is sending or whose outcome is unknown is left out: bringing
    /// it back after a restart could send it twice.
    public var memos: NewSessionMemos {
        var memos = NewSessionMemos()
        for (scope, draft) in drafts {
            switch draft.submission {
            case .editing, .failed: memos.drafts[scope.projectID ?? ""] = NewSessionMemo(draft)
            case .sending, .unknown: continue
            }
        }
        for (projectID, preferences) in successfulPreferences {
            var draft = NewSessionDraft()
            preferences.restoreChoices(into: &draft)
            memos.preferences[projectID] = NewSessionMemo(draft)
        }
        if let latestPreferences {
            var draft = NewSessionDraft()
            latestPreferences.restoreChoices(into: &draft)
            memos.preferences[""] = NewSessionMemo(draft)
        }
        return memos
    }

    /// Bring back what `memos` kept; what this run already holds wins.
    public mutating func restore(_ memos: NewSessionMemos) {
        for (projectID, memo) in memos.preferences where !projectID.isEmpty && successfulPreferences[projectID] == nil {
            successfulPreferences[projectID] = SuccessfulSessionPreferences(memo.draft())
        }
        if latestPreferences == nil, let latest = memos.preferences[""] {
            latestPreferences = SuccessfulSessionPreferences(latest.draft())
            // Pages brought back below hold choices from before it.
            choiceSerial += 1
        }
        for (key, memo) in memos.drafts {
            let scope: SessionDraftScope = key.isEmpty ? .global : .project(key)
            if drafts[scope] == nil || untouched.contains(scope) {
                var draft = memo.draft()
                latestPreferences?.restoreWhoAndHow(into: &draft)
                drafts[scope] = draft
                seenSerial[scope] = choiceSerial
                untouched.remove(scope)
            }
        }
        // A page opened before this, with nothing of its own saved, takes the
        // project's restored choices and the latest who-and-how.
        for scope in untouched {
            guard var draft = drafts[scope] else { continue }
            if let own = scope.projectID.flatMap({ successfulPreferences[$0] }) { own.restoreChoices(into: &draft) }
            latestPreferences?.restoreWhoAndHow(into: &draft)
            drafts[scope] = draft
            seenSerial[scope] = choiceSerial
        }
    }

    public mutating func edit(_ scope: SessionDraftScope, _ update: (inout NewSessionDraft) -> Void) {
        let before = drafts[scope]
        open(scope)
        guard var value = drafts[scope], value.isEditable else { return }
        let previous = value
        update(&value)
        let existed = before != nil
        // Review 1210a: a page opened before the latest choice writes back
        // the whole draft it still holds (the configuration's version brought
        // up to date, say), carrying its old Harness and model. `open` above
        // has just given it the latest choice; a write that chose nothing new
        // against what the page held keeps it. Taking the old one made it the
        // latest choice on every page.
        if let before, before != previous, Self.whoAndHow(value) == Self.whoAndHow(before) {
            value.takeWhoAndHow(from: previous)
        }
        // Review 1209c: a page with no draft of its own (the one just sent,
        // or one not opened yet) fills the placeholder with the defaults and
        // writes it back. That is not the person's choice (taking it made the
        // defaults the latest choice on every page); only the words typed
        // there are kept (CU 2026-10-31).
        if !existed, value.submissionID == NewSessionDraft.placeholderID {
            var words = previous
            words.task.prompt = value.task.prompt
            value = words
        }
        value.keepIdentity(of: previous)
        if value != previous {
            value.renewAfterKnownFailure()
            untouched.remove(scope)
            if Self.whoAndHow(value) != Self.whoAndHow(previous), value.configurationID != nil {
                choiceSerial += 1
                seenSerial[scope] = choiceSerial
            }
            remember(value, in: scope)
        }
        drafts[scope] = value
    }

    public mutating func begin(_ scope: SessionDraftScope) -> NewSessionDraft? {
        guard var value = drafts[scope], value.beginSubmission() else { return nil }
        drafts[scope] = value
        return value
    }

    public mutating func fail(_ scope: SessionDraftScope, submissionID: String,
                              reason: String, acceptanceUnknown: Bool) {
        guard var value = drafts[scope], value.submissionID == submissionID else { return }
        value.fail(reason, acceptanceUnknown: acceptanceUnknown)
        drafts[scope] = value
    }

    /// Only a positive receipt clears input. A response for another draft
    /// cannot erase newer work. Callers navigate using the returned task ID.
    @discardableResult
    public mutating func acknowledge(_ scope: SessionDraftScope, submissionID: String) -> Bool {
        guard let sent = drafts[scope], sent.submissionID == submissionID,
              sent.submission == .sending else { return false }
        remember(sent, in: scope, sent: true)
        drafts.removeValue(forKey: scope)
        return true
    }

    /// Called only after the typed client verifies identity, fingerprint and
    /// every adopted option in an accepted lookup receipt.
    @discardableResult
    public mutating func reconcileAccepted(_ scope: SessionDraftScope, submissionID: String) -> Bool {
        guard let sent = drafts[scope], sent.submissionID == submissionID,
              case .unknown = sent.submission else { return false }
        remember(sent, in: scope, sent: true)
        drafts.removeValue(forKey: scope)
        return true
    }

    public mutating func reconcileRejected(_ scope: SessionDraftScope, submissionID: String, reason: String) {
        guard var value = drafts[scope], value.submissionID == submissionID else { return }
        value.reconcileRejection(reason)
        drafts[scope] = value
    }
}

public enum SessionNavigation {
    public static let globalDraft = "draft.global"
    public static let allTasks = "section.tasks"
    public static func draft(projectID: String) -> String { "draft.project.\(projectID)" }
    public static func task(_ id: String) -> String { "task.\(id)" }
    /// Imported (read-only) session row (M4).
    public static func imported(_ id: String) -> String { "imported.\(id)" }
    public static func importedID(_ selection: String?) -> String? {
        guard let selection, selection.hasPrefix("imported.") else { return nil }
        return String(selection.dropFirst("imported.".count))
    }
    /// A project's own row: 项目首页 (2026-12-22). Every other kind of row
    /// carries a prefix; a project's id is the host's own.
    public static func projectID(_ selection: String?) -> String? {
        guard let selection, !selection.isEmpty,
              !["section.", "draft.", "task.", "imported."].contains(where: selection.hasPrefix) else { return nil }
        return selection
    }
    public static func draftScope(_ selection: String?) -> SessionDraftScope? {
        guard let selection else { return nil }
        if selection == globalDraft { return .global }
        let prefix = "draft.project."
        guard selection.hasPrefix(prefix) else { return nil }
        return .project(String(selection.dropFirst(prefix.count)))
    }
    public static func taskID(_ selection: String?) -> String? {
        guard let selection, selection.hasPrefix("task.") else { return nil }
        return String(selection.dropFirst("task.".count))
    }

    /// All creation surfaces use this rule and the same window selection.
    /// A remembered project on a global/tool page never becomes an implicit
    /// submission target.
    public static func newDraftSelection(from selection: String?, items: [SidebarItem]) -> String {
        let project = items.first {
            $0.group == .projects
                && ($0.id == selection || $0.children?.contains { $0.id == selection } == true)
        }
        return project.map { draft(projectID: $0.id) } ?? globalDraft
    }
}

/// Only an explicit native picker/drop supplies these URLs. Never interpret
/// pasted strings, network URLs or remote file authorities as attachments.
/// This retains references without resolving symlinks, probing or reading files.
public enum SessionAttachmentReferences {
    @discardableResult
    public static func append(_ urls: [URL], to paths: inout [String]) -> Bool {
        var accepted = false
        for url in urls {
            guard url.isFileURL, url.host == nil || url.host == "" || url.host == "localhost",
                  url.user == nil, url.password == nil, url.query == nil, url.fragment == nil,
                  url.path.hasPrefix("/"), url.path != "/" else { continue }
            accepted = true
            if !paths.contains(url.path) { paths.append(url.path) }
        }
        return accepted
    }
}
