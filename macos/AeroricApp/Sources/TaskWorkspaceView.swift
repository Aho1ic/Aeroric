import AeroricClient
import AeroricProtocol
import AeroricUI
import AppKit
import SwiftUI

/// P5-03 App 场景接线：宿主 ready 后，详情列从 shell 占位切到任务工作区
/// 视图——左侧任务列表（窗口局部过滤）＋右侧详情头；选中运行中任务挂
/// 原生会话页（宿主以结构化方式运行的任务），或 P5-01 终端（未迁移的自定义包装 Agent）。
/// 任务生命周期调用全部走 `AppServices`（类型化 workspace client），
/// 本视图不触碰 wire 格式（INV-02 归属不变）。
/// The workspace's surfaces, as navigation rows rather than a tab strip.
///
/// ## Why these are rows and not segments (2026-10-13)
///
/// They used to be the 12 segments of one `NativeSegmentedPicker` across the
/// top of the detail column. Measured in the real window: 12 segments plus
/// the leaked group title spanning 1516pt, which put "run a task" at the
/// same visual weight as "运维" and made the daily job one of thirteen
/// peers — the "杂乱" the user reported.
///
/// The reference clients under `harness/` agree on the alternative:
/// **top-level navigation is a grouped sidebar; a tab strip is for open
/// documents** (`opencode` `titlebar.tsx:172-186` keeps session tabs in the
/// titlebar while navigation lives in the sidebar; `deepseek-harness`
/// `columns.ts:21-39`; `codeg`'s sidebar is `folders / chats / recent` —
/// `sidebar-view-mode-storage.ts:30,39`). So each surface becomes a
/// `SidebarItem` in one of the four groups, and the grouping is what carries
/// the hierarchy the flat strip had lost.
enum WorkspaceSection: String, CaseIterable, Hashable, Sendable {
    /// B5-1: long-term memory, at the top of the sidebar (Q-M7 b).
    case memory
    /// B5.5-1: the project Wiki, under 记忆 (Q-W4).
    case wiki
    case tasks
    /// A19: tasks waiting on the user, and recent failures.
    case attention
    /// 2026-11-15 工作安排第一批: 待办.
    case todos
    /// A12 (2026-11-14): 自动化, once 定时任务; also on events since 2026-12-22.
    case schedule
    case canvas
    /// G: connections, pools, routes and agent configurations.
    case agentConfigs
    case connections
    case infrastructure
    case database
    case notebook
    case extensions
    case remote
    case operations

    /// The row label. A plain `String` (not a `LocalizedStringKey`) because
    /// the sidebar row model carries text, not view builders.
    var title: String {
        switch self {
        case .memory: "记忆"
        case .wiki: "Wiki"
        case .tasks: "任务"
        case .attention: "需要我处理"
        case .todos: "待办"
        case .schedule: "自动化"
        case .canvas: "画布"
        case .agentConfigs: "Agent 配置"
        case .connections: "SSH"
        case .infrastructure: "设施"
        case .database: "数据库"
        case .notebook: "笔记"
        case .extensions: "扩展"
        case .remote: "远控"
        case .operations: "运维"
        }
    }

    /// The sidebar row id. One namespace with the project rows, so the
    /// selection binding carries either kind and the shell stays ignorant of
    /// which is which.
    var sidebarID: String { "section.\(rawValue)" }

    /// Leading glyph for the navigation row.
    var systemImage: String {
        switch self {
        case .memory: "brain"
        case .wiki: "book.closed"
        case .tasks: "checklist"
        case .attention: "bell.badge"
        case .todos: "checkmark.circle"
        case .schedule: "clock.arrow.circlepath"
        case .canvas: "square.on.square.dashed"
        case .agentConfigs: "slider.horizontal.3"
        case .connections: "network"
        case .infrastructure: "shippingbox"
        case .database: "cylinder"
        case .notebook: "book"
        case .extensions: "puzzlepiece.extension"
        case .remote: "antenna.radiowaves.left.and.right"
        case .operations: "gauge.with.dots.needle.67percent"
        }
    }

    /// Which labelled group the row sits under. The split is by *what the
    /// surface is for*, which is the hierarchy the flat strip could not
    /// express: the work, the project-scoped tools, and the machine-level
    /// configuration.
    /// Host wiring per section (M4b audit, research/sections-audit.md): only
    /// Agent tools gets real data today; the rest explain what they will do.
    var status: ToolSectionStatus {
        switch self {
        case .tasks, .attention, .todos, .schedule, .canvas, .agentConfigs, .memory, .wiki: .wired
        case .connections: .wired
        case .infrastructure: .comingSoon("Docker 容器与镜像、端口占用、Conda 环境。")
        case .database: .comingSoon("SQLite、Redis、MongoDB 的浏览与查询。")
        case .notebook: .comingSoon("项目笔记、同步与知识检索。")
        // 2026-12-22: four tabs; each says itself what it cannot do yet.
        case .extensions: .wired
        case .remote: .comingSoon("与手机配对、设备管理与远程访问审计。")
        case .operations: .comingSoon("用量统计、诊断与通知中心。")
        }
    }

    var group: SidebarGroup {
        switch self {
        case .tasks, .attention, .todos, .schedule, .canvas, .agentConfigs, .memory, .wiki: .work
        case .database, .notebook: .tools
        case .connections, .infrastructure, .extensions, .remote, .operations: .system
        }
    }

    /// Whether the row is offered in the sidebar and the command palette.
    /// 2026-10-30: files and Git moved into the session's side panel, IDE
    /// and Agent tools were dropped; database and notebook stay hidden until
    /// they are built, so the 工具 group shows nothing.
    var listed: Bool {
        switch self {
        case .database, .notebook: false
        // 2026-12-10: 需要我处理 and 待办 are lanes of the 任务 page.
        case .attention, .todos: false
        // 1124: phone pairing lives in Settings › 集成 › 远程与手机.
        case .remote: false
        default: true
        }
    }

    /// Resolve a sidebar row id back to its surface. `nil` for project rows
    /// and anything unrecognised — the caller decides the fallback.
    static func resolve(sidebarID: String?) -> WorkspaceSection? {
        guard let sidebarID, sidebarID.hasPrefix("section.") else { return nil }
        let section = WorkspaceSection(rawValue: String(sidebarID.dropFirst("section.".count)))
        // 2026-12-10: an old link to 需要我处理 or 待办 lands on 任务.
        return section == .attention || section == .todos ? .tasks : section
    }

    /// The 任务 lane an old 需要我处理 / 待办 link means.
    static func lane(sidebarID: String?) -> WorkLane? {
        switch sidebarID {
        case WorkspaceSection.attention.sidebarID: .needsYou
        case WorkspaceSection.todos.sidebarID: .queued
        default: nil
        }
    }
}

struct TaskWorkspaceView: View {
    let services: AppServices
    /// The shell's sidebar selection. The navigation spine lives in the
    /// shell (`ProjectSidebar`); this view renders whichever surface the
    /// selected row names. A project row (or nothing) falls back to the task
    /// surface, which is the app's default view.
    @Binding var selection: String?
    /// 本窗口的项目作用域：侧栏选中一个**项目**行时＝那个项目，否则 nil。
    ///
    /// 窗口局部，不进 store——`TaskStore` 由所有窗口共享，把作用域存进去会让
    /// 两个窗口互相覆盖对方的选择（§2.4「selected project 归窗口」）。
    @State private var scopedProjectID: String?
    /// 每窗口选中的任务 id（窗口局部状态，不进 store）。
    @State private var selectedTaskID: String?
    /// 2026-11-13: members for the next new-session page's discussion.
    @State private var discussionPrefill: DiscussionPrefill?
    @State private var visitedTaskIDs: Set<String> = []
    @State private var taskProjectContexts: [String: String] = [:]
    @State private var taskFilterText = ""
    /// 2026-12-10: the 任务 page's lane filter; nil is 全部.
    @State private var workLane: WorkLane?
    /// 2026-11-02: unsent new-session pages and last choices, across
    /// restarts. 2026-12-09: kept in `NewSessionDraftStore`; this view reads
    /// it only in actions, so typing on a page never redraws the window.
    @State private var drafts = NewSessionDraftStore()
    private var draftBook: NewSessionDraftBook {
        get { drafts.book }
        nonmutating set { drafts.book = newValue }
    }
    @State private var projectContextID: String?
    /// Set while `openProjectFile` selects the project the file is in.
    @State private var openingProjectFile = false
    @State private var resourceBook = ProjectResourceBook()
    /// This window's Git snapshot (B4-24).
    @State private var gitStore = GitStore()
    @State private var taskInputGate = TaskPresentationInputGate()
    @State private var terminalPresentationOwner = UUID()
    @State private var visitedResourceProjects: Set<String> = []
    @Environment(\.mainShellInspectorColumn) private var shellBudget
    @Environment(\.mainShellNavigationEpoch) private var navigationEpoch
    @Environment(\.mainShellInspectorWidth) private var inspectorWidthPreference
    @Environment(\.mainShellInspectorOverlay) private var inspectorOverlay
    @AppStorage("settings.surfacePreference") private var surfaceRawValue = SurfacePreference.glass.rawValue
    @State private var submissionCheck: String?
    @State private var sqlDraft = "SELECT 1;"
    /// native 模式下能力未验证会话的用户主动切换（不自动改全局偏好，
    /// P5-02 语义）。
    /// Q25: bottom terminal dock. Expanded by default at 28% of the column.
    @State private var terminalExpanded = true
    @SceneStorage("session.terminal-fraction") private var terminalFraction =
        Double(NativePanelGeometry.mainShell.terminalInitialFraction)
    /// Q17: codeg auxiliary panel tabs.
    @State private var auxiliaryTab: AuxiliaryTab = .progress
    /// R2-2: the 改动 tab's state, for the selected task.
    @State private var changesStore: ChangesStore?
    /// B6: the 交付物 section of the selected task.
    @State private var artifactStore: ArtifactStore?
    /// M2: 这次用到的记忆 of the selected task.
    @State private var memoryUsesStore: MemoryUsesStore?
    /// R2-3b: a delegated child to show on 改动 · 相对原目录 once selected.
    @State private var originFor: String?
    @AppStorage(NewSessionLayout.defaultHarnessKey) private var defaultHarness = "codex"
    /// 2026-10-30: 改动 and Git 日志 became one Git tab (the Git page moved here).
    /// 2026-12-08: 详情 became the session card, 浏览器 and 电脑 open from it.
    enum AuxiliaryTab: Hashable { case progress, changes, files, git }
    /// The live browser or desktop picture, opened from a session's card.
    struct ToolSheet: Identifiable { let task: String; let project: String; let tool: String; var id: String { task + tool } }
    @State private var toolSheet: ToolSheet?
    /// 2026-12-11: a native subagent opened from 委派.
    struct SubagentSheet: Identifiable { let task: String; let agent: LiveSubagent; var id: String { task + agent.id } }
    @State private var subagentSheet: SubagentSheet?
    /// B4′: the selected task's checkpoint (进度), re-read while that tab shows.
    @State private var checkpoint: LiveCheckpoint?
    @State private var checkpointBranchOf: String?
    @State private var checkpointStale: [LiveStaleConclusion] = []
    @State private var checkpointError: String?
    /// B4-1: the selected task's review loop, read with its checkpoint.
    @State private var reviewPanel: ReviewPanelModel?
    @State private var reviewPanelTask: String?
    /// B4-2: the selected task's delegations, read with its checkpoint.
    @State private var delegationPanel: DelegationPanelModel?
    @State private var delegationPanelTask: String?
    /// B4-3: the board the selected task works on.
    @State private var boardPanel: BoardPanelModel?
    @State private var boardPanelTask: String?

    /// Which surface the selected navigation row names. A project row or an
    /// empty selection is the task surface — the app's default view.
    private var activeSection: WorkspaceSection {
        WorkspaceSection.resolve(sidebarID: selection) ?? .tasks
    }

    var body: some View {
        // Split so the type checker sees three small chains, not one large one.
        navigationHandlers(sessionHandlers(layout))
            .sheet(isPresented: Binding(
                get: { services.openRemoteRequested },
                set: { services.openRemoteRequested = $0 }
            )) {
                OpenRemoteProjectSheet(
                    store: services.sshHostsStore,
                    onOpened: { id in
                        services.openRemoteRequested = false
                        Task { @MainActor in
                            await services.refreshWorkspace()
                            // 1123: like a local project, open to its new-session page.
                            selection = SessionNavigation.draft(projectID: id)
                        }
                    },
                    onCancel: { services.openRemoteRequested = false }
                )
            }
            .alert(submissionCheck?.hasPrefix("已记住") == true || submissionCheck?.hasPrefix("没有记住") == true
                   ? "记忆" : "原交办核对", isPresented: Binding(
                get: { submissionCheck != nil },
                set: { if !$0 { submissionCheck = nil } }
            )) {
                Button("好", role: .cancel) {}
            } message: {
                Text(submissionCheck ?? "")
            }
    }

    private var showsAuxiliary: Bool {
        !usesFullWorkspace && (shellBudget?.width ?? 0) > 0
    }

    /// F3: a window too narrow for the column shows the panel over the
    /// content instead of squeezing the conversation.
    private var showsAuxiliaryOverlay: Bool {
        !usesFullWorkspace && !showsAuxiliary && inspectorOverlay?.wrappedValue == true
    }

    /// Overhaul M1: the centre is the opaque reading canvas; the auxiliary
    /// panel sits flush beside it behind a hairline drag strip, with a glass
    /// tab strip over opaque content. Its budgeted width includes the strip.
    /// It stays mounted while hidden so its list identities survive a toggle.
    private var layout: some View {
        HStack(spacing: 0) {
            VStack(spacing: 0) {
                fileTabs
                centralContent
                    .environment(\.openMessageLink, OpenMessageLink { openMessageLink($0) })
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(AeroricColor.canvas)
            if let shellBudget, !showsAuxiliaryOverlay {
                let gap = NativePanelGeometry.mainShell.handleWidth
                let panelWidth = max(0, (shellBudget.width > 0
                    ? shellBudget.width : NativePanelGeometry.mainShell.minimumInspectorWidth) - gap)
                InspectorResizeHandle(width: inspectorWidthPreference,
                                      effectiveWidth: shellBudget.width,
                                      totalWidth: shellBudget.totalWidth)
                    .frame(width: showsAuxiliary ? gap : 0)
                    .allowsHitTesting(showsAuxiliary)
                auxiliaryPanel
                    .frame(width: panelWidth)
                    .frame(maxHeight: .infinity)
                    .modifier(AuxiliaryCard())
                    .frame(width: showsAuxiliary ? panelWidth : 0)
                .clipped()
                .opacity(showsAuxiliary ? 1 : 0)
                .allowsHitTesting(showsAuxiliary)
                .accessibilityHidden(!showsAuxiliary)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        // Behind the drag strip and the panel's rounded corners.
        .background(AeroricColor.canvas)
        .overlay(alignment: .trailing) {
            if showsAuxiliaryOverlay { auxiliaryOverlay }
        }
    }

    private var auxiliaryOverlay: some View {
        ZStack(alignment: .trailing) {
            // A click outside the panel closes it.
            Color.black.opacity(0.001)
                .contentShape(Rectangle())
                .onTapGesture { inspectorOverlay?.wrappedValue = false }
            auxiliaryPanel
                .frame(width: NativePanelGeometry.mainShell.defaultInspectorWidth)
                .frame(maxHeight: .infinity)
                .modifier(AuxiliaryCard())
                .shadow(color: .black.opacity(0.28), radius: 18, x: -4)
            Button("") { inspectorOverlay?.wrappedValue = false }
                .keyboardShortcut(.cancelAction)
                .opacity(0)
                .frame(width: 0, height: 0)
                .accessibilityHidden(true)
        }
        .transition(.move(edge: .trailing).combined(with: .opacity))
    }

    private func sessionHandlers<Content: View>(_ content: Content) -> some View {
        content
        .onChange(of: linkedFolderPaths) { _, _ in
            // Linking or unlinking a folder redraws the tree's top level.
            guard let project = resourceProject, resourceBook.scene(project.id).directories[""] != nil else { return }
            Task { await loadDirectory("", in: project) }
        }
        .onChange(of: selectedTask?.status) { _, status in
            // Q25: a hook-reported wait expands the dock. Only retain focus
            // when the user was already looking at this active key window;
            // background status updates must not take over the keyboard.
            guard status == "input_required", taskSurfaceVisible else { return }
            terminalExpanded = true
            let coordinator = services.terminalCoordinator
            let taskMatches = coordinator?.taskID == selectedTaskID
            let holdsLease = coordinator?.holdsLease == true
            let appWasActive = NSApp.isActive
            let targetWindowWasKey = coordinator?.renderer.window?.isKeyWindow == true
            guard TaskTerminalFocusPolicy.shouldFocus(
                appIsActive: appWasActive,
                windowIsKey: targetWindowWasKey,
                taskMatches: taskMatches,
                holdsLease: holdsLease
            ), let coordinator else { return }
            DispatchQueue.main.async {
                guard let window = coordinator.renderer.window,
                      TaskTerminalFocusPolicy.shouldFocus(
                          appIsActive: appWasActive && NSApp.isActive,
                          windowIsKey: window.isKeyWindow,
                          taskMatches: coordinator.taskID == selectedTaskID,
                          holdsLease: coordinator.holdsLease
                      ) else { return }
                window.makeFirstResponder(coordinator.renderer)
            }
        }
        .onChange(of: resourceProjectID, initial: true) { _, id in
            if let id {
                visitedResourceProjects.insert(id)
                Task { await restoreTabs(id) }
            }
        }
        .onChange(of: navigationEpoch) { _, _ in
            // An explicit task/draft navigation wins even when its sidebar
            // value was already selected. Preserve the reusable target.
            // 2026-12-22: 项目首页 too, except when the project was selected
            // to show one of its files.
            let showingFile = openingProjectFile
            openingProjectFile = false
            if SessionNavigation.taskID(selection) != nil || draftScope != nil || (homeProject != nil && !showingFile),
               let id = resourceProjectID { resourceBook.showTask(projectID: id) }
        }
        .onChange(of: taskSurfaceVisible, initial: true) { _, visible in
            taskInputGate.update(taskID: selectedTaskID, visible: visible)
            if !visible || selectedTaskID.map({ !taskInputGate.permits($0) }) == true {
                services.suspendTerminalInput(presentationOwner: terminalPresentationOwner)
            }
            // Returning only restores reading. Never implicitly take control.
        }
        .onChange(of: services.configurationEpoch) { _, _ in resourceBook.invalidateSnapshots() }
        // Review 2026-11-22: an undo (or any change to the turns) changes
        // which version is current; the deliverables are read again at once
        // instead of when the task is next selected.
        .onChange(of: selectedTaskID.flatMap { services.liveStores[$0]?.turnRecords }) { _, _ in
            guard let id = selectedTaskID, artifactStore?.taskID == id else { return }
            Task { await loadArtifacts(id) }
        }
        .task(id: resourceLoadKey) { await loadCurrentResources() }
    }

    private func navigationHandlers<Content: View>(_ content: Content) -> some View {
        content
        .onAppear { drafts.restoreOnce() }
        .onChange(of: selection, initial: true) { _, newValue in
            if let scope = SessionNavigation.draftScope(newValue) {
                draftBook.open(scope)
                if let projectID = scope.projectID {
                    projectContextID = projectID
                    resourceBook.showTask(projectID: projectID)
                }
            } else if let taskID = SessionNavigation.taskID(newValue) {
                selectedTaskID = taskID
                if let task = services.taskStore.tasks.first(where: { $0.id == taskID }) {
                    projectContextID = task.projectID
                    taskProjectContexts[taskID] = task.projectID
                    scopedProjectID = task.projectID
                    resourceBook.showTask(projectID: task.projectID)
                }
            } else if newValue == SessionNavigation.allTasks {
                scopedProjectID = nil
            } else if let project = services.taskStore.projects.first(where: { $0.id == newValue }) {
                projectContextID = project.id
                scopedProjectID = project.id
            }
        }
        .focusedSceneValue(\.newSessionAction, { openNewSession() })
        .focusedSceneValue(\.closeFileTabAction, closeFrontFileTab)
        .onChange(of: selectedTask?.id, initial: true) { _, newValue in
            guard let newValue, let task = services.taskStore.tasks.first(where: { $0.id == newValue })
            else {
                taskInputGate.leave()
                services.detachTerminal(presentationOwner: terminalPresentationOwner)
                return
            }
            visitedTaskIDs.insert(task.id)
            taskInputGate.update(taskID: task.id, visible: taskSurfaceVisible)
            if services.liveStructured[task.id] == true {
                services.detachTerminal(presentationOwner: terminalPresentationOwner)
            } else if let generation = services.generation(for: task) {
                services.attachTerminal(taskId: task.id, generation: generation,
                                        presentationOwner: terminalPresentationOwner)
                if !taskInputGate.permits(task.id) {
                    services.suspendTerminalInput(presentationOwner: terminalPresentationOwner)
                }
            } else {
                services.detachTerminal(presentationOwner: terminalPresentationOwner)
            }
        }
        .onDisappear {
            taskInputGate.leave()
            services.suspendTerminalInput(presentationOwner: terminalPresentationOwner)
        }
        .onChange(of: selectedTaskID, initial: true) { _, id in
            changesStore = changesStore(for: id)
            if let id, id == originFor, let store = changesStore {
                originFor = nil
                auxiliaryTab = .changes
                Task { await store.showOrigin() }
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: .aeroricShowTool)) { note in
            guard let taskID = note.userInfo?["taskID"] as? String, taskID == selectedTaskID,
                  let tool = note.userInfo?["tool"] as? String, let project = selectedTask?.projectID else { return }
            toolSheet = ToolSheet(task: taskID, project: project, tool: tool)
        }
        .sheet(item: $toolSheet) { toolView($0) }
        .sheet(item: $subagentSheet) { sheet in
            SubagentTranscriptSheet(
                title: sheet.agent.shownTitle,
                status: DelegationText.nativeStatus(sheet.agent.status),
                load: {
                    guard let client = services.sessionsClient else { throw AppServices.ProjectError.notConnected }
                    let page = try await client.fullHistory(taskId: sheet.task, subagent: sheet.agent.id)
                    return page.messages.map(SessionBlockMapping.message)
                },
                onClose: { subagentSheet = nil })
        }
        .onReceive(NotificationCenter.default.publisher(for: .aeroricShowChanges)) { note in
            guard let taskID = note.userInfo?["taskID"] as? String, taskID == selectedTaskID,
                  let store = changesStore(for: taskID) else { return }
            changesStore = store
            auxiliaryTab = .changes
            Task { await store.show(turn: note.userInfo?["turnID"] as? String) }
        }
        .onChange(of: selectedTaskID.flatMap { services.liveStructured[$0] }) { _, structured in
            // A native session has no PTY: never keep a terminal poll for it.
            if structured == true { services.detachTerminal(presentationOwner: terminalPresentationOwner) }
        }
        .onChange(of: services.requestedSelection) { _, requested in
            guard let requested else { return }
            selection = requested
            services.requestedSelection = nil
        }
        .onChange(of: selection, initial: true) { _, chosen in
            // 2026-12-10: 需要我处理 and 待办 open the 任务 page on their lane.
            guard let lane = WorkspaceSection.lane(sidebarID: chosen) else { return }
            workLane = lane
            selection = WorkspaceSection.tasks.sidebarID
        }
        .onChange(of: services.requestedNewSessionLike) { _, taskID in
            guard let taskID else { return }
            services.requestedNewSessionLike = nil
            openNewSession(like: taskID)
        }
        .onChange(of: services.requestedImportFork) { _, request in
            guard let request else { return }
            services.requestedImportFork = nil
            openImportFork(request)
        }
    }

    /// `/clear` (N4 D6): the new-session page prefilled like this task; the
    /// current session stays as it is.
    private func openNewSession(like taskID: String) {
        guard let task = services.taskStore.tasks.first(where: { $0.id == taskID }) else { return }
        let target = SessionNavigation.draft(projectID: task.projectID)
        guard let scope = SessionNavigation.draftScope(target) else { return }
        let configuration = services.sessionConfigurations(projectID: task.projectID).first { $0.agent == task.agent }
        let config = services.liveStores[taskID]?.model?.config
        draftBook.open(scope)
        draftBook.edit(scope) { draft in
            if let configuration {
                draft.selectHarness(configuration.harness)
                draft.apply(configuration)
            }
            if let model = config?.model { draft.task.model = model }
            if let permission = config?.permission { draft.selectPermission(permission) }
        }
        selection = target
    }

    /// 分叉为新会话 from an import: the project's new-session page (the global
    /// one for a session outside every project) with the chosen harness and the
    /// session's recent turns as the opening prompt; nothing is sent yet.
    private func openImportFork(_ request: ImportForkRequest) {
        let target = request.projectID.map { SessionNavigation.draft(projectID: $0) } ?? SessionNavigation.globalDraft
        guard let scope = SessionNavigation.draftScope(target) else { return }
        let configuration = NewSessionLayout.firstConfiguration(
            for: request.harness, in: services.sessionConfigurations(projectID: request.projectID))
        draftBook.open(scope)
        draftBook.edit(scope) { draft in
            draft.selectHarness(request.harness)
            if let configuration { draft.apply(configuration) }
            draft.task.prompt = request.prompt
        }
        selection = target
    }

    // MARK: - Auxiliary panel (Q17: 详情 / 文件 / 改动 / Git 日志)

    private var auxiliaryPanel: some View {
        VStack(spacing: 0) {
            // v3: icon tabs across the top (codeg aux panel header).
            // 2026-11-04: five tabs no longer fit a narrow panel — then only
            // the selected one keeps its title (help names the rest). Either
            // way the slider spans the strip (2026-11-05).
            ViewThatFits(in: .horizontal) {
                auxiliaryTabs(.iconAndTitle)
                auxiliaryTabs(.iconsWithSelectedTitle)
            }
            .padding(.horizontal, 8)
            .frame(height: 40)
            // 2026-11-05 (owner): no glass here — the strip sits on the
            // panel's own deeper ground; glass read too bright.
            .accessibilityElement(children: .contain)
            .accessibilityLabel("辅助面板")
            .accessibilityIdentifier("auxiliary.tabs")
            HairlineDivider()
            auxiliaryPanes
        }
    }

    private func auxiliaryTabs(_ mode: CapsuleSlider<AuxiliaryTab>.LabelMode) -> some View {
        CapsuleSlider(selection: $auxiliaryTab, groupTitle: "辅助面板", mode: mode,
                      identifier: "auxiliary.tab-slider", fill: true, recessed: true, segments: [
            .init(value: .progress, title: "进度", glyph: .progress),
            .init(value: .changes, title: "改动", glyph: .changes),
            .init(value: .files, title: "文件", glyph: .files),
            .init(value: .git, title: GitPageText.tabTitle("Git", count: gitStore.changes.count), glyph: .git),
        ])
    }

    private var auxiliaryPanes: some View {
            ZStack {
                resourceInspector
                    .opacity(auxiliaryTab == .files ? 1 : 0)
                    .allowsHitTesting(auxiliaryTab == .files)
                    .accessibilityHidden(auxiliaryTab != .files)
                auxiliaryProgress
                    .opacity(auxiliaryTab == .progress ? 1 : 0)
                    .allowsHitTesting(auxiliaryTab == .progress)
                    .accessibilityHidden(auxiliaryTab != .progress)
                auxiliaryChanges
                    .opacity(auxiliaryTab == .changes ? 1 : 0)
                    .allowsHitTesting(auxiliaryTab == .changes)
                    .accessibilityHidden(auxiliaryTab != .changes)
                auxiliaryGit
                    .opacity(auxiliaryTab == .git ? 1 : 0)
                    .allowsHitTesting(auxiliaryTab == .git)
                    .accessibilityHidden(auxiliaryTab != .git)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    /// Git for the project in front (2026-10-30): the panel that replaced
    /// the Git page. A file's diff opens as a centre tab.
    @ViewBuilder private var auxiliaryGit: some View {
        if let project = resourceProject {
            GitSidebarPanel(
                store: gitStore,
                onAction: { action in
                    Task { await services.performGit(gitStore, projectPath: project.path, action: action) }
                },
                onOpenDiff: { change in
                    openPreview(.init(projectID: project.id, path: change.path,
                                      kind: change.status == "?" ? .untracked
                                          : change.staged ? .stagedDiff : .unstagedDiff))
                },
                onGenerate: { await services.generateCommitMessage(gitStore, projectPath: project.path) },
                pulls: services.pullReviewBook,
                onOpenFinding: { path in openPreview(.init(projectID: project.id, path: path, kind: .file)) },
                onOpenTask: { taskID in services.requestedSelection = SessionNavigation.task(taskID) }
            )
            .task(id: gitRefreshKey) {
                guard auxiliaryTab == .git, showsAuxiliary || showsAuxiliaryOverlay else { return }
                await services.refreshGit(gitStore, projectPath: project.path)
                await services.pullReviewBook.show(projectID: project.id)
            }
        } else {
            PaneEmptyState(systemImage: "folder.badge.questionmark",
                           title: resourceProjectID == nil ? "未选择项目" : "原项目不可用",
                           hint: "选一个项目看它的仓库")
        }
    }

    /// B4′: the selected task's checkpoint, with a constraint, a settled
    /// obligation or a side branch added from here.
    /// R2-2: the 改动 tab for the selected task.
    @ViewBuilder private var auxiliaryChanges: some View {
        if let store = changesStore, store.taskID == selectedTaskID {
            ChangesPanel(store: store)
        } else {
            Text("选择一个会话查看它的改动。")
                .font(.system(size: AeroricType.secondary))
                .foregroundStyle(AeroricColor.textSecondary)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func toolView(_ sheet: ToolSheet) -> some View {
        VStack(spacing: 0) {
            HStack(spacing: AeroricSpace.m) {
                GlyphTile(sheet.tool == "browser" ? .web : .desktop, size: 26)
                Text(sheet.tool == "browser" ? "浏览器" : "电脑").font(.system(size: AeroricType.headline, weight: .semibold))
                Spacer()
                Button("关闭") { toolSheet = nil }
                    .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                    .keyboardShortcut(.cancelAction)
            }
            .padding(AeroricSpace.l)
            HairlineDivider()
            if let client = services.sessionsClient {
                if sheet.tool == "browser" {
                    BrowserPanelHost(taskID: sheet.task, projectID: sheet.project, actions: client)
                } else {
                    ComputerPanelHost(taskID: sheet.task, projectID: sheet.project, actions: client)
                }
            }
        }
        .frame(width: 860, height: 680)
    }

    private func changesStore(for taskID: String?) -> ChangesStore? {
        guard let taskID, let client = services.sessionsClient else { return nil }
        if let store = changesStore, store.taskID == taskID { return store }
        return ChangesStore(taskID: taskID, actions: client)
    }

    @ViewBuilder private var auxiliaryProgress: some View {
        if let taskID = selectedTaskID {
            CheckpointPanel(
                checkpoint: checkpoint?.taskId == taskID ? checkpoint : nil,
                errorText: checkpointError,
                isBranch: checkpointBranchOf != nil,
                onAddConstraint: { text in
                    Task { await checkpointAction { try await $0.addConstraint(taskId: taskID, text: text) } }
                },
                onSetObligation: { id, state in
                    Task { await checkpointAction { try await $0.setObligation(taskId: taskID, id: id, state: state) } }
                },
                onStartBranch: {
                    Task {
                        await checkpointAction { client in
                            let branch = try await client.startBranch(taskId: taskID)
                            await services.refreshWorkspace()
                            services.requestedSelection = SessionNavigation.task(branch)
                        }
                    }
                },
                onReturnBranch: {
                    Task {
                        await checkpointAction { client in
                            let parent = try await client.returnBranch(taskId: taskID)
                            if !parent.isEmpty { services.requestedSelection = SessionNavigation.task(parent) }
                        }
                    }
                },
                onOpenTask: { id in services.requestedSelection = SessionNavigation.task(id) },
                review: reviewPanelTask == taskID ? reviewPanel : nil,
                onReview: { action in
                    switch action {
                    case let .open(id):
                        services.requestedSelection = SessionNavigation.task(id)
                    case let .setEnabled(on):
                        Task { await checkpointAction { try await $0.setReview(taskId: taskID, enabled: on) } }
                    case let .setAutoSend(on):
                        Task {
                            // The open page's card shows the same setting.
                            if let store = services.liveStores[taskID] {
                                await store.setReviewPaused(!on)
                                await loadCheckpoint(taskID)
                            } else {
                                await checkpointAction { try await $0.setReview(taskId: taskID, paused: !on) }
                            }
                        }
                    case let .setFactCheck(on):
                        Task { await checkpointAction { try await $0.setReview(taskId: taskID, factCheck: on) } }
                    case let .pick(choice):
                        Task { await checkpointAction { try await $0.setReview(taskId: taskID, reviewer: choice) } }
                    case .request:
                        Task { await checkpointAction { try await $0.reviewAction("review.request", taskId: taskID) } }
                    }
                },
                // H5: the session's own subagents are listed with its delegations.
                delegation: delegationPanelTask == taskID
                    ? delegationPanel?.with(native: services.liveStores[taskID]?.model?.subagents ?? []) : nil,
                onDelegation: { action in
                    switch action {
                    case let .open(id):
                        services.requestedSelection = SessionNavigation.task(id)
                    case let .openNative(agent):
                        subagentSheet = SubagentSheet(task: taskID, agent: agent)
                    case let .bringBack(id):
                        originFor = id
                        services.requestedSelection = SessionNavigation.task(id)
                    case let .start(contract):
                        Task {
                            await checkpointAction { client in
                                try await client.startDelegation(taskId: taskID, contract: contract)
                                await services.refreshWorkspace()
                            }
                            await loadDelegations(taskID)
                        }
                    case let .saveRole(role):
                        Task {
                            await checkpointAction { try await $0.saveDelegationRole(role) }
                            await loadDelegations(taskID)
                        }
                    case let .deleteRole(id):
                        Task {
                            await checkpointAction { try await $0.deleteDelegationRole(id: id) }
                            await loadDelegations(taskID)
                        }
                    case let .confirmPlan(id):
                        Task {
                            await checkpointAction { try await $0.confirmWorkPlan(taskId: taskID, planId: id) }
                            await services.refreshWorkspace()
                            await loadDelegations(taskID)
                        }
                    }
                },
                board: boardPanelTask == taskID ? boardPanel : nil,
                onBoard: { action in
                    Task {
                        await checkpointAction { client in
                            switch action {
                            case let .add(kind, text):
                                try await client.writeBoard(taskId: taskID, kind: kind, text: text)
                            case let .setState(id, state):
                                try await client.writeBoard(taskId: taskID, id: id, state: state)
                            case let .decide(id, accept):
                                try await client.decideBoard(taskId: taskID, entryId: id, accept: accept)
                            }
                        }
                        await loadBoard(taskID)
                    }
                },
                stale: checkpoint?.taskId == taskID ? checkpointStale : [],
                artifacts: artifactStore?.taskID == taskID ? artifactStore : nil,
                memoryUses: memoryUsesStore?.taskID == taskID ? memoryUsesStore : nil,
                onOpenMemory: { item in services.openMemory(item: item) },
                deliveries: services.liveStructured[taskID] == true
                    ? { id in (try? await services.sessionsClient?.deliveryList(taskId: id)) ?? [] } : nil
            )
            .task(id: progressRefreshKey) {
                guard auxiliaryTab == .progress, showsAuxiliary || showsAuxiliaryOverlay else { return }
                while !Task.isCancelled {
                    await loadCheckpoint(taskID)
                    try? await Task.sleep(for: .seconds(3))
                }
            }
        } else {
            PaneEmptyState(systemImage: "checklist", title: "未选择会话",
                           hint: "选一个会话看它的进度")
        }
    }

    private var progressRefreshKey: String {
        "\(selectedTaskID ?? "")|\(auxiliaryTab == .progress)|\(showsAuxiliary || showsAuxiliaryOverlay)"
    }

    private func loadCheckpoint(_ taskID: String) async {
        guard let client = services.sessionsClient else { return }
        do {
            let read = try await client.checkpoint(taskId: taskID)
            checkpoint = read.checkpoint
            checkpointBranchOf = read.branchOf
            checkpointStale = read.stale
            checkpointError = nil
        } catch {
            checkpointError = "读取检查点失败：\(error)"
        }
        await loadDelegations(taskID)
        await loadBoard(taskID)
        await loadArtifacts(taskID)
        await loadMemoryUses(taskID)
        // B4-1: the review loop beside it; who can review is read once per task.
        guard let review = try? await client.review(taskId: taskID) else { return }
        var next = ReviewPanelModel(settings: review.settings, card: review.card, reviewOf: review.reviewOf)
        if let known = reviewPanel, reviewPanelTask == taskID {
            next.candidates = known.candidates
            next.configurations = known.configurations
            next.auto = known.auto
            next.rules = known.rules
        } else if review.settings != nil, let who = try? await client.reviewers(taskId: taskID) {
            next.candidates = who.candidates
            next.configurations = who.configurations
            next.auto = who.auto
            next.rules = try? await client.reviewRules(taskId: taskID)
        }
        reviewPanel = next
        reviewPanelTask = taskID
    }

    /// B6: what the task delivered; the store is kept while the task stays selected.
    private func loadArtifacts(_ taskID: String) async {
        guard let client = services.sessionsClient else { return }
        let store: ArtifactStore
        if let known = artifactStore, known.taskID == taskID {
            store = known
        } else {
            store = ArtifactStore(taskID: taskID, actions: client)
        }
        await store.load()
        artifactStore = store
    }

    /// M2: what the task was handed or found from memory.
    private func loadMemoryUses(_ taskID: String) async {
        guard let client = services.sessionsClient else { return }
        let store: MemoryUsesStore
        if let known = memoryUsesStore, known.taskID == taskID {
            store = known
        } else {
            store = MemoryUsesStore(taskID: taskID, actions: client)
        }
        await store.load()
        memoryUsesStore = store
    }

    /// B4-3: the board the task works on.
    private func loadBoard(_ taskID: String) async {
        guard let client = services.sessionsClient, let read = try? await client.board(taskId: taskID) else { return }
        boardPanel = BoardPanelModel(board: read.board, shared: read.shared)
        boardPanelTask = taskID
    }

    /// B4-2: the task's delegations, the role library, track records and its audit.
    private func loadDelegations(_ taskID: String) async {
        guard let client = services.sessionsClient else { return }
        // D5: plans first (reading one starts what is due), so units they just
        // started are among the cards read next.
        let plans = (try? await client.workPlans(taskId: taskID)) ?? []
        guard let read = try? await client.delegations(taskId: taskID) else { return }
        var next = DelegationPanelModel(delegations: read.cards, delegateOf: read.delegateOf)
        if read.delegateOf == nil { next.plans = plans }
        // R2-3b: what each copy-working child has left to bring back.
        for card in read.cards where card.contract.workspace == "copy" {
            if let child = card.childTaskId, let copy = try? await client.copyInfo(taskId: child) {
                next.copyPending[child] = copy.pending
            }
        }
        if read.delegateOf == nil {
            next.roles = (try? await client.delegationRoles()) ?? []
            next.stats = (try? await client.delegationStats()) ?? []
            next.audit = (try? await client.delegationAudit(taskId: taskID)) ?? []
            // 2026-11-23: the configurations a delegation can go to, read once per task.
            if let known = delegationPanel, delegationPanelTask == taskID, !known.configurations.isEmpty {
                next.configurations = known.configurations
            } else {
                next.configurations = (try? await client.reviewers(taskId: taskID))?.configurations ?? []
            }
        }
        delegationPanel = next
        delegationPanelTask = taskID
    }

    private func checkpointAction(_ run: (SessionsClient) async throws -> Void) async {
        guard let client = services.sessionsClient else { return }
        do {
            try await run(client)
            if let taskID = selectedTaskID { await loadCheckpoint(taskID) }
        } catch {
            checkpointError = "操作失败：\(error)"
        }
    }

    /// Re-read Git when its tab comes to front or the project changes.
    private var gitRefreshKey: String {
        "\(resourceProject?.path ?? "")|\(auxiliaryTab == .git)|\(showsAuxiliary || showsAuxiliaryOverlay)"
    }

    private var centralContent: some View {
        ZStack {
            // Keep the selected task's input/reading view alive while a
            // draft or independent tool is in front of it.
            taskContent
                .opacity(activeSection == .tasks && draftScope == nil && !previewActive ? 1 : 0)
                .allowsHitTesting(activeSection == .tasks && draftScope == nil && !previewActive)
                .disabled(!taskSurfaceVisible && SessionNavigation.taskID(selection) != nil)
                .accessibilityHidden(activeSection != .tasks || draftScope != nil || previewActive)
            if let scope = draftScope {
                composer(scope)
                    .opacity(previewActive ? 0 : 1)
                    .allowsHitTesting(!previewActive)
                    .disabled(previewActive)
                    .accessibilityHidden(previewActive)
            } else if activeSection == .memory {
                MemoryPage(store: services.memoryStore,
                           projects: services.taskStore.projects.map { (id: $0.id, name: $0.name) },
                           onOpenTask: { id in
                               selection = services.importBook.session(id: id) != nil
                                   ? SessionNavigation.imported(id) : SessionNavigation.task(id)
                           })
                    .opacity(previewActive ? 0 : 1)
                    .allowsHitTesting(!previewActive)
                    .accessibilityHidden(previewActive)
            } else if activeSection == .wiki {
                WikiPage(store: services.wikiStore,
                         projects: services.taskStore.projects.map { (id: $0.id, name: $0.name) },
                         onOpenSource: { projectID, source in
                             if let path = source.notePath {
                                 openProjectFile(projectID, path: path)
                             } else {
                                 services.openMemory(projectID: projectID,
                                                     tab: source.kind == "skill" ? .skills : .experience)
                             }
                         })
                    .opacity(previewActive ? 0 : 1)
                    .allowsHitTesting(!previewActive)
                    .accessibilityHidden(previewActive)
            } else if activeSection == .schedule {
                SchedulePage(store: services.scheduleStore,
                             projects: services.taskStore.projects.map { (id: $0.id, name: $0.name) },
                             agents: services.agentChoices(projectID: ""),
                             // 2026-11-22: a rule may run an Agent configuration (built-ins are the Agents).
                             targets: { projectID in
                                 services.sessionConfigurations(projectID: projectID)
                                     .filter { $0.blockedReasons.isEmpty && AgentConfigCatalog.isCatalogID($0.id) }
                                     .map { RerunTarget(id: $0.id, title: $0.title, agent: $0.agent,
                                                        models: $0.options.models, harness: $0.harness) }
                             },
                             loadTargets: { await services.loadSessionConfigurations(projectID: $0) },
                             onOpenTask: { selection = SessionNavigation.task($0) })
                    .opacity(previewActive ? 0 : 1)
                    .allowsHitTesting(!previewActive)
                    .accessibilityHidden(previewActive)
            } else if activeSection == .agentConfigs {
                AgentConfigPage(store: services.agentConfigStore,
                                openExtensions: { tab in
                                    services.extensionsBook.tab = tab
                                    selection = WorkspaceSection.extensions.sidebarID
                                })
                    .opacity(previewActive ? 0 : 1)
                    .allowsHitTesting(!previewActive)
                    .accessibilityHidden(previewActive)
            } else if activeSection == .connections {
                // A global page with its own header (design v3): no project
                // breadcrumb, no "返回：…" to the last task.
                SshHostsPage(store: services.sshHostsStore)
                    .opacity(previewActive ? 0 : 1)
                    .allowsHitTesting(!previewActive)
                    .accessibilityHidden(previewActive)
            } else if activeSection == .canvas {
                CanvasPage(
                    book: services.canvasBook, resolver: canvasResolver,
                    onOpenSession: { selection = $0 },
                    onOpenFile: { projectID, path in openProjectFile(projectID, path: path) }
                )
                .opacity(previewActive ? 0 : 1)
                .allowsHitTesting(!previewActive)
                .accessibilityHidden(previewActive)
            } else if activeSection != .tasks {
                ToolSectionScaffold(
                    title: activeSection.title, systemImage: activeSection.systemImage,
                    projectName: services.taskStore.projects.first(where: { $0.id == projectContextID })?.name,
                    status: activeSection.status,
                    returnTitle: selectedTask.map { task in
                        "返回：\(services.taskStore.projects.first { $0.id == task.projectID }?.name ?? "原项目") · \(task.title)"
                    },
                    onReturn: { if let task = selectedTask { selection = SessionNavigation.task(task.id) } }
                ) {
                    sectionContent
                }
                .opacity(previewActive ? 0 : 1)
                .allowsHitTesting(!previewActive)
                .accessibilityHidden(previewActive)
            }
            if let importedID = SessionNavigation.importedID(selection), !previewActive {
                let importProject = services.importBook.session(id: importedID)?.projectId
                ImportedSessionPane(
                    book: services.importBook, id: importedID,
                    availability: NewSessionLayout.availability(services.sessionConfigurations(projectID: importProject)),
                    preferredHarness: projectHarness(importProject) ?? defaultHarness,
                    onContinue: { id, path in try await services.continueImported(id, addingProject: path) },
                    onFork: { projectID, harness, prompt in
                        services.requestedImportFork = ImportForkRequest(projectID: projectID, harness: harness, prompt: prompt)
                    }
                )
                .task(id: importProject) {
                    if let importProject { await services.loadSessionConfigurations(projectID: importProject) }
                }
            }
            if previewActive, let id = resourceProjectID, let target = resourceBook.scene(id).target {
                CentralResourcePreview(
                    book: resourceBook, target: target,
                    projectName: resourceProject?.name ?? "原项目不可用",
                    projectAvailable: resourceProject != nil,
                    onRetry: { loadPreview(target) },
                    onOpenFile: { openPreview(.init(projectID: id, path: target.path, kind: .file)) },
                    // Linked folders stay read-only (2026-10-30).
                    onSave: target.kind == .file && FileEditText.writable(target.path)
                        ? { text in Task { await saveTab(target, text: text) } } : nil,
                    excerptTarget: excerptTarget
                )
                .id(target)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    /// What canvas cards point at, looked up in this window's stores (M5).
    private var canvasResolver: CanvasResolver {
        CanvasResolver(
            task: { id in services.taskStore.tasks.first { $0.id == id } },
            imported: { id in services.importBook.session(id: id) },
            projects: { services.taskStore.projects },
            allTasks: { TaskBoard.sorted(services.taskStore.tasks.filter { !$0.archived }) },
            allImported: { services.importBook.sessions },
            readFile: { projectID, path in
                guard let reader = services.projectResourceReader else {
                    return .failure(AppServices.ProjectError.notConnected)
                }
                do { return .success(try await reader.text(projectID: projectID, path: path)) } catch { return .failure(error) }
            }
        )
    }

    private var draftScope: SessionDraftScope? { SessionNavigation.draftScope(selection) }
    private var surface: SurfacePreference { SurfacePreference(rawValue: surfaceRawValue) ?? .glass }
    private var resourceProjectID: String? {
        if let draftScope { return draftScope.projectID }
        if let id = SessionNavigation.taskID(selection) {
            return services.taskStore.tasks.first(where: { $0.id == id })?.projectID ?? taskProjectContexts[id]
        }
        if services.taskStore.projects.contains(where: { $0.id == selection }) { return selection }
        return projectContextID
    }
    private var resourceProject: TaskStore.ProjectEntry? {
        services.taskStore.projects.first { $0.id == resourceProjectID }
    }
    private var previewActive: Bool {
        !usesFullWorkspace && (resourceProjectID.map { resourceBook.scene($0).previewActive } ?? false)
    }
    private var usesFullWorkspace: Bool { activeSection != .tasks && draftScope == nil }
    private var taskSurfaceVisible: Bool {
        activeSection == .tasks && draftScope == nil && !previewActive
            && SessionNavigation.taskID(selection) == selectedTaskID && selectedTaskID != nil
    }
    /// 2026-10-26 C: document tabs replace the old "当前任务/预览" switch.
    /// Present only while this project has an open file tab.
    @ViewBuilder private var fileTabs: some View {
        if !usesFullWorkspace, let id = resourceProjectID, !resourceBook.scene(id).tabs.isEmpty {
            let scene = resourceBook.scene(id)
            FileTabStrip(
                tabs: scene.tabs, active: scene.previewActive ? scene.target : nil,
                isDirty: { resourceBook.isDirty($0) },
                isDeleted: { resourceBook.isDeleted($0) },
                onShowTask: { resourceBook.showTask(projectID: id) },
                onSelect: openPreview,
                onClose: closeTab
            )
        }
    }

    /// Close a tab, asking first when it holds unsaved edits (Q20).
    private func closeTab(_ target: ResourcePreviewTarget) {
        // Letters still being composed are part of what is saved.
        SteadyTextEditor.finishComposing()
        if resourceBook.isDirty(target) {
            let alert = NSAlert()
            alert.messageText = "“\((target.path as NSString).lastPathComponent)”有未保存的修改"
            alert.informativeText = "关闭前要保存吗？"
            alert.addButton(withTitle: "保存")
            alert.addButton(withTitle: "不保存")
            alert.addButton(withTitle: "取消")
            switch alert.runModal() {
            case .alertFirstButtonReturn:
                let text = resourceBook.scene(target.projectID).drafts[target] ?? ""
                Task {
                    if await saveTab(target, text: text) { closeTabNow(target) }
                }
                return
            case .alertSecondButtonReturn:
                break
            default:
                return
            }
        }
        closeTabNow(target)
    }

    private func closeTabNow(_ target: ResourcePreviewTarget) {
        if target.kind == .web {
            InAppWebTabs.shared.close(InAppWebTabs.key(projectID: target.projectID, path: target.path))
        }
        if let next = resourceBook.close(target) { loadPreview(next) }
    }

    /// Write a `.file` tab through the host; false (with an alert) on failure.
    @discardableResult
    private func saveTab(_ target: ResourcePreviewTarget, text: String) async -> Bool {
        guard let reader = services.projectResourceReader else {
            presentSaveFailure("宿主未连接")
            return false
        }
        // 2026-10-30: check the disk first; someone (often an Agent) may have
        // changed the file since it was opened.
        if let base = resourceBook.draftBase(target) {
            switch await ProjectResourceBook.saveCheck(target, base: base, reader: reader) {
            case .unchanged:
                break
            case .changed:
                switch askSaveConflict(target) {
                case .overwrite:
                    break
                case .reload:
                    resourceBook.discardDraft(target)
                    loadPreview(target)
                    return false
                case .cancel:
                    return false
                }
            case .missing:
                guard askRecreate(target) else { return false }
            case let .failed(reason):
                presentSaveFailure("保存前读取失败：\(reason)")
                return false
            }
        }
        let recreated = resourceBook.isDeleted(target)
        do {
            try await reader.write(projectID: target.projectID, path: target.path, content: text)
            resourceBook.markSaved(target, text: text)
            if recreated, let project = services.taskStore.projects.first(where: { $0.id == target.projectID }) {
                await loadDirectory(FileEditText.parent(of: target.path), in: project)
            }
            return true
        } catch {
            presentSaveFailure(error.localizedDescription)
            return false
        }
    }

    private enum SaveConflictChoice { case cancel, reload, overwrite }

    private func askSaveConflict(_ target: ResourcePreviewTarget) -> SaveConflictChoice {
        let alert = NSAlert()
        alert.messageText = "文件在你打开后被改过了"
        alert.informativeText = "「\(FileEditText.name(of: target.path))」可能被 Agent 或别的程序改过。直接保存会覆盖那些改动。"
        alert.addButton(withTitle: "取消")
        alert.addButton(withTitle: "放弃我的修改，重新读取")
        let overwrite = alert.addButton(withTitle: "覆盖保存")
        overwrite.hasDestructiveAction = true
        switch alert.runModal() {
        case .alertSecondButtonReturn: return .reload
        case .alertThirdButtonReturn: return .overwrite
        default: return .cancel
        }
    }

    /// The file is gone from disk (B4-19/21); saving creates it again.
    private func askRecreate(_ target: ResourcePreviewTarget) -> Bool {
        let alert = NSAlert()
        alert.messageText = "文件已被删除"
        alert.informativeText = "「\(FileEditText.name(of: target.path))」已不在磁盘上。保存会在原位置重新创建它。"
        alert.addButton(withTitle: "取消")
        alert.addButton(withTitle: "重新创建并保存")
        return alert.runModal() == .alertSecondButtonReturn
    }

    private func presentSaveFailure(_ reason: String) {
        let alert = NSAlert()
        alert.messageText = "保存失败"
        alert.informativeText = reason
        alert.runModal()
    }

    /// The ⌘W target while a file tab is in front.
    private var closeFrontFileTab: (() -> Void)? {
        guard !usesFullWorkspace, let id = resourceProjectID else { return nil }
        let scene = resourceBook.scene(id)
        guard scene.previewActive, let target = scene.target else { return nil }
        return { closeTab(target) }
    }

    /// Reopen the project's remembered tabs once per window (Q21); a file
    /// whose parent listing no longer has it is dropped.
    private func restoreTabs(_ projectID: String) async {
        let reader = services.projectResourceReader
        await resourceBook.restoreTabs(projectID: projectID) { target in
            guard let reader else { return false }
            let parent = (target.path as NSString).deletingLastPathComponent
            let name = (target.path as NSString).lastPathComponent
            let host = ProjectResourceBook.hostRequest(projectID: projectID, path: parent)
            guard let entries = try? await reader.directory(projectID: host.projectID, path: host.path) else { return false }
            return entries.contains { $0.name == name }
        }
    }

    private var resourceInspector: some View {
        ZStack {
            // Keep native List identities per window × project, including
            // their scroll/focus state, when another project is in front.
            ForEach(visitedResourceProjects.union(resourceProjectID.map { [$0] } ?? []).sorted(), id: \.self) { id in
                if let project = services.taskStore.projects.first(where: { $0.id == id }) {
                    ProjectResourceInspector(
                        book: resourceBook, projectID: id, projectName: project.name,
                        onOpen: openPreview,
                        onLoadDirectory: { path in Task { await loadDirectory(path, in: project) } },
                        onRefresh: { Task { await refreshResources(project) } },
                        onEdit: { edit in await applyFileEdit(edit, in: project) },
                        localRoot: FileManager.default.fileExists(atPath: project.path) ? project.path : nil
                    )
                    .opacity(resourceProjectID == id ? 1 : 0)
                    .allowsHitTesting(resourceProjectID == id)
                    .accessibilityHidden(resourceProjectID != id)
                }
            }
            if resourceProject == nil {
                PaneEmptyState(systemImage: "folder.badge.questionmark",
                               title: resourceProjectID == nil ? "未选择项目" : "原项目不可用",
                               hint: "资源读取需要明确的项目范围，不自动选择首项目。")
            }
        }
    }
    private struct ResourceLoadKey: Equatable {
        let projectID: String?
        let projectPath: String?
        let visible: Bool
        let configurationEpoch: UUID
    }
    private var resourceLoadKey: ResourceLoadKey {
        ResourceLoadKey(
            projectID: resourceProjectID, projectPath: resourceProject?.path,
            // Resizing an already-visible inspector must not cancel reads.
            visible: showsAuxiliary || showsAuxiliaryOverlay,
            configurationEpoch: services.configurationEpoch
        )
    }
    private func loadCurrentResources() async {
        guard showsAuxiliary || showsAuxiliaryOverlay, let project = resourceProject else { return }
        if (resourceBook.scene(project.id).directoryStates[""] ?? .notLoaded).needsAutomaticLoad {
            await loadDirectory("", in: project)
        }
    }
    private func refreshResources(_ project: TaskStore.ProjectEntry) async {
        // Refresh every already-expanded directory; never scan the tree.
        for path in resourceBook.scene(project.id).expandedPaths.sorted() {
            await loadDirectory(path, in: project)
        }
    }
    /// One level of the tree; the root also lists the project's linked folders.
    private func loadDirectory(_ path: String, in project: TaskStore.ProjectEntry) async {
        await resourceBook.loadDirectory(projectID: project.id, path: path, reader: services.projectResourceReader,
                                         linked: services.linkedFolderBook.folders(of: project.id))
    }
    private var linkedFolderPaths: [String] {
        resourceProjectID.map { services.linkedFolderBook.folders(of: $0).map(\.path) } ?? []
    }
    /// A tree write (2026-10-30): apply it, re-read the folder, and let open
    /// tabs follow a rename or close on a move to the Trash.
    private func applyFileEdit(_ edit: FileEdit, in project: TaskStore.ProjectEntry) async -> String? {
        if case let .rename(path, newName) = edit,
           let blocked = resourceBook.prepareRename(projectID: project.id, path: path, newName: newName) {
            return "重命名失败：\(blocked)"
        }
        if let error = await services.applyFileEdit(projectID: project.id, edit: edit) { return error }
        await loadDirectory(edit.parent, in: project)
        if let front = resourceBook.followEdit(projectID: project.id, edit: edit) { loadPreview(front) }
        return nil
    }
    private func openPreview(_ target: ResourcePreviewTarget) {
        // Synchronous local guard before hiding any task/IME surface.
        taskInputGate.leave()
        services.suspendTerminalInput(presentationOwner: terminalPresentationOwner)
        resourceBook.select(target)
        loadPreview(target)
    }
    /// A file opened from a full page (a Wiki source, a canvas card) shows on
    /// its project's task surface: full pages hide the central preview.
    private func openProjectFile(_ projectID: String, path: String) {
        openingProjectFile = true
        selection = projectID
        openPreview(.init(projectID: projectID, path: path, kind: .file))
    }
    /// 2026-12-10 (user): a file or page clicked in a session opens here —
    /// a file of the project (or one of its linked folders) in its file
    /// tab, a page in a web tab. False hands it back: a file outside the
    /// project opens in its own app, a page with no project in the browser.
    private func openMessageLink(_ target: MessageLink.Target) -> Bool {
        guard let id = resourceProjectID, let project = resourceProject else { return false }
        switch target {
        case let .web(url):
            openPreview(.init(projectID: id, path: url.absoluteString, kind: .web))
            return true
        case let .file(path):
            let linked = services.linkedFolderBook.folders(of: id).map(\.path)
            guard let tree = MessageLink.treePath(path, projectPath: project.path, linked: linked) else { return false }
            openPreview(.init(projectID: id, path: tree, kind: .file))
            return true
        }
    }

    private func loadPreview(_ target: ResourcePreviewTarget) {
        guard let project = services.taskStore.projects.first(where: { $0.id == target.projectID }) else { return }
        Task {
            await resourceBook.loadPreview(target, projectPath: project.path, reader: services.projectResourceReader)
        }
    }

    private func openNewSession() {
        selection = SessionNavigation.newDraftSelection(from: selection, items: services.sidebarItems)
    }

    /// The project's 默认 Harness when it names one of the four.
    private func projectHarness(_ projectID: String?) -> String? {
        guard let projectID,
              let harness = services.projectStore.projects.first(where: { $0.id == projectID })?.defaultAgent,
              NativeHarnessPicker.harnesses.contains(where: { $0.id == harness }) else { return nil }
        return harness
    }

    private func composer(_ scope: SessionDraftScope) -> some View {
        NewSessionPageScope(store: drafts, scope: scope) { draft, value in
            newSessionPage(scope, draft: draft, value: value)
        }
    }

    private func newSessionPage(_ scope: SessionDraftScope, draft: Binding<NewSessionDraft>,
                                value: NewSessionDraft) -> some View {
        let project = services.taskStore.projects.first { $0.id == scope.projectID }
        // 2026-10-28: no project chosen yet still offers every harness — the
        // first local project's catalog stands in (the configurations are the
        // user's, not the project's); submitting still asks for a project.
        let catalogProjectID = scope.projectID
            ?? services.taskStore.projects.first { !$0.path.hasPrefix("ssh://") }?.id
        let configurations = services.sessionConfigurations(projectID: catalogProjectID)
        let reasons = sessionBlockingReasons(value, scope: scope)
        return NewSessionHome(
            draft: draft,
            projectID: project?.id,
            projects: services.taskStore.projects,
            configurations: configurations,
            blockingReasons: reasons,
            onOpenProjectDraft: { selection = SessionNavigation.draft(projectID: $0) },
            onSubmit: { submit(scope) },
            onCheckSubmission: { checkSubmission(scope) },
            branches: scope.projectID.flatMap { services.branchLists[$0] },
            onSwitchBranch: { branch in
                guard let projectID = scope.projectID else { return }
                Task { await services.switchBranch(projectID: projectID, to: branch) }
            },
            // S5: the project's 默认 Harness, else the global default.
            preferredHarness: projectHarness(scope.projectID) ?? defaultHarness,
            capabilities: services.capabilityTables(projectID: scope.projectID),
            expiredLogins: services.expiredLogins,
            discussionTargets: configurations.filter { $0.blockedReasons.isEmpty }.map {
                RerunTarget(id: $0.id, title: $0.title, agent: $0.agent, models: $0.options.models,
                            harness: $0.harness)
            },
            onStartDiscussion: { start in await startDiscussion(scope, start) },
            discussionPrefill: discussionPrefill,
            onPrefillTaken: { discussionPrefill = nil }
        )
        .task(id: [catalogProjectID ?? "", services.configurationEpoch.uuidString,
                   services.agentCatalogEpoch.uuidString]) {
            if let catalogProjectID { await services.loadSessionConfigurations(projectID: catalogProjectID) }
            if let projectID = scope.projectID { await services.loadBranches(projectID: projectID) }
        }
    }

    private func sessionBlockingReasons(_ value: NewSessionDraft, scope: SessionDraftScope) -> [String] {
        var reasons = value.blockingReasons(
            scope: scope, configurations: services.sessionConfigurations(projectID: scope.projectID),
            projectExists: services.taskStore.projects.contains { $0.id == scope.projectID }
        )
        if let projectID = scope.projectID {
            switch services.configurationReadStates[projectID] ?? .notLoaded {
            case .loaded: break
            case .notLoaded: reasons.append("配置目录尚未读取，当前不能发送。")
            case .loading: reasons.append("正在读取配置目录，当前不能发送。")
            case .unavailable: reasons.append("宿主配置目录不可用，当前不能发送。")
            case let .failed(reason): reasons.append("配置目录读取失败，保留的选择仅供参考：\(reason)")
            }
        }
        return reasons
    }

    private func submit(_ scope: SessionDraftScope) {
        // `/记住 …` is kept in the project's memory, never sent to a model.
        if let value = draftBook[scope], let body = MemoryText.rememberCommand(value.task.prompt) {
            Task { @MainActor in
                do {
                    _ = try await services.rememberFromNewSession(projectID: scope.projectID, text: body)
                    draftBook.edit(scope) { $0.task.prompt = "" }
                    submissionCheck = "已记住：\(body)\n没有开始会话，也没有调用模型。"
                } catch {
                    submissionCheck = "没有记住：\(AgentConfigStore.describe(error))"
                }
            }
            return
        }
        guard let projectID = scope.projectID,
              let value = draftBook[scope],
              sessionBlockingReasons(value, scope: scope).isEmpty,
              let submitted = draftBook.begin(scope) else { return }
        Task { @MainActor in
            do {
                let receipt = try await services.submitSession(submitted, projectID: projectID)
                if receipt.state == "accepted", let returnedID = receipt.taskId {
                    if draftBook.acknowledge(scope, submissionID: submitted.submissionID),
                       SessionNavigation.draftScope(selection) == scope {
                        selection = SessionNavigation.task(returnedID)
                    }
                } else {
                    draftBook.fail(scope, submissionID: submitted.submissionID,
                                   reason: receipt.reasons.joined(separator: "\n"),
                                   acceptanceUnknown: receipt.state != "rejected_before_side_effect")
                }
            } catch {
                // Only a verified pre-execution receipt proves refusal.
                // RPC errors, malformed replies and disconnects remain unknown.
                draftBook.fail(scope, submissionID: submitted.submissionID,
                               reason: String(describing: error),
                               acceptanceUnknown: !(error is AppServices.ProjectError))
            }
        }
    }

    private func checkSubmission(_ scope: SessionDraftScope) {
        guard let value = draftBook[scope], let projectID = scope.projectID else { return }
        Task { @MainActor in
            do {
                if let receipt = try await services.inspectSubmission(value, projectID: projectID) {
                    if receipt.state == "accepted", let taskID = receipt.taskId {
                        let cleared = draftBook.reconcileAccepted(scope, submissionID: value.submissionID)
                        if cleared && SessionNavigation.draftScope(selection) == scope {
                            selection = SessionNavigation.task(taskID)
                        }
                        submissionCheck = "已核对原交办的配置、指纹和逐项消费回执，任务：\(taskID)。"
                    } else if receipt.state == "rejected_before_side_effect" {
                        let reason = receipt.reasons.joined(separator: "\n")
                        draftBook.reconcileRejected(scope, submissionID: value.submissionID, reason: reason)
                        submissionCheck = "宿主明确拒绝且未执行。草稿已保留，修改后可重新发送：\(reason)"
                    } else {
                        submissionCheck = "原交办结果仍为待定或未知；保留草稿及身份，不重发。"
                    }
                } else {
                    submissionCheck = "本次查询没有找到原任务；这不能证明原交办未接收，仍不重发。"
                }
            } catch {
                submissionCheck = "核对失败，原草稿及提交身份保留：\(error)"
            }
        }
    }

    private var taskContent: some View {
        ZStack {
            VStack(spacing: 0) {
                if let task = selectedTask, activeSection == .tasks, draftScope == nil,
                   SessionNavigation.taskID(selection) != nil {
                    TaskDetailHeader(
                        task: task,
                        onCancel: { Task { await services.cancelTask(taskId: task.id) } },
                        onDelete: { services.sessionAction(SessionNavigation.task(task.id), .remove) },
                        onStar: { services.toggleStar(taskId: task.id) },
                        onArchive: { services.toggleArchived(taskId: task.id) }
                    )
                }
                ZStack {
                    ForEach(visitedTaskIDs.sorted(), id: \.self) { taskID in
                        if let task = services.taskStore.tasks.first(where: { $0.id == taskID }) {
                            taskBody(task)
                                .opacity(selectedTaskID == taskID && taskSurfaceVisible ? 1 : 0)
                                .allowsHitTesting(selectedTaskID == taskID && taskSurfaceVisible)
                                .disabled(selectedTaskID != taskID || !taskSurfaceVisible)
                                .accessibilityHidden(selectedTaskID != taskID || !taskSurfaceVisible)
                        }
                    }
                    if selectedTask == nil {
                        PaneEmptyState(
                            systemImage: "sidebar.left", title: selectedTaskID == nil ? "未选择任务" : "原任务不可用",
                            hint: "在项目树或全部任务中选择明确目标，或新建会话"
                        )
                        .accessibilityIdentifier("tasks.empty-detail")
                    }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .opacity(SessionNavigation.taskID(selection) != nil ? 1 : 0)
            .allowsHitTesting(SessionNavigation.taskID(selection) != nil)
            .accessibilityHidden(SessionNavigation.taskID(selection) == nil)
            if let project = homeProject {
                projectHome(project)
            } else if SessionNavigation.taskID(selection) == nil {
                workBoard()
                    .task {
                        for project in services.projectStore.projects {
                            await services.loadSessionConfigurations(projectID: project.id)
                        }
                    }
            }
        }
        .accessibilityIdentifier("tasks.workspace")
    }

    /// 项目首页 (2026-12-22): the project whose own row is selected.
    private var homeProject: ProjectStore.ProjectEntry? {
        guard let id = SessionNavigation.projectID(selection) else { return nil }
        return services.projectStore.projects.first { $0.id == id }
    }

    private func projectHome(_ project: ProjectStore.ProjectEntry) -> some View {
        ProjectHomePage(
            facts: ProjectHomeFacts(
                id: project.id, name: project.name ?? URL(fileURLWithPath: project.path).lastPathComponent,
                path: project.path, color: project.color, goal: project.goal,
                remote: SidebarPreferences.remoteLabel(project.path)),
            revision: homeRevision(project.id), actions: services,
            sessionTitle: { id in services.taskStore.tasks.first { $0.id == id }?.title },
            onNewSession: { selection = SessionNavigation.draft(projectID: project.id) },
            onOpenSession: { selection = SessionNavigation.task($0) }
        ) {
            workBoard(embed: .init(projectID: project.id) { lane in
                workLane = lane
                selection = SessionNavigation.allTasks
            })
        }
        .id(project.id)
        .task(id: project.id) { await services.loadSessionConfigurations(projectID: project.id) }
    }

    /// Moves when a session of the project starts, stops or ends a turn, and
    /// when the host comes back: the deliverables are read again.
    private func homeRevision(_ projectID: String) -> Int {
        var hasher = Hasher()
        hasher.combine(services.phaseSnapshot == .ready)
        for task in services.taskStore.tasks where task.projectID == projectID {
            hasher.combine(task.id)
            hasher.combine(task.status)
            hasher.combine(task.updatedAtMs)
        }
        return hasher.finalize()
    }

    private func workBoard(embed: WorkBoardView.Embed? = nil) -> some View {
        WorkBoardView(
            tasks: services.taskStore.tasks.filter {
                embed != nil || scopedProjectID == nil || $0.projectID == scopedProjectID
            },
            attention: AttentionQueue.items(services.taskStore.tasks, checkFailures: services.checkFailures,
                                            reviews: services.reviewNeeds,
                                            delegations: services.delegationNeeds,
                                            boards: services.boardNeeds,
                                            memories: services.memoryNeeds,
                                            skills: services.skillNeeds,
                                            deliveries: services.deliveryNeeds,
                                            retries: services.retryNeeds,
                                            nowMs: UInt64(Date().timeIntervalSince1970 * 1000)),
            dreams: services.dreamNeeds,
            wiki: services.wikiBacklog,
            todoStore: services.todoStore,
            projects: services.projectStore.projects.map { project in
                TaskBoardProject(id: project.id,
                                 name: project.name ?? URL(fileURLWithPath: project.path).lastPathComponent,
                                 color: project.color, group: project.group,
                                 remote: project.path.hasPrefix("ssh://"))
            },
            agents: services.agentChoices(projectID: ""),
            filterText: $taskFilterText,
            lane: $workLane,
            selectedTaskID: Binding(
                get: { selectedTaskID },
                set: { id in
                    selectedTaskID = id
                    if let id { selection = SessionNavigation.task(id) }
                }
            ),
            calls: WorkBoardCalls(
                openDraft: { openNewSession() },
                cancelTask: { id in Task { await services.cancelTask(taskId: id) } },
                starTask: { id in
                    let starred = services.taskStore.tasks.first { $0.id == id }?.starred ?? false
                    services.sessionAction(SessionNavigation.task(id), starred ? .unpin : .pin)
                },
                archiveTask: { services.toggleArchived(taskId: $0) },
                openAttention: { item in
                    switch item.reason {
                    case .memoryNeedsYou: services.openMemory(projectID: item.task.projectID)
                    case .skillProposalNeedsYou:
                        services.openMemory(projectID: item.task.projectID, tab: .skills)
                    default: return false
                    }
                    return true
                },
                openDreams: { dream in
                    services.openMemory(projectID: dream.projectID,
                                        tab: MemoryTab.allCases.first { $0.kind == dream.kind })
                },
                openWiki: { services.openWiki(projectID: $0) },
                continueTask: { id in await services.continueAfterRestart(taskID: id) },
                presetTitle: { services.presetTitle($0) },
                // 2026-11-17: 交办 picks a configuration that can start, and a model.
                targets: { projectID in
                    services.sessionConfigurations(projectID: projectID)
                        .filter { $0.blockedReasons.isEmpty }
                        .map { RerunTarget(id: $0.id, title: $0.title, agent: $0.agent,
                                           models: $0.options.models, harness: $0.harness) }
                },
                loadTargets: { await services.loadSessionConfigurations(projectID: $0) }
            ),
            embed: embed
        )
    }

    @ViewBuilder
    private var sectionContent: some View {
        switch activeSection {
        case .tasks, .attention, .todos, .schedule, .canvas, .agentConfigs, .connections, .memory, .wiki:
            EmptyView() // Mounted directly by centralContent.
        case .infrastructure:
            HSplitView {
                DockerPanel(store: services.infrastructureStore)
                    .frame(minWidth: 260, maxWidth: 400, maxHeight: .infinity)
                VStack(spacing: 8) {
                    PortInspector(store: services.infrastructureStore)
                    CondaEnvironmentPicker(store: services.infrastructureStore)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        case .database:
            HSplitView {
                DatabaseSidebar(store: services.databaseStore)
                    .frame(minWidth: 220, maxWidth: 340, maxHeight: .infinity)
                VStack(spacing: 0) {
                    SQLQueryEditor(sql: $sqlDraft)
                    ResultGrid(store: services.databaseStore)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
        case .notebook:
            HSplitView {
                NotebookSidebar(store: services.notebookStore)
                    .frame(minWidth: 220, maxWidth: 340, maxHeight: .infinity)
                VStack(spacing: 8) {
                    SyncStatusPanel(store: services.syncStore)
                    RAGSearchView()
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        case .extensions:
            ExtensionsPage(book: services.extensionsBook, packs: services.packBook, skills: services.skillCatalogBook,
                           projects: services.taskStore.projects.map { (id: $0.id, name: $0.name) },
                           localProjects: services.taskStore.projects.filter { !$0.path.hasPrefix("ssh://") }
                               .map { (id: $0.id, name: $0.name, path: $0.path) })
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .remote:
            ScrollView {
                RemoteAccessSettingsView(store: services.remoteStore)
                    .padding(24)
                    .frame(maxWidth: 680, alignment: .leading)
                    .frame(maxWidth: .infinity, alignment: .center)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .operations:
            HSplitView {
                UsageDashboard(store: services.maintenanceStore)
                    .frame(minWidth: 320, maxWidth: 480, maxHeight: .infinity)
                VStack(spacing: 8) {
                    DiagnosticsView(store: services.maintenanceStore)
                    NotificationCenterView(store: services.maintenanceStore)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    /// Q-R4: PDF excerpts go to the composer of the live session in front.
    private var excerptTarget: PDFExcerptTarget? {
        guard let task = selectedTask, !task.isDiscussion, services.liveStructured[task.id] == true else { return nil }
        let inbox = services.composerInbox
        return PDFExcerptTarget(title: task.title) { text in inbox.post(text, to: task.id) }
    }

    private var selectedTask: TaskStore.TaskEntry? {
        selectedTaskID.flatMap { id in
            services.taskStore.tasks.first(where: { $0.id == id })
        }
    }

    /// N4: a task the host runs as a structured session gets the live page —
    /// the whole column is the conversation, no terminal (Q25). Anything else
    /// keeps the presentation below.
    @ViewBuilder
    private func taskBody(_ task: TaskStore.TaskEntry) -> some View {
        if task.isDiscussion {
            // 2026-11-12: a discussion's own record is never a session.
            DiscussionView(taskID: task.id, actions: discussionActions)
                .id("discussion.\(task.id)")
        } else if services.liveCapability {
            switch services.liveStructured[task.id] {
            case true?:
                VStack(spacing: 0) {
                    if task.restartCut, task.status == "interrupted" {
                        RestartCutBanner(outward: task.outwardBeforeCut) {
                            await services.continueAfterRestart(taskID: task.id)
                        }
                    }
                    if let retry = task.autoRetry, retry.state == "waiting" {
                        AutoRetryBanner(retry: retry) { await services.cancelAutoRetry(taskID: task.id) }
                    }
                    // C6: a turn the quota stopped can wait for the reset.
                    if task.autoRetry?.state != "waiting",
                       let last = services.liveStore(for: task.id).transcriptStats?.turns.last,
                       last.notRun?.reason == "quota" {
                        QuotaResumeSlot(taskID: task.id, turnStartedAt: last.startedAt, services: services)
                    }
                    LiveSessionView(store: services.liveStore(for: task.id), facts: services.liveFacts(for: task),
                                    focusApproval: services.approvalFocus[task.id])
                }
                    .id("live.\(task.id)")
                    // The model and effort pickers read the project's catalog.
                    .task(id: task.projectID) {
                        await services.loadSessionConfigurations(projectID: task.projectID)
                        // 目检 1209a V4 b: the info card's 分支 row for a session in the project folder.
                        if task.worktreePath == nil { await services.loadBranches(projectID: task.projectID) }
                    }
            case false?:
                legacyTaskBody(task)
            case nil:
                ProgressView()
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .task(id: task.id) { await services.resolveLive(taskID: task.id) }
            }
        } else {
            legacyTaskBody(task)
        }
    }

    /// 2026-11-12: what the discussion page asks of the host.
    private var discussionActions: DiscussionActions {
        DiscussionActions(
            load: { id in try await services.sessionsClient?.discussion(taskId: id) },
            act: { id, action in
                let discussion = try await services.sessionsClient?.discussionAction(taskId: id, action: action)
                await services.refreshWorkspace()
                return discussion
            },
            open: { id in selection = SessionNavigation.task(id) },
            newSession: { projectID, text in
                let draft = SessionNavigation.draft(projectID: projectID)
                if let scope = SessionNavigation.draftScope(draft) {
                    draftBook.open(scope)
                    draftBook.edit(scope) { $0.task.prompt = text }
                }
                selection = draft
            },
            changed: { await services.refreshWorkspace() },
            discuss: { projectID, topic, members, moderator, format in
                let draft = SessionNavigation.draft(projectID: projectID)
                if let scope = SessionNavigation.draftScope(draft) {
                    draftBook.open(scope)
                    draftBook.edit(scope) { $0.task.prompt = topic }
                }
                discussionPrefill = DiscussionPrefill(members: members, moderator: moderator, format: format)
                selection = draft
            },
            say: { id, text, mentions in
                let discussion = try await services.sessionsClient?.sayInDiscussion(
                    taskId: id, text: text, mentions: mentions)
                await services.refreshWorkspace()
                return discussion
            }
        )
    }

    /// 2026-11-12: start a discussion from the new-session page; an error or nil.
    private func startDiscussion(_ scope: SessionDraftScope, _ start: LiveDiscussionStart) async -> String? {
        guard let projectID = scope.projectID else { return "先选一个项目" }
        guard let client = services.sessionsClient else { return "宿主没有连接" }
        do {
            guard let discussion = try await client.startDiscussion(projectId: projectID, start: start)
            else { return "宿主没有返回讨论" }
            draftBook.edit(scope) { $0.task.prompt = "" }
            await services.refreshWorkspace()
            selection = SessionNavigation.task(discussion.id)
            return nil
        } catch {
            return AgentConfigStore.describe(error)
        }
    }

    @ViewBuilder
    private func legacyTaskBody(_ task: TaskStore.TaskEntry) -> some View {
        let linked = services.linkedFolderBook.folders(of: task.projectID).filter(\.exists).count
        VStack(spacing: 0) {
        if let hint = LinkedFolderReach.hint(count: linked, agent: task.agent) {
            // Q3-a (2026-10-29): DeepSeek Harness takes no extra directories.
            Label(hint, systemImage: "info.circle")
                .font(.system(size: AeroricType.caption))
                .foregroundStyle(AeroricColor.warning)
                .padding(.horizontal, AeroricSpace.l)
                .padding(.vertical, AeroricSpace.xs)
                .background(AeroricColor.warning.opacity(0.14), in: Capsule(style: .continuous))
                .padding(.top, AeroricSpace.s)
                .accessibilityIdentifier("session.linked-folders.hint")
        }
        legacyTaskBodyContent(task)
        }
    }

    @ViewBuilder
    private func legacyTaskBodyContent(_ task: TaskStore.TaskEntry) -> some View {
        // ADR-043: no terminal/native mode switch. A task the host does not run
        // structurally is DSH (conversation over its own PTY) or an unmigrated
        // custom wrapper (terminal only).
        if services.structuredCapabilitiesVerified(task) {
            // Q15-b: conversation on top, the Agent's own PTY docked below.
            ConversationTerminalSplit(
                terminalExpanded: $terminalExpanded,
                terminalFraction: $terminalFraction,
                terminalTitle: "终端 · \(task.agent ?? "Agent")"
            ) {
                SessionRouteView(task: task, actions: HostSessionRouteActions(services: services),
                                 canSend: taskInputGate.permits(task.id))
            } terminal: {
                terminalSurface(task)
            }
        } else {
            // Q26-a: no structured history → terminal full height, labelled.
            VStack(spacing: 0) {
                Label("此会话仅终端可读：宿主未提供结构化历史", systemImage: "terminal")
                    .font(Font.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16)
                    .padding(.vertical, 6)
                    .background(AeroricColor.layer1)
                    .overlay(alignment: .bottom) { Rectangle().fill(AeroricColor.separator2).frame(height: 1) }
                    .accessibilityIdentifier("tasks.requires-advanced")
                terminalSurface(task)
            }
        }
    }

    /// The real terminal renderer for `task`, or a pending note. Bytes are
    /// the Agent's PTY output only; this view never synthesises a TUI.
    @ViewBuilder
    private func terminalSurface(_ task: TaskStore.TaskEntry) -> some View {
        if services.terminalPresentationOwner == terminalPresentationOwner,
           services.terminalCoordinator?.taskID == task.id, let coordinator = services.terminalCoordinator {
            VStack(alignment: .leading, spacing: 0) {
                if !coordinator.holdsLease {
                    Text("只读返回：本地输入已释放；不会自动接管。宿主权威输入票据仍待接入。")
                        .font(Font.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textSecondary).padding(8)
                }
                NativeTerminalView(coordinator: coordinator)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .accessibilityIdentifier("tasks.terminal")
        } else {
            Text("终端未挂载（等待会话句柄）")
                .font(Font.system(size: AeroricType.caption))
                .foregroundStyle(AeroricColor.textTertiary)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .accessibilityIdentifier("tasks.terminal-pending")
        }
    }
}

/// P5-04 会话面的宿主接线（M2）：历史走 session.history（v1 SessionPage，
/// taskId 寻址），发送走 task.input，审批走 approval.respond，停止走
/// task.cancel（D3）。视图只拿这个协议，不持有连接（INV-02）。
@MainActor
struct HostSessionRouteActions: SessionRouteActions {
    let services: AppServices

    func loadHistory(taskID: String) async throws -> [AeroricUI.SessionMessage] {
        try await loadPage(taskID: taskID).messages
    }

    func loadPage(taskID: String) async throws -> (messages: [AeroricUI.SessionMessage], stats: SessionTranscriptStats?) {
        guard let sessions = services.sessionsClient else { throw AppServices.ProjectError.notConnected }
        let page = try await sessions.fullHistory(taskId: taskID)
        return (page.messages.map(SessionBlockMapping.message), page.stats)
    }

    func history(taskID: String, pages: Int) async throws -> LiveHistory {
        guard let sessions = services.sessionsClient else { throw AppServices.ProjectError.notConnected }
        let page = try await sessions.fullHistory(taskId: taskID, maxPages: pages)
        return LiveHistory(messages: page.messages.map(SessionBlockMapping.message), stats: page.stats,
                           hasEarlier: page.hasMore && page.nextCursor != nil, unreadable: page.unreadable)
    }

    func send(taskID: String, text: String) async throws {
        try await services.sendDshPrompt(sessionTaskId: taskID, text: text)
    }

    func stop(taskID: String) async {
        await services.cancelTask(taskId: taskID)
    }

    func respond(eventID: String, outcome: PendingRequestStore.Outcome) async throws {
        let payload = Self.jsonObject(PendingRequestStore.outcomePayload(outcome))
        try await services.respondDshOutcome(eventId: eventID, outcome: payload)
    }

    /// session.export；输出路径由宿主校验。
    func export(taskID: String) async throws {
        guard let out = services.chooseSessionExportPath(taskID: taskID) else { return }
        try await services.exportDshSession(taskId: taskID, out: out)
        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: out)])
    }

    /// JSONSerialization 形状 → JSONValue。Bool 先于 NSNumber 判断（Bool 桥接成
    /// NSNumber），数组逐项转换（问题回答是数组）。
    static func jsonObject(_ object: [String: Any]) -> [String: JSONValue] {
        object.mapValues(jsonValue)
    }

    static func jsonValue(_ value: Any) -> JSONValue {
        switch value {
        case let text as String: .string(text)
        case let number as NSNumber where CFGetTypeID(number) == CFBooleanGetTypeID(): .bool(number.boolValue)
        case let number as NSNumber: .number(number.stringValue)
        case let dict as [String: Any]: .object(jsonObject(dict))
        case let array as [Any]: .array(array.map(jsonValue))
        default: .null
        }
    }
}

/// The auxiliary panel's card (2026-11-05, user request): the sidebar's
/// deeper ground, the leading corners rounded against the canvas.
private struct AuxiliaryCard: ViewModifier {
    private var shape: UnevenRoundedRectangle {
        UnevenRoundedRectangle(topLeadingRadius: AeroricRadius.m, bottomLeadingRadius: AeroricRadius.m,
                               style: .continuous)
    }

    func body(content: Content) -> some View {
        content
            .background(AeroricColor.sidebar)
            .clipShape(shape)
            .overlay { shape.strokeBorder(AeroricColor.separator1, lineWidth: 1) }
    }
}

/// C6: asks the host whether 额度恢复后自动继续 can be turned on for this
/// turn (the reset must be known), and offers it when it can.
private struct QuotaResumeSlot: View {
    let taskID: String
    let turnStartedAt: UInt64
    let services: AppServices
    @State private var offer: SessionsClient.AutoRetryOffer?

    var body: some View {
        Group {
            if let offer, offer.available {
                QuotaResumeOffer(dueMs: offer.dueMs) { await services.armAutoRetry(taskID: taskID) }
            }
        }
        .task(id: "\(taskID)|\(turnStartedAt)") {
            offer = await services.autoRetryOffer(taskID: taskID)
        }
    }
}

