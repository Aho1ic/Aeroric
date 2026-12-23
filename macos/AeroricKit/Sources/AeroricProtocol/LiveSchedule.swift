import Foundation

/// A12 (2026-11-14): when a rule fires at set times. Times of day are minutes after
/// local midnight; weekdays are 1 (Monday) … 7 (Sunday).
public enum LiveScheduleRepeat: Equatable, Sendable {
    case once(atMs: UInt64)
    case daily(minute: Int)
    case weekly(weekdays: [Int], minute: Int)
    case every(hours: Int, fromMs: UInt64)

    public static func decode(_ value: JSONValue?) -> LiveScheduleRepeat? {
        guard let f = value?.objectValue else { return nil }
        let number = { (key: String) in f[key]?.numberText.flatMap { UInt64($0) } ?? 0 }
        switch f["kind"]?.stringValue {
        case "once": return .once(atMs: number("atMs"))
        case "daily": return .daily(minute: Int(number("minute")))
        case "weekly":
            let days = (f["weekdays"]?.arrayValue ?? []).compactMap { $0.numberText.flatMap { Int($0) } }
            return .weekly(weekdays: days, minute: Int(number("minute")))
        case "every": return .every(hours: Int(number("hours")), fromMs: number("fromMs"))
        default: return nil
        }
    }

    public var json: JSONValue {
        switch self {
        case let .once(atMs): .object(["kind": .string("once"), "atMs": .number(String(atMs))])
        case let .daily(minute): .object(["kind": .string("daily"), "minute": .number(String(minute))])
        case let .weekly(weekdays, minute):
            .object(["kind": .string("weekly"), "weekdays": .array(weekdays.map { .number(String($0)) }),
                     "minute": .number(String(minute))])
        case let .every(hours, fromMs):
            .object(["kind": .string("every"), "hours": .number(String(hours)), "fromMs": .number(String(fromMs))])
        }
    }
}

/// 2026-12-22 按事件触发: what has to happen in the rule's project for it to
/// fire. A kind this build does not know hides the rule rather than letting a
/// save turn it into something else.
public enum LiveScheduleTrigger: String, Equatable, Sendable, CaseIterable {
    case sessionDone, sessionFailed, newCommit
}

/// 按事件触发: what fired a run — sessions that ended, or commits.
public struct LiveScheduleEvent: Equatable, Sendable {
    public struct Session: Equatable, Sendable, Identifiable {
        public var taskId: String
        public var title: String
        /// 会话没跑成: why.
        public var why: String?
        public var id: String { taskId }

        public init(taskId: String, title: String, why: String? = nil) {
            self.taskId = taskId
            self.title = title
            self.why = why
        }
    }

    public struct Commits: Equatable, Sendable {
        public var branch: String
        /// nil: the branch had no commit before.
        public var from: String?
        public var to: String
        public var count: Int

        public init(branch: String, from: String?, to: String, count: Int) {
            self.branch = branch
            self.from = from
            self.to = to
            self.count = count
        }
    }

    public var kind: LiveScheduleTrigger
    /// The latest ones, oldest first; `moreSessions` counts the rest.
    public var sessions: [Session]
    public var moreSessions: Int
    /// One stretch per branch.
    public var commits: [Commits]

    public init(kind: LiveScheduleTrigger, sessions: [Session] = [], moreSessions: Int = 0, commits: [Commits] = []) {
        self.kind = kind
        self.sessions = sessions
        self.moreSessions = moreSessions
        self.commits = commits
    }

    public static func decode(_ value: JSONValue?) -> LiveScheduleEvent? {
        guard let f = value?.objectValue,
              let kind = f["kind"]?.stringValue.flatMap(LiveScheduleTrigger.init(rawValue:)) else { return nil }
        let number = { (v: JSONValue?) in v?.numberText.flatMap { Int($0) } ?? 0 }
        return LiveScheduleEvent(
            kind: kind,
            sessions: (f["sessions"]?.arrayValue ?? []).compactMap { row in
                guard let s = row.objectValue, let id = s["taskId"]?.stringValue else { return nil }
                return Session(taskId: id, title: s["title"]?.stringValue ?? "", why: s["why"]?.stringValue)
            },
            moreSessions: number(f["moreSessions"]),
            commits: (f["commits"]?.arrayValue ?? []).compactMap { row in
                guard let c = row.objectValue, let branch = c["branch"]?.stringValue,
                      let to = c["to"]?.stringValue else { return nil }
                return Commits(branch: branch, from: c["from"]?.stringValue, to: to, count: number(c["count"]))
            })
    }
}

/// 2026-11-14 活跃时段: minutes after local midnight; an end before the
/// start crosses midnight.
public struct LiveActiveHours: Equatable, Sendable {
    public var start: Int
    public var end: Int
    public init(start: Int, end: Int) {
        self.start = start
        self.end = end
    }
}

public struct LiveScheduleRule: Equatable, Sendable, Identifiable {
    public var id: String
    public var name: String
    public var projectId: String
    public var agent: String
    public var model: String?
    /// 2026-11-22: an Agent configuration of the project's catalog
    /// (`agent-config:<id>`); nil runs the Agent's own login.
    public var configurationId: String?
    /// 2026-12-22: `ask` (nil) or `auto_edit`; the host refuses the rest.
    public var permissionMode: String?
    public var prompt: String
    public var repeatRule: LiveScheduleRepeat
    /// 按事件触发: fires on this, and `repeatRule` says nothing.
    public var trigger: LiveScheduleTrigger?
    /// §3.8: a shell command run in the project first; exit 0 wakes the model.
    public var check: String?
    public var enabled: Bool
    public var nextMs: UInt64?
    /// 配额感知调度 (2026-11-14): the Codex quota was used up; caught up at
    /// this time. Read only: a save clears it.
    public var quotaRetryMs: UInt64?
    /// 第二批 (2026-11-14): `skip` or `after` (run once the busy session ends).
    public var whenBusy: String = "skip"
    public var activeHours: LiveActiveHours?
    /// Read only: put off by the hours to this time; a busy session holds one.
    public var hoursRetryMs: UInt64?
    public var busyPending = false
    /// Read only, for a rule with a trigger: events wait for one run, for
    /// this reason (a run's `outcome`) and until `nextMs` when it is known.
    public var heldBy: String?
    /// E16 (2026-11-21): the JSON structure the session's last reply must
    /// give its result in; nil asks for none.
    public var resultSchema: JSONValue?

    public init(id: String = "", name: String = "", projectId: String = "", agent: String = "",
                model: String? = nil, prompt: String = "", repeatRule: LiveScheduleRepeat = .daily(minute: 9 * 60),
                check: String? = nil, enabled: Bool = true, nextMs: UInt64? = nil, quotaRetryMs: UInt64? = nil) {
        self.id = id
        self.name = name
        self.projectId = projectId
        self.agent = agent
        self.model = model
        self.prompt = prompt
        self.repeatRule = repeatRule
        self.check = check
        self.enabled = enabled
        self.nextMs = nextMs
        self.quotaRetryMs = quotaRetryMs
    }

    public static func decode(_ value: JSONValue) -> LiveScheduleRule? {
        guard let f = value.objectValue, let id = f["id"]?.stringValue,
              let repeatRule = LiveScheduleRepeat.decode(f["repeat"]) else { return nil }
        let trigger = f["trigger"]?.objectValue?["kind"]?.stringValue
        guard trigger == nil || trigger.flatMap(LiveScheduleTrigger.init(rawValue:)) != nil else { return nil }
        return LiveScheduleRule(id: id, name: f["name"]?.stringValue ?? "", projectId: f["projectId"]?.stringValue ?? "",
                                agent: f["agent"]?.stringValue ?? "", model: f["model"]?.stringValue,
                                prompt: f["prompt"]?.stringValue ?? "", repeatRule: repeatRule,
                                check: f["check"]?.stringValue, enabled: f["enabled"]?.boolValue ?? false,
                                nextMs: f["nextMs"]?.numberText.flatMap { UInt64($0) },
                                quotaRetryMs: f["quotaRetryMs"]?.numberText.flatMap { UInt64($0) })
            .with { rule in
                rule.configurationId = f["configurationId"]?.stringValue
                rule.permissionMode = f["permissionMode"]?.stringValue
                rule.whenBusy = f["whenBusy"]?.stringValue ?? "skip"
                if let h = f["activeHours"]?.objectValue,
                   let start = h["startMinute"]?.numberText.flatMap({ Int($0) }),
                   let end = h["endMinute"]?.numberText.flatMap({ Int($0) }) {
                    rule.activeHours = LiveActiveHours(start: start, end: end)
                }
                rule.hoursRetryMs = f["hoursRetryMs"]?.numberText.flatMap { UInt64($0) }
                rule.busyPending = f["busyPending"]?.boolValue ?? false
                rule.trigger = trigger.flatMap(LiveScheduleTrigger.init(rawValue:))
                rule.heldBy = f["events"]?.objectValue?["putOff"]?.objectValue?["reason"]?.stringValue
                rule.resultSchema = f["resultSchema"].flatMap { $0.isNull ? nil : $0 }
            }
    }

    public var json: JSONValue {
        var f: [String: JSONValue] = [
            "id": .string(id), "name": .string(name), "projectId": .string(projectId), "agent": .string(agent),
            "prompt": .string(prompt), "repeat": (trigger == nil ? repeatRule : .once(atMs: 0)).json,
            "enabled": .bool(enabled),
        ]
        if let trigger { f["trigger"] = .object(["kind": .string(trigger.rawValue)]) }
        if let model { f["model"] = .string(model) }
        if let configurationId { f["configurationId"] = .string(configurationId) }
        if let permissionMode { f["permissionMode"] = .string(permissionMode) }
        if let check, !check.trimmingCharacters(in: .whitespaces).isEmpty { f["check"] = .string(check) }
        if whenBusy == "after" { f["whenBusy"] = .string("after") }
        if let resultSchema { f["resultSchema"] = resultSchema }
        if let activeHours {
            f["activeHours"] = .object(["startMinute": .number(String(activeHours.start)),
                                        "endMinute": .number(String(activeHours.end))])
        }
        return .object(f)
    }

    func with(_ change: (inout LiveScheduleRule) -> Void) -> LiveScheduleRule {
        var copy = self
        change(&copy)
        return copy
    }
}

public struct LiveScheduleRun: Equatable, Sendable, Identifiable {
    public var id: String
    public var ruleId: String
    public var dueMs: UInt64
    public var atMs: UInt64
    /// `started` `checkFailed` `busy` `queued` `outsideHours` `limited` `quotaOut` `failed`.
    public var outcome: String
    public var taskId: String?
    public var detail: String?
    public var catchUp: Bool
    public var manual: Bool
    /// 按事件触发: what fired it.
    public var event: LiveScheduleEvent?
    /// Put off: when it is caught up.
    public var retryMs: UInt64?
    /// E16: asked for a structured result; `result` when it fit,
    /// `resultError` (the run failed) when it did not or never came.
    public var resultExpected = false
    public var result: JSONValue?
    public var resultError: String?

    public init(id: String, ruleId: String = "", dueMs: UInt64 = 0, atMs: UInt64 = 0, outcome: String = "started",
                taskId: String? = nil, detail: String? = nil, catchUp: Bool = false, manual: Bool = false) {
        self.id = id
        self.ruleId = ruleId
        self.dueMs = dueMs
        self.atMs = atMs
        self.outcome = outcome
        self.taskId = taskId
        self.detail = detail
        self.catchUp = catchUp
        self.manual = manual
    }

    public static func decode(_ value: JSONValue) -> LiveScheduleRun? {
        guard let f = value.objectValue, let id = f["id"]?.stringValue else { return nil }
        let number = { (key: String) in f[key]?.numberText.flatMap { UInt64($0) } ?? 0 }
        var run = LiveScheduleRun(id: id, ruleId: f["ruleId"]?.stringValue ?? "", dueMs: number("dueMs"),
                                  atMs: number("atMs"), outcome: f["outcome"]?.stringValue ?? "failed",
                                  taskId: f["taskId"]?.stringValue, detail: f["detail"]?.stringValue,
                                  catchUp: f["catchUp"]?.boolValue ?? false, manual: f["manual"]?.boolValue ?? false)
        run.event = LiveScheduleEvent.decode(f["event"])
        run.retryMs = f["retryMs"]?.numberText.flatMap { UInt64($0) }
        run.resultExpected = f["resultExpected"]?.boolValue ?? false
        run.result = f["result"].flatMap { $0.isNull ? nil : $0 }
        run.resultError = f["resultError"]?.stringValue
        return run
    }
}
