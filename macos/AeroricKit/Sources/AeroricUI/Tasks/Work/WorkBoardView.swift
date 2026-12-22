import AeroricProtocol
import SwiftUI

/// What the merged 任务 page asks of the App.
public struct WorkBoardCalls {
    public var openDraft: () -> Void
    public var cancelTask: (String) -> Void
    public var starTask: (String) -> Void
    public var archiveTask: (String) -> Void
    /// A memory or skill row opens the memory page (true); false opens its session.
    public var openAttention: (AttentionQueue.Item) -> Bool
    public var openDreams: (AttentionQueue.DreamRow) -> Void
    public var openWiki: (String) -> Void
    /// 继续 a session an Aeroric restart cut.
    public var continueTask: (String) async -> Void
    public var presetTitle: (String?) -> String?
    /// The configurations a project's session can start with (交办).
    public var targets: (String) -> [RerunTarget]
    public var loadTargets: (String) async -> Void

    public init(openDraft: @escaping () -> Void, cancelTask: @escaping (String) -> Void,
                starTask: @escaping (String) -> Void, archiveTask: @escaping (String) -> Void,
                openAttention: @escaping (AttentionQueue.Item) -> Bool = { _ in false },
                openDreams: @escaping (AttentionQueue.DreamRow) -> Void = { _ in },
                openWiki: @escaping (String) -> Void = { _ in },
                continueTask: @escaping (String) async -> Void = { _ in },
                presetTitle: @escaping (String?) -> String? = { _ in nil },
                targets: @escaping (String) -> [RerunTarget] = { _ in [] },
                loadTargets: @escaping (String) async -> Void = { _ in }) {
        self.openDraft = openDraft
        self.cancelTask = cancelTask
        self.starTask = starTask
        self.archiveTask = archiveTask
        self.openAttention = openAttention
        self.openDreams = openDreams
        self.openWiki = openWiki
        self.continueTask = continueTask
        self.presetTitle = presetTitle
        self.targets = targets
        self.loadTargets = loadTargets
    }
}

/// 2026-12-10: 任务、需要我处理 and 待办 as one page — a list of capsule rows
/// or a board of four lanes (要你处理 · 进行中 · 待交办 · 已完成). Replaces
/// `TaskBoardView`, `AttentionListView` and `TodoPage`; the todo sheets stay.
public struct WorkBoardView: View {
    public enum Mode: String, CaseIterable, Sendable { case list, board }

    /// 项目首页 (2026-12-22): some lanes of one project as rows inside that
    /// page — the same rows, buttons and sheets as here, no header.
    public struct Embed {
        let projectID: String
        let lanes: [WorkLane]
        /// Rows per lane; the rest is one "还有 N 条" away.
        let limit: Int
        /// The 任务 page on that lane, already kept to the project.
        let onMore: (WorkLane) -> Void

        public init(projectID: String, lanes: [WorkLane] = [.needsYou, .active], limit: Int = 5,
                    onMore: @escaping (WorkLane) -> Void) {
            self.projectID = projectID
            self.lanes = lanes
            self.limit = limit
            self.onMore = onMore
        }
    }

    let tasks: [TaskStore.TaskEntry]
    let attention: [AttentionQueue.Item]
    let dreams: [AttentionQueue.DreamRow]
    let wiki: [LiveWikiBacklog]
    @Bindable var todoStore: TodoStore
    let projects: [TaskBoardProject]
    let agents: [AgentChoice]
    @Binding var filterText: String
    /// `nil` is 全部.
    @Binding var lane: WorkLane?
    @Binding var selectedTaskID: String?
    let calls: WorkBoardCalls
    let embed: Embed?

    @AppStorage("tasks.viewMode") private var modeRawValue = Mode.board.rawValue
    @AppStorage("tasks.projectFilter") private var projectFilter = ""
    @State private var quickTitle = ""
    @State private var quickProject = ""
    @State private var editing: LiveTodo?
    @State private var assigning: LiveTodo?
    @State private var deleting: LiveTodo?
    @State private var stopping: TaskStore.TaskEntry?
    @State private var expanded: Set<String> = []
    @State private var showOutput: Set<String> = []
    @State private var showAllDone = false

    public init(tasks: [TaskStore.TaskEntry], attention: [AttentionQueue.Item], dreams: [AttentionQueue.DreamRow],
                wiki: [LiveWikiBacklog], todoStore: TodoStore, projects: [TaskBoardProject], agents: [AgentChoice],
                filterText: Binding<String>, lane: Binding<WorkLane?>, selectedTaskID: Binding<String?>,
                calls: WorkBoardCalls, embed: Embed? = nil) {
        self.tasks = tasks
        self.attention = attention
        self.dreams = dreams
        self.wiki = wiki
        self.todoStore = todoStore
        self.projects = projects
        self.agents = agents
        _filterText = filterText
        _lane = lane
        _selectedTaskID = selectedTaskID
        self.calls = calls
        self.embed = embed
    }

    private var mode: Mode { Mode(rawValue: modeRawValue) ?? .board }
    private var chosenProject: String? {
        if let embed { return embed.projectID }
        return projectFilter.isEmpty || !projects.contains(where: { $0.id == projectFilter }) ? nil : projectFilter
    }

    private var lanes: [WorkBoard.Lane] {
        WorkBoard.lanes(tasks: tasks, attention: attention, dreams: dreams, wiki: wiki, todos: todoStore.todos,
                        query: embed == nil ? filterText : "", projectID: chosenProject)
    }

    public var body: some View {
        let lanes = self.lanes
        VStack(spacing: 0) {
            if embed == nil { header(lanes) }
            if let error = todoStore.errorText {
                CapsuleErrorLine(error, identifier: "todo.error") { todoStore.errorText = nil }
                    .padding(.horizontal, AeroricSpace.xl)
                    .padding(.bottom, AeroricSpace.m)
            }
            if let embed {
                embedded(lanes, embed)
            } else if lanes.allSatisfy(\.items.isEmpty) {
                let filtered = !filterText.trimmingCharacters(in: .whitespaces).isEmpty || chosenProject != nil
                AeroricEmptyState(
                    systemImage: filtered ? "magnifyingglass" : "checkmark.circle",
                    title: filtered ? "没有匹配的事" : "手上没有事",
                    message: filtered ? "换个关键词，或改看全部项目" : "在上面写下要做的事，或开一个新会话"
                )
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .accessibilityIdentifier("tasks.empty")
            } else if mode == .board {
                board(lanes)
            } else {
                list(lanes)
            }
        }
        .monospacedDigit()
        .background(AeroricColor.canvas)
        .task {
            // Sooner while something moves; `.task` stops when the page goes.
            while !Task.isCancelled {
                await todoStore.reload()
                let wait = !todoStore.loaded ? 2 : todoStore.inFlight ? 5 : 30
                try? await Task.sleep(for: .seconds(wait))
            }
        }
        .sheet(item: $editing) { todo in
            TodoEditorSheet(store: todoStore, todo: todo, projects: projects.map { (id: $0.id, name: $0.name) }) {
                editing = nil
            }
        }
        .sheet(item: $assigning) { todo in
            TodoAssignSheet(store: todoStore, todo: todo, agents: agents, targets: calls.targets(todo.projectId),
                            onOpenTask: { selectedTaskID = $0 }) { assigning = nil }
                .task { await calls.loadTargets(todo.projectId) }
        }
        .confirmationDialog("删除这个待办？", isPresented: Binding(get: { deleting != nil },
                                                                 set: { if !$0 { deleting = nil } }),
                            presenting: deleting) { todo in
            Button("删除“\(todo.title)”（它开过的会话会留着）", role: .destructive) {
                Task { await todoStore.delete(todo) }
            }
        }
        .confirmationDialog("停止这个任务？", isPresented: Binding(get: { stopping != nil },
                                                                 set: { if !$0 { stopping = nil } }),
                            presenting: stopping) { task in
            Button("停止任务", role: .destructive) { calls.cancelTask(task.id) }
            Button("取消", role: .cancel) {}
        } message: { task in
            Text("「\(task.title)」会结束当前运行；会话记录保留。")
        }
        .accessibilityIdentifier("tasks.board")
    }

    // MARK: Header

    private func header(_ lanes: [WorkBoard.Lane]) -> some View {
        VStack(alignment: .leading, spacing: AeroricSpace.l) {
            HStack(spacing: AeroricSpace.m) {
                quickAdd
                Button(action: calls.openDraft) {
                    Label("新会话", systemImage: "square.and.pencil")
                }
                .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                .fixedSize()
                .accessibilityIdentifier("tasks.new")
            }
            HStack(spacing: AeroricSpace.m) {
                CapsuleSlider(selection: Binding(get: { lane?.rawValue ?? "all" },
                                                 set: { lane = WorkLane(rawValue: $0) }),
                              groupTitle: "看哪些", mode: .titleOnly, identifier: "tasks.lane-filter",
                              segments: [CapsuleSlider<String>.Segment(value: "all", title: "全部")]
                                  + lanes.map { lane in
                                      CapsuleSlider<String>.Segment(
                                          value: lane.id.rawValue,
                                          title: lane.items.isEmpty || lane.id == .done
                                              ? lane.id.title : "\(lane.id.title) \(lane.items.count)")
                                  })
                    .fixedSize()
                Spacer(minLength: AeroricSpace.m)
                filterField
                CapsulePicker(title: chosenProject.flatMap { id in projects.first { $0.id == id }?.name } ?? "全部项目",
                              systemImage: chosenProject == nil ? "square.stack" : nil,
                              dot: chosenProject.map(projectColor)) {
                    Button("全部项目") { projectFilter = "" }
                    Divider()
                    ForEach(projects) { project in
                        Button(project.name) { projectFilter = project.id }
                    }
                }
                .padding(.horizontal, AeroricSpace.xxs)
                .frame(height: 28)
                .background(WorkLook.fieldFill, in: Capsule(style: .continuous))
                .accessibilityIdentifier("tasks.project-filter")
                CapsuleSlider(selection: $modeRawValue, groupTitle: "视图", mode: .iconAndTitle,
                              identifier: "tasks.view-mode", segments: [
                                  .init(value: Mode.list.rawValue, title: "列表", systemImage: "list.bullet"),
                                  .init(value: Mode.board.rawValue, title: "看板", systemImage: "rectangle.split.3x1"),
                              ])
                    .fixedSize()
            }
        }
        .padding(.horizontal, AeroricSpace.xl)
        .padding(.top, AeroricSpace.l)
        .padding(.bottom, AeroricSpace.l)
    }

    private var quickAdd: some View {
        let project = quickProject.isEmpty ? (chosenProject ?? projects.first?.id ?? "") : quickProject
        return HStack(spacing: AeroricSpace.m) {
            Image(systemName: "plus")
                .foregroundStyle(AeroricColor.textTertiary)
            TextField(projects.isEmpty ? "先打开一个项目，再写要做的事" : "写下要做的事，回车记成待办", text: $quickTitle)
                .textFieldStyle(.plain)
                .font(.system(size: AeroricType.body))
                .disabled(projects.isEmpty)
                .onSubmit { addQuick(project: project) }
                .accessibilityIdentifier("todo.quick")
            CapsulePicker(title: projects.first { $0.id == project }?.name ?? "选项目",
                          dot: projects.contains { $0.id == project } ? projectColor(project) : nil) {
                ForEach(projects) { item in
                    Button(item.name) { quickProject = item.id }
                }
            }
            .background(WorkLook.cardFill, in: Capsule(style: .continuous))
            .frame(maxWidth: 220)
            .accessibilityIdentifier("todo.quick.project")
            Button("说明和检查…") {
                editing = LiveTodo(projectId: project, title: quickTitle.trimmingCharacters(in: .whitespaces))
            }
            .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
            .fixedSize()
            .disabled(projects.isEmpty)
            .accessibilityIdentifier("todo.new")
        }
        .padding(.leading, AeroricSpace.xl)
        .padding(.trailing, 3)
        .frame(height: 30)
        .background(WorkLook.fieldFill, in: Capsule(style: .continuous))
    }

    private var filterField: some View {
        HStack(spacing: AeroricSpace.s) {
            Image(systemName: "magnifyingglass").foregroundStyle(AeroricColor.textTertiary)
            TextField("过滤…", text: $filterText)
                .textFieldStyle(.plain)
                .accessibilityIdentifier("tasks.filter")
            if !filterText.isEmpty {
                Button { filterText = "" } label: {
                    Image(systemName: "xmark.circle.fill").foregroundStyle(AeroricColor.textTertiary)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("清空过滤")
            }
        }
        .font(.system(size: AeroricType.secondary))
        .padding(.horizontal, AeroricSpace.l)
        .frame(width: 180, height: 28)
        .background(WorkLook.fieldFill, in: Capsule(style: .continuous))
    }

    private func addQuick(project: String) {
        let title = quickTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !title.isEmpty, !project.isEmpty else { return }
        Task {
            todoStore.errorText = nil
            if await todoStore.save(LiveTodo(projectId: project, title: title)) { quickTitle = "" }
        }
    }

    // MARK: Board

    private func shownLanes(_ lanes: [WorkBoard.Lane]) -> [WorkBoard.Lane] {
        guard let lane else { return lanes }
        return lanes.filter { $0.id == lane }
    }

    /// Review 1210c: lanes share the window (no last lane cut off at the
    /// edge); one lane alone gets a reading width, not a narrow strip.
    static func laneWidth(available: CGFloat, lanes: Int) -> CGFloat {
        let count = CGFloat(max(lanes, 1))
        let room = available - AeroricSpace.xl * 2 - AeroricSpace.l * (count - 1)
        if lanes <= 1 { return min(max(room, WorkLook.laneMinWidth), 640) }
        return min(max(room / count, WorkLook.laneMinWidth), WorkLook.laneMaxWidth)
    }

    private func board(_ lanes: [WorkBoard.Lane]) -> some View {
        let shown = shownLanes(lanes)
        return GeometryReader { geometry in
            let width = Self.laneWidth(available: geometry.size.width, lanes: shown.count)
            ScrollView(.horizontal) {
                HStack(alignment: .top, spacing: AeroricSpace.l) {
                    ForEach(shown) { lane in boardLane(lane, width: width) }
                }
                .padding(.horizontal, AeroricSpace.xl)
                .padding(.bottom, AeroricSpace.xl)
                .frame(height: geometry.size.height, alignment: .top)
            }
            .scrollIndicators(.hidden)
        }
    }

    private func boardLane(_ lane: WorkBoard.Lane, width: CGFloat) -> some View {
        let limit = 8
        let items = lane.id == .done && !showAllDone ? Array(lane.items.prefix(limit)) : lane.items
        return VStack(alignment: .leading, spacing: AeroricSpace.m) {
            WorkLaneHeader(lane: lane.id, count: lane.items.count,
                           onAdd: lane.id == .queued && !projects.isEmpty
                               ? { editing = LiveTodo(projectId: chosenProject ?? projects.first?.id ?? "") } : nil,
                           toggleTitle: lane.id == .done && lane.items.count > limit
                               ? (showAllDone ? "收起" : "全部 \(lane.items.count)") : nil,
                           onToggle: { showAllDone.toggle() })
                .padding(.horizontal, AeroricSpace.s)
                .padding(.top, AeroricSpace.xs)
            ScrollView(.vertical) {
                LazyVStack(spacing: AeroricSpace.m) {
                    if lane.items.isEmpty {
                        Text(lane.id.emptyText)
                            .font(.system(size: AeroricType.secondary))
                            .foregroundStyle(AeroricColor.textTertiary)
                            .multilineTextAlignment(.center)
                            .padding(AeroricSpace.l)
                            .frame(maxWidth: .infinity, minHeight: 72)
                            .background(RoundedRectangle(cornerRadius: WorkLook.cardRadius, style: .continuous)
                                .strokeBorder(AeroricColor.separator2, style: StrokeStyle(lineWidth: 1, dash: [4, 4])))
                    }
                    ForEach(items) { item in
                        WorkCard(item: item, lane: lane.id, look: look(item),
                                 selected: item.taskID != nil && item.taskID == selectedTaskID,
                                 perform: { perform($0, on: item) }, onOpen: { open(item, board: true) })
                            .contextMenu { menu(item) }
                    }
                }
                .padding(.bottom, AeroricSpace.s)
            }
            .scrollIndicators(.hidden)
        }
        .padding(AeroricSpace.m)
        .frame(width: width)
        .frame(maxHeight: .infinity, alignment: .top)
        .background(WorkLook.laneFill, in: RoundedRectangle(cornerRadius: WorkLook.laneRadius, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tasks.board.column.\(lane.id.rawValue)")
    }

    // MARK: List

    private func list(_ lanes: [WorkBoard.Lane]) -> some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: AeroricSpace.s) {
                ForEach(shownLanes(lanes)) { lane in
                    if !lane.items.isEmpty || self.lane == lane.id {
                        listSection(lane)
                    }
                }
            }
            .padding(.horizontal, AeroricSpace.xl)
            .padding(.bottom, AeroricSpace.xl)
            .frame(maxWidth: NativePanelGeometry.mainShell.readingColumnWidth)
            .frame(maxWidth: .infinity)
        }
        .scrollIndicators(.never)
        .accessibilityIdentifier("tasks.list")
    }

    @ViewBuilder private func listSection(_ lane: WorkBoard.Lane) -> some View {
        // 已完成 folds away unless it is the lane being looked at.
        let folded = lane.id == .done && self.lane != .done && !showAllDone
        Button {
            if lane.id == .done, self.lane != .done { showAllDone.toggle() }
        } label: {
            HStack(spacing: AeroricSpace.s) {
                if lane.id == .done, self.lane != .done {
                    Image(systemName: folded ? "chevron.right" : "chevron.down")
                        .font(.system(size: 9, weight: .semibold))
                        .foregroundStyle(AeroricColor.textTertiary)
                }
                WorkLaneHeader(lane: lane.id, count: lane.items.count)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(.horizontal, AeroricSpace.s)
        .padding(.top, AeroricSpace.l)
        .accessibilityIdentifier(lane.id == .done ? "tasks.done.more" : "tasks.lane.\(lane.id.rawValue)")
        if lane.items.isEmpty {
            Text(lane.id.emptyText)
                .font(.system(size: AeroricType.secondary))
                .foregroundStyle(AeroricColor.textTertiary)
                .padding(.horizontal, AeroricSpace.s)
        }
        if !folded {
            ForEach(lane.items) { row($0) }
        }
    }

    private func row(_ item: WorkItem) -> some View {
        WorkRow(item: item, look: look(item), expanded: expanded.contains(item.id),
                selected: embed == nil && item.taskID != nil && item.taskID == selectedTaskID,
                showOutput: item.todo.map { showOutput.contains($0.id) } ?? false,
                perform: { perform($0, on: item) }, onOpen: { open(item, board: false) },
                onToggle: { toggle(item.id) },
                onToggleOutput: { if let id = item.todo?.id { toggleOutput(id) } })
            .contextMenu { menu(item) }
    }

    // MARK: 项目首页

    /// Lanes with nothing in them are left out, title and all.
    static func embeddedLanes(_ lanes: [WorkBoard.Lane], _ embed: Embed) -> [WorkBoard.Lane] {
        lanes.filter { embed.lanes.contains($0.id) && !$0.items.isEmpty }
    }

    private func embedded(_ lanes: [WorkBoard.Lane], _ embed: Embed) -> some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            ForEach(Self.embeddedLanes(lanes, embed)) { lane in
                WorkLaneHeader(lane: lane.id, count: lane.items.count)
                    .padding(.horizontal, AeroricSpace.s)
                    .padding(.top, AeroricSpace.xxl)
                ForEach(lane.items.prefix(embed.limit)) { row($0) }
                if lane.items.count > embed.limit {
                    Button("还有 \(lane.items.count - embed.limit) 条") {
                        projectFilter = embed.projectID
                        embed.onMore(lane.id)
                    }
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                    .fixedSize()
                    .padding(.leading, AeroricSpace.s)
                    .accessibilityIdentifier("project.home.more.\(lane.id.rawValue)")
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    // MARK: Behaviour

    private func toggle(_ id: String) {
        withAnimation(.easeOut(duration: 0.18)) {
            if expanded.contains(id) { expanded.remove(id) } else { expanded.insert(id) }
        }
    }

    private func toggleOutput(_ id: String) {
        if showOutput.contains(id) { showOutput.remove(id) } else { showOutput.insert(id) }
    }

    /// A click on the row or card itself.
    private func open(_ item: WorkItem, board: Bool) {
        switch item {
        case let .attention(row, _):
            if !calls.openAttention(row) { selectedTaskID = row.task.id }
        case let .dream(row): calls.openDreams(row)
        case let .wiki(row): calls.openWiki(row.projectId)
        case let .todo(todo, _):
            if board {
                if let task = todo.latestTaskId { selectedTaskID = task } else { editing = todo }
            } else {
                toggle(item.id)
            }
        case let .task(task): selectedTaskID = task.id
        }
    }

    private func perform(_ action: WorkBoard.Action, on item: WorkItem) {
        let todo = item.todo
        switch action.kind {
        case .answer, .open, .openSession:
            if let task = item.taskID { selectedTaskID = task }
        case .resume:
            if let task = item.taskID { Task { await calls.continueTask(task) } }
        case .review:
            open(item, board: true)
        case .accept: if let todo { Task { await todoStore.decide(todo, "accept") } }
        case .take: if let todo { Task { await todoStore.decide(todo, "take") } }
        case .drop: if let todo { Task { await todoStore.delete(todo) } }
        case .cancelTodo: if let todo { Task { await todoStore.decide(todo, "cancel") } }
        case .reopen: if let todo { Task { await todoStore.decide(todo, "reopen") } }
        case .recheck: if let todo { Task { await todoStore.recheck(todo) } }
        case .delete: deleting = todo
        case .redo, .assign: assigning = todo
        case .edit: editing = todo
        case .source: if let task = todo?.proposedBy { selectedTaskID = task }
        case .stop:
            if case let .task(task) = item { stopping = task }
        }
    }

    /// Right click: everything the row offers, and the session's own menu.
    @ViewBuilder private func menu(_ item: WorkItem) -> some View {
        let actions = WorkBoard.actions(item)
        ForEach(actions.visible + actions.more) { action in
            Button(action.title, role: action.style == .destructive ? .destructive : nil) { perform(action, on: item) }
        }
        if case let .task(task) = item {
            Button("打开", systemImage: "arrow.up.forward.app") { selectedTaskID = task.id }
            Divider()
            Button(task.starred ? "取消置顶" : "置顶", systemImage: task.starred ? "pin.slash" : "pin") {
                calls.starTask(task.id)
            }
            Button(task.archived ? "取消归档" : "归档", systemImage: "archivebox") { calls.archiveTask(task.id) }
        }
    }

    private func projectColor(_ id: String) -> Color {
        ProjectColor.color(projects.first { $0.id == id }?.color)
            ?? TaskMetaLine.tints[ProjectTint.index(for: id)]
    }

    private func projectName(_ id: String?) -> String? {
        guard let id else { return nil }
        return projects.first { $0.id == id }?.name ?? "项目已移除"
    }

    /// The facts a row and a card show, worked out once.
    private func look(_ item: WorkItem) -> WorkLook.Item {
        var look = WorkLook.Item(status: WorkBoard.status(item), actions: WorkBoard.actions(item),
                                 running: WorkBoard.isRunning(item), time: WorkLook.time(item.atMs))
        if embed != nil {
            // The whole page is this project's.
        } else if let id = item.projectID {
            look.project = projectName(id)
            look.projectDot = projectColor(id)
        } else if case .dream = item {
            look.project = "全局"
        }
        func agent(_ task: TaskStore.TaskEntry) {
            look.harness = (task.harness, task.agent)
            let name = calls.presetTitle(task.agentConfigID) ?? AgentGlyph.displayName(for: task.harness ?? task.agent)
            look.agent = [name, task.model].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " › ")
        }
        switch item {
        case let .attention(row, todo):
            agent(row.task)
            look.quote = row.detail
            look.todo = todo
            look.starred = row.task.starred
        case let .dream(row):
            look.meta = MemoryText.dreamAttention(row.count)
        case let .wiki(row):
            look.quote = MemoryText.wikiBacklogDetail(row, project: projectName(row.projectId) ?? row.projectId)
        case let .todo(todo, task):
            if let task { agent(task) } else if let last = todo.assignments.last {
                look.harness = (nil, last.agent)
                look.agent = last.label ?? AgentGlyph.displayName(for: last.agent)
            }
            look.todo = todo
            look.dashed = todo.state == "open"
            look.quote = TodoText.needsRedo(todo) ? todo.progressDetail : nil
            look.notes = todo.notes.isEmpty ? nil : todo.notes
            look.check = TodoText.checkStatus(todo)
            look.checkTone = todo.lastCheck?.state == "passed" ? .success
                : todo.lastCheck?.state == "running" ? .running : .warning
            look.fixes = TodoText.fixes(todo)
            if todo.state == "open", !todo.check.isEmpty { look.meta = "有验收检查" }
            if todo.isProposed, let from = todo.proposedBy {
                look.meta = "来自会话" + (tasks.first { $0.id == from }.map { "「\($0.title)」" } ?? "")
            }
            look.cancelled = todo.state == "cancelled"
        case let .task(task):
            agent(task)
            look.starred = task.starred
            look.dashed = task.status == WorkBoard.notStarted
            if let branch = task.worktreeBranch, !branch.isEmpty { look.meta = "分支 \(branch)" }
        }
        return look
    }
}

extension WorkLook {
    /// What `WorkRow` and `WorkCard` draw for one item.
    struct Item {
        var status: WorkBoard.Status
        var actions: WorkBoard.Actions
        var running: Bool
        var time: String?
        var project: String?
        var projectDot: Color?
        var harness: (String?, String?)?
        var agent: String?
        /// A question, a failure, what went wrong: set apart on the card.
        var quote: String?
        var notes: String?
        var meta: String?
        var check: String?
        var checkTone: WorkBoard.Tone = .muted
        var fixes: String?
        var todo: LiveTodo?
        var starred = false
        var dashed = false
        var cancelled = false
    }
}
