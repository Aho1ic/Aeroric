import AeroricProtocol
import Foundation

/// 2026-12-10: 任务、需要我处理 and 待办 are one page. Everything on it is
/// "a thing to do" in one of four lanes; a session handed out for a todo is
/// shown as that todo, and a session that needs the user as its attention
/// row, so nothing is listed twice.
public enum WorkLane: String, CaseIterable, Identifiable, Sendable {
    case needsYou, active, queued, done

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .needsYou: "要你处理"
        case .active: "进行中"
        case .queued: "待交办"
        case .done: "已完成"
        }
    }

    public var emptyText: String {
        switch self {
        case .needsYou: "没有要你处理的事"
        case .active: "没有在跑的会话"
        case .queued: "写下要做的事，回车就记在这里"
        case .done: "还没有做完的事"
        }
    }
}

/// One row (list) or card (board).
public enum WorkItem: Identifiable, Equatable, Sendable {
    /// A session waiting on the user, or one that failed, was cut, … The
    /// todo it was handed out for, if any, rides along.
    case attention(AttentionQueue.Item, todo: LiveTodo?)
    case dream(AttentionQueue.DreamRow)
    case wiki(LiveWikiBacklog)
    /// A todo; its latest session when the mirror has it.
    case todo(LiveTodo, task: TaskStore.TaskEntry?)
    case task(TaskStore.TaskEntry)

    public var id: String {
        switch self {
        case let .attention(item, _): "attention.\(item.id)"
        case let .dream(row): row.id
        case let .wiki(row): row.id
        case let .todo(todo, _): "todo.\(todo.id)"
        case let .task(task): "task.\(task.id)"
        }
    }

    public var title: String {
        switch self {
        case let .attention(item, todo): todo?.title ?? item.task.title
        case let .dream(row): MemoryText.dreamAttention(row.count)
        case let .wiki(row): MemoryText.wikiBacklog(row)
        case let .todo(todo, _): todo.title
        case let .task(task): task.title
        }
    }

    /// `nil` for global memory proposals.
    public var projectID: String? {
        switch self {
        case let .attention(item, _): item.task.projectID
        case let .dream(row): row.projectID
        case let .wiki(row): row.projectId
        case let .todo(todo, _): todo.projectId
        case let .task(task): task.projectID
        }
    }

    /// The session the row stands for, if any.
    public var taskID: String? {
        switch self {
        case let .attention(item, _): item.task.id
        case let .todo(todo, task): task?.id ?? todo.latestTaskId
        case let .task(task): task.id
        case .dream, .wiki: nil
        }
    }

    public var todo: LiveTodo? {
        switch self {
        case let .attention(_, todo): todo
        case let .todo(todo, _): todo
        default: nil
        }
    }

    /// When it last moved; lanes sort by it, newest first.
    public var atMs: UInt64 {
        switch self {
        case let .attention(item, _): item.atMs
        case let .dream(row): row.atMs
        case let .wiki(row): row.atMs
        case let .todo(todo, task): max(todo.closedMs ?? todo.updatedMs, task?.updatedAtMs ?? 0)
        case let .task(task): task.updatedAtMs ?? task.createdAtMs ?? 0
        }
    }
}

public enum WorkBoard {
    /// What one lane holds, in order.
    public struct Lane: Identifiable, Equatable, Sendable {
        public var id: WorkLane
        public var items: [WorkItem]
    }

    static let running: Set<String> = ["running", "pending", "detached"]
    /// Review 1210c: a session the host made but never started (`todo`) is
    /// not "进行中" and has nothing to stop.
    static let notStarted = "todo"
    static let stoppable: Set<String> = running.union(["input_required"])

    /// All four lanes (empty ones too).
    /// - `attention` is `AttentionQueue.items(…)` (already ordered: waiting first).
    /// - `query` matches titles; `projectID` keeps one project (global rows drop out).
    public static func lanes(tasks: [TaskStore.TaskEntry], attention: [AttentionQueue.Item],
                             dreams: [AttentionQueue.DreamRow] = [], wiki: [LiveWikiBacklog] = [],
                             todos: [LiveTodo], query: String = "", projectID: String? = nil) -> [Lane] {
        let live = tasks.filter { !$0.archived }
        let byID = Dictionary(live.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        // The session a todo's row stands for: every session it ever opened.
        let todoOfTask: [String: LiveTodo] = Dictionary(
            todos.filter { !$0.isProposed }.flatMap { todo in todo.assignments.map { ($0.taskId, todo) } },
            uniquingKeysWith: { _, latest in latest })
        // A session's own attention row (not its memory / skill rows).
        let primary = Set(attention.filter { $0.id == $0.task.id }.map(\.task.id))

        var needs: [WorkItem] = []
        var active: [WorkItem] = []
        var queued: [WorkItem] = []
        var done: [WorkItem] = []

        // Attention first, each with the todo it belongs to.
        var merged: Set<String> = []
        for item in attention {
            var todo: LiveTodo?
            if item.id == item.task.id, let owner = todoOfTask[item.task.id], owner.latestTaskId == item.task.id,
               !owner.isClosed {
                todo = owner
                merged.insert(owner.id)
            }
            needs.append(.attention(item, todo: todo))
        }
        needs += dreams.map(WorkItem.dream)
        needs += wiki.map(WorkItem.wiki)

        var needTodos: [WorkItem] = []
        for todo in todos where !merged.contains(todo.id) {
            let task = todo.latestTaskId.flatMap { byID[$0] }
            let item = WorkItem.todo(todo, task: task)
            switch todo.state {
            case "proposed":
                needTodos.append(item)
            case "open":
                queued.append(item)
            case "assigned":
                if todo.progress == "review" || TodoText.needsRedo(todo) {
                    needTodos.append(item)
                } else if let id = todo.latestTaskId, primary.contains(id) {
                    continue // its session's attention row speaks for it
                } else {
                    active.append(item)
                }
            default:
                done.append(item)
            }
        }
        needs += needTodos
        // Review 1210d: what waits on an answer first, then the newest — a
        // todo just waiting for acceptance is not put after every old row.
        needs = needs.enumerated().sorted { lhs, rhs in
            let l = waits(lhs.element) ? 0 : 1
            let r = waits(rhs.element) ? 0 : 1
            if l != r { return l < r }
            if lhs.element.atMs != rhs.element.atMs { return lhs.element.atMs > rhs.element.atMs }
            return lhs.offset < rhs.offset
        }.map(\.element)

        for task in live where !primary.contains(task.id) && todoOfTask[task.id] == nil {
            if task.status == notStarted {
                queued.append(.task(task))
                continue
            }
            switch TaskBoardColumn(status: task.status) {
            case .active, .waiting: active.append(.task(task))
            case .done, .stopped: done.append(.task(task))
            }
        }

        func keep(_ items: [WorkItem]) -> [WorkItem] {
            let words = query.trimmingCharacters(in: .whitespacesAndNewlines)
            return items.filter { item in
                (projectID == nil || item.projectID == projectID)
                    && (words.isEmpty || item.title.localizedCaseInsensitiveContains(words))
            }
        }
        return [
            Lane(id: .needsYou, items: keep(needs)),
            Lane(id: .active, items: keep(active.sorted(by: newest))),
            Lane(id: .queued, items: keep(queued.sorted(by: newest))),
            Lane(id: .done, items: keep(done.sorted(by: newest))),
        ]
    }

    private static func waits(_ item: WorkItem) -> Bool {
        if case let .attention(row, _) = item { return row.reason == .waitingOnYou }
        return false
    }

    private static func newest(_ lhs: WorkItem, _ rhs: WorkItem) -> Bool {
        if lhs.atMs != rhs.atMs { return lhs.atMs > rhs.atMs }
        return lhs.id < rhs.id
    }

    // MARK: Actions

    public enum ActionStyle: Sendable { case primary, outline, ghost, destructive }

    /// What a row or card offers. `visible` sit on it (the primary last);
    /// `more` live in its detail (list) or its context menu (board).
    public enum ActionKind: String, Sendable {
        case answer, open, openSession, resume, review
        case accept, redo, assign, take, drop, source, recheck, edit, cancelTodo, reopen, delete
        case stop
    }

    public struct Action: Identifiable, Equatable, Sendable {
        public var kind: ActionKind
        public var title: String
        public var systemImage: String?
        public var style: ActionStyle
        /// Shown as its icon alone (the title is its tooltip and spoken name).
        public var iconOnly: Bool
        /// The accessibility id, the ones the old pages used where there was one.
        public var identifier: String
        public var id: String { identifier }
    }

    public struct Actions: Equatable, Sendable {
        public var visible: [Action]
        public var more: [Action]
    }

    public static func actions(_ item: WorkItem) -> Actions {
        switch item {
        case let .attention(row, todo):
            var visible: [Action] = []
            var more: [Action] = []
            let open = Action(kind: .open, title: "打开", systemImage: nil, style: .outline, iconOnly: false,
                              identifier: "attention.open.\(row.id)")
            switch row.reason {
            case .waitingOnYou:
                visible = [Action(kind: .answer, title: "去回答", systemImage: nil, style: .primary, iconOnly: false,
                                  identifier: "attention.answer.\(row.id)")]
            case .interrupted where row.task.restartCut:
                visible = [Action(kind: .resume, title: "继续", systemImage: "play.fill", style: .primary,
                                  iconOnly: false, identifier: "attention.continue.\(row.task.id)")]
                more = [open]
            case .memoryNeedsYou, .skillProposalNeedsYou:
                visible = [Action(kind: .review, title: "去确认", systemImage: nil, style: .outline, iconOnly: false,
                                  identifier: "attention.review.\(row.id)")]
            default:
                visible = [open]
            }
            if let todo {
                let parts = todoActions(todo)
                if row.reason != .waitingOnYou, parts.visible.contains(where: { $0.style == .primary }) {
                    visible = parts.visible
                    more = [open] + parts.more.filter { $0.kind != .openSession }
                } else {
                    more += parts.more.filter { $0.kind != .openSession }
                }
            }
            return Actions(visible: visible, more: more)
        case let .dream(row):
            return Actions(visible: [Action(kind: .review, title: "去确认", systemImage: nil, style: .outline,
                                            iconOnly: false, identifier: "attention.review.\(row.id)")], more: [])
        case let .wiki(row):
            return Actions(visible: [Action(kind: .review, title: "去看看", systemImage: nil, style: .outline,
                                            iconOnly: false, identifier: "attention.review.\(row.id)")], more: [])
        case let .todo(todo, _):
            return todoActions(todo)
        case let .task(task):
            var visible: [Action] = []
            if stoppable.contains(task.status) {
                visible = [Action(kind: .stop, title: "停止", systemImage: "stop.fill", style: .ghost, iconOnly: true,
                                  identifier: "tasks.stop.\(task.id)")]
            }
            return Actions(visible: visible, more: [])
        }
    }

    static func todoActions(_ todo: LiveTodo) -> Actions {
        func make(_ kind: ActionKind, _ title: String, _ style: ActionStyle, _ id: String,
                  image: String? = nil, iconOnly: Bool = false) -> Action {
            Action(kind: kind, title: title, systemImage: image, style: style, iconOnly: iconOnly,
                   identifier: "todo.\(id).\(todo.id)")
        }
        let edit = make(.edit, "编辑", .ghost, "edit", image: "pencil", iconOnly: true)
        let cancel = make(.cancelTodo, "取消待办", .ghost, "cancel")
        let session = make(.openSession, "会话", .ghost, "open")
        let redo = make(.redo, "重新交办…", .outline, "redo")
        switch todo.state {
        case "proposed":
            var more = [edit]
            if todo.proposedBy != nil { more.insert(make(.source, "来自会话", .ghost, "source"), at: 0) }
            return Actions(visible: [make(.drop, "不要", .ghost, "drop"), make(.take, "收下", .primary, "take")],
                           more: more)
        case "open":
            return Actions(visible: [edit, make(.assign, "交办…", .outline, "assign")],
                           more: [cancel, make(.delete, "删除", .destructive, "delete", image: "trash")])
        case "assigned":
            if todo.progress == "review" {
                var more: [Action] = []
                if !todo.check.isEmpty {
                    more.append(make(.recheck, todo.lastCheck == nil ? "运行检查" : "重新检查", .ghost, "check"))
                }
                more += [redo, edit, cancel]
                return Actions(visible: [session, make(.accept, "验收", .primary, "accept")], more: more)
            }
            if TodoText.needsRedo(todo) {
                var redoNow = redo
                redoNow.style = .primary
                var more: [Action] = todo.progress == "missing" ? [] : [session]
                more += [edit, cancel]
                return Actions(visible: [redoNow], more: more)
            }
            return Actions(visible: todo.latestTaskId == nil ? [] : [session], more: [redo, edit, cancel])
        default:
            var more = [make(.reopen, "重新打开", .ghost, "reopen")]
            if todo.latestTaskId != nil { more.append(session) }
            more.append(make(.delete, "删除", .destructive, "delete", image: "trash"))
            return Actions(visible: [], more: more)
        }
    }

    // MARK: Status

    public enum Tone: Sendable { case warning, danger, accent, violet, success, running, muted }

    /// The small status capsule: words, symbol and tone.
    public struct Status: Equatable, Sendable {
        public var text: String
        public var systemImage: String
        public var tone: Tone
    }

    public static func status(_ item: WorkItem) -> Status {
        switch item {
        case let .attention(row, todo):
            if let todo, row.reason != .waitingOnYou, todo.progress == "review" {
                return Status(text: "待验收", systemImage: "checkmark.seal", tone: .accent)
            }
            switch row.reason {
            case .waitingOnYou: return Status(text: row.reason.text, systemImage: "questionmark.bubble", tone: .warning)
            case .failed, .autoRetryGaveUp:
                return Status(text: row.reason.text, systemImage: "xmark.octagon", tone: .danger)
            case .interrupted: return Status(text: row.reason.text, systemImage: "pause.circle", tone: .danger)
            case .memoryNeedsYou: return Status(text: row.reason.text, systemImage: "brain", tone: .violet)
            case .skillProposalNeedsYou: return Status(text: row.reason.text, systemImage: "sparkles", tone: .violet)
            case .retryNeedsYou: return Status(text: row.reason.text, systemImage: "arrow.clockwise", tone: .warning)
            default: return Status(text: row.reason.text, systemImage: "exclamationmark.triangle", tone: .warning)
            }
        case .dream: return Status(text: "记忆整理", systemImage: "wand.and.stars", tone: .violet)
        case .wiki: return Status(text: "Wiki 待处理", systemImage: "book.closed", tone: .warning)
        case let .todo(todo, _):
            switch todo.state {
            case "proposed": return Status(text: "Agent 提议", systemImage: "lightbulb", tone: .violet)
            // Review 1210e: not `circle.dashed` — the row's border is the dashed one.
            case "open": return Status(text: "待交办", systemImage: "tray", tone: .muted)
            case "done": return Status(text: "已完成", systemImage: "checkmark.circle", tone: .success)
            case "cancelled": return Status(text: "已取消", systemImage: "xmark.circle", tone: .muted)
            default:
                if todo.progress == "review" { return Status(text: "待验收", systemImage: "checkmark.seal", tone: .accent) }
                if TodoText.needsRedo(todo) {
                    return Status(text: TodoText.status(todo), systemImage: "arrow.uturn.backward", tone: .warning)
                }
                if todo.lastCheck?.state == "failed", (todo.assignments.last?.fixes ?? 0) > 0 {
                    return Status(text: "修复中", systemImage: "wrench.adjustable", tone: .warning)
                }
                if todo.progress == "waiting" {
                    return Status(text: "等你确认", systemImage: "questionmark.bubble", tone: .warning)
                }
                return Status(text: TodoText.status(todo), systemImage: "circle.dotted", tone: .running)
            }
        case let .task(task):
            switch task.status {
            case "done": return Status(text: "已完成", systemImage: "checkmark.circle", tone: .success)
            case "failed": return Status(text: "失败了", systemImage: "xmark.octagon", tone: .danger)
            case "cancelled": return Status(text: "已停止", systemImage: "stop.circle", tone: .muted)
            case "interrupted": return Status(text: "已中断", systemImage: "pause.circle", tone: .muted)
            case notStarted: return Status(text: "未开始", systemImage: "clock", tone: .muted)
            default: return Status(text: SessionStatusDot.label(task.status), systemImage: "circle.dotted", tone: .running)
            }
        }
    }

    /// Whether the row shows the moving bar (a session is working on it).
    public static func isRunning(_ item: WorkItem) -> Bool {
        switch item {
        case let .task(task): running.contains(task.status)
        case let .todo(todo, task):
            todo.state == "assigned" && (todo.progress == "running" || task.map { running.contains($0.status) } == true)
        default: false
        }
    }

    /// The badge on the sidebar's 任务 row: everything in 要你处理.
    public static func badge(_ lanes: [Lane]) -> Int {
        lanes.first { $0.id == .needsYou }?.items.count ?? 0
    }
}
