import SwiftUI
import os

/// Root shell: TitleBar (top safe area) + Sidebar + Detail, with StatusBar
/// hung via `safeAreaInset(.bottom)` (the primuse lesson: a plain VStack
/// row would cut the material off behind floating chrome). Layout policy
/// sidebar initial 320pt, range 180–360pt; main window
/// minimum 1000×640pt. Secondary surfaces compress first via the sidebar
/// visibility toggle and the width drag handle.
public struct WorkspaceRootView<State: WorkspaceStateProviding>: View {
    let state: State
    /// App-side execution for palette rows (P4-04 Action 4): the shell stays
    /// dumb — it dismisses and forwards; the app decides what a command id
    /// does. Ids outside the registered set are ignored by the router.
    let onCommand: (PaletteCommand) -> Void
    /// P5-03 接线：ready 态正文（透传给 WorkspaceDetail；shell 不解析）。
    ///
    /// It receives the window's sidebar selection as a **binding**, not a
    /// value: the navigation spine is the shell's, so the app maps a row id
    /// onto its own surface and renders it — the shell never learns what a
    /// row means (INV-02 归属不变). A value would force the app to mirror
    /// the selection into its own state and keep the two in sync.
    let readyContent: ((Binding<String?>) -> AnyView)?
    let initialSelection: String?

    // Per-window state: WindowGroup copies the content view per window, so
    // each window owns its sidebar selection and palette presentation; the
    // focused window's bindings are exposed to AppCommands via
    // `focusedSceneValue` (below).
    //
    // The App injects the initial destination. Data arrival never chooses
    // a first project or replaces an explicit user target.
    @State private var selection: String?
    @State private var navigationEpoch: UInt64 = 0
    @State private var palettePresented = false

    @SceneStorage("workspace.preferred-sidebar-width") private var sidebarWidth: Double = 240
    /// 1123: the width while the divider is dragged; saved when it is let go.
    @State private var draggedSidebarWidth: Double?
    @SceneStorage("workspace.inspector-visible") private var inspectorVisible = false
    /// Dragged auxiliary-panel width; 0 = first opening (0.45 of the window).
    @SceneStorage("workspace.inspector-width") private var inspectorWidth: Double = 0
    @SceneStorage("workspace.expanded-projects") private var expandedProjectJSON = ""
    @AppStorage(LegacySurfacePreview.storageKey) private var legacyPreviewStored = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// Collapsed = the 56pt icon rail, never a hidden column.
    ///
    /// This replaced a `sidebarVisible` flag that was written once and never
    /// toggled: the sidebar was always shown, so its `.transition` and
    /// `.animation` were dead code and the window had no way to give the
    /// content more room. The reference clients all treat collapsing as a
    /// **rail** rather than a hide (`opencode` `w-16`; `deepseek-harness`
    /// `SIDEBAR_COLLAPSED = 56`; `ZCode` `WorkspaceSidebarCollapsedRail`),
    /// because hiding the column loses the navigation entirely.
    @State private var sidebarCollapsed = false
    /// F3: below `inspectorAutoCollapseWidth` the inspector toggle opens an
    /// overlay instead of a column. Never stored; widening the window
    /// closes it and the stored column toggle takes over again.
    @State private var inspectorOverlay = false
    @State private var inspectorNarrow = false
    /// 2026-12-08: the new-session page starts without the right sidebar,
    /// whatever the sessions use; opening it there lasts until you leave.
    /// 2026-12-22: 项目首页 too — the panel is about one session.
    @State private var draftInspector = false
    private var ownInspectorPage: String? {
        SessionNavigation.draftScope(selection) != nil ? selection : SessionNavigation.projectID(selection)
    }
    private var onOwnPage: Bool { ownInspectorPage != nil }
    private var inspectorShown: Bool { onOwnPage ? draftInspector : inspectorVisible }
    /// The current page's title, reported through `WindowTitleKey`.
    @State private var windowTitle: WindowTitle?
    /// Where the sidebar toggle ends, from the window's leading edge: a
    /// narrow (rail) sidebar pushes the title past it.
    private static var toggleTrailingEdge: CGFloat { 128 }
    /// Room kept for the toolbar's trailing buttons (and a session's 置顶, 更多).
    private static var trailingToolbarWidth: CGFloat { 300 }

    /// The column toggle on a wide window, the overlay on a narrow one.
    private var inspectorToggle: Binding<Bool> {
        Binding(
            get: { inspectorNarrow ? inspectorOverlay : inspectorShown },
            set: {
                if inspectorNarrow { inspectorOverlay = $0 } else if onOwnPage { draftInspector = $0 } else { inspectorVisible = $0 }
            }
        )
    }

    public init(
        state: State,
        onCommand: @escaping (PaletteCommand) -> Void = { _ in },
        initialSelection: String? = nil,
        readyContent: ((Binding<String?>) -> AnyView)? = nil
    ) {
        self.state = state
        self.onCommand = onCommand
        self.initialSelection = initialSelection
        self.readyContent = readyContent
    }

    public var body: some View {
        GeometryReader { geometry in
            // Overhaul M1: flush columns — glass sidebar, a hairline drag
            // strip, then the opaque reading canvas (+ inspector inside it).
            let handle = NativePanelGeometry.mainShell.handleWidth
            let budget = NativePanelGeometry.mainShellBudget(
                totalWidth: max(0, geometry.size.width - handle),
                preferredSidebarWidth: draggedSidebarWidth ?? sidebarWidth,
                inspectorVisible: inspectorShown, sidebarCollapsed: sidebarCollapsed,
                preferredInspectorWidth: inspectorWidth > 0 ? inspectorWidth : nil
            )
            let railShown = sidebarCollapsed || budget.sidebarAutoCollapsed
            HStack(spacing: 0) {
                // Read in the reader's own body: a change to the rows (tasks,
                // imports, attention counts …) re-renders the sidebar only.
                SidebarItemsReader(state: state) { items in
                    ProjectSidebar(
                        selection: navigationSelection, items: items,
                        width: budget.sidebarWidth, collapsed: railShown,
                        expandedProjects: expandedProjects,
                        phase: state.phaseSnapshot, phaseText: state.phaseText,
                        onNewProjectTask: { navigationSelection.wrappedValue = SessionNavigation.draft(projectID: $0) },
                        onMoveSelection: moveSidebarSelection,
                        onOpenFolder: { onCommand(PaletteCommand(id: "project.open", title: "打开项目…")) },
                        onOpenRemote: { onCommand(PaletteCommand(id: "project.open_remote", title: "打开远程项目…")) },
                        onOpenSettings: { onCommand(PaletteCommand(id: "settings.show", title: "设置…")) },
                        onAddProject: { state.addProject(path: $0) },
                        onSessionAction: { state.sessionAction($0, $1) },
                        onProjectAction: { state.projectAction($0, $1) },
                        projectGroupNames: state.projectGroupNames,
                        agentChoices: { state.agentChoices(projectID: $0) },
                        allSessions: { state.allSessions(projectID: $0) }
                    )
                }
                Group {
                    if railShown {
                        Color.clear.overlay(alignment: .leading) { HairlineDivider(.vertical) }
                    } else {
                        SidebarResizeHandle(width: $sidebarWidth, dragged: $draggedSidebarWidth,
                                            effectiveWidth: budget.sidebarWidth)
                    }
                }
                .frame(width: handle)
                WorkspaceDetail(state: state, selection: navigationSelection, readyContent: readyContent)
                    .modifier(NoTopScrollEdge())
                    .frame(width: max(0, budget.contentWidth))
                    // 2026-11-05: with the system band gone, a canvas strip
                    // under the title keeps scrolled content out of the
                    // title bar (it never changes on hover).
                    .overlay(alignment: .topLeading) {
                        let bar = geometry.safeAreaInsets.top
                        AeroricColor.canvas
                            .frame(height: bar > 0 ? bar : 38)
                            .offset(y: -(bar > 0 ? bar : 38))
                            .allowsHitTesting(false)
                            .accessibilityHidden(true)
                    }
                    // 2026-11-02 (owner): the page title sits in the title bar
                    // over the content column, from its leading edge — not
                    // after the toggle, over the sidebar. Drawn, not a toolbar
                    // item, so it follows the column; clicks pass through.
                    .overlay(alignment: .topLeading) {
                        if let windowTitle {
                            let bar = geometry.safeAreaInsets.top
                            WindowTitleView(title: windowTitle)
                                .padding(.leading, max(AeroricSpace.xl,
                                                       Self.toggleTrailingEdge - budget.sidebarWidth - handle))
                                .frame(width: max(0, budget.contentWidth - Self.trailingToolbarWidth), alignment: .leading)
                                .frame(height: bar > 0 ? bar : 38)
                                .offset(y: -bar)
                                .allowsHitTesting(false)
                        }
                    }
            }
            .environment(\.mainShellBudget, budget)
            .environment(\.mainShellInspectorColumn,
                         MainShellInspectorColumn(width: budget.inspectorWidth, totalWidth: budget.totalWidth))
            .environment(\.mainShellNavigationEpoch, navigationEpoch)
            .environment(\.mainShellInspectorWidth, $inspectorWidth)
            .onChange(of: ownInspectorPage) { _, _ in draftInspector = false; inspectorOverlay = false }
            .environment(\.mainShellInspectorOverlay, inspectorNarrow ? $inspectorOverlay : nil)
            .onChange(of: geometry.size.width < NativePanelGeometry.mainShell.inspectorAutoCollapseWidth,
                      initial: true) { _, narrow in
                inspectorNarrow = narrow
                if !narrow { inspectorOverlay = false }
            }
        }
        // 2026-10-27 (user review): toolbar buttons are bare icons, each on
        // its own with no shared glass capsule behind it.
        .toolbar {
            ToolbarItem(placement: .navigation) {
                NativeIconButton(systemImage: "sidebar.left", label: "切换侧栏",
                                 identifier: "workspace.toggle-sidebar") { sidebarCollapsed.toggle() }
            }
            .bareToolbarItem()
            ToolbarItem(placement: .primaryAction) {
                SidebarItemsReader(state: state) { moreToolsMenu($0) }
            }
            .bareToolbarItem()
            ToolbarItem(placement: .primaryAction) {
                NativeIconButton(systemImage: "sidebar.right", label: "辅助面板",
                                 identifier: "workspace.toggle-inspector",
                                 help: "辅助面板（详情 / 文件 / 改动 / Git 日志）") {
                    inspectorToggle.wrappedValue.toggle()
                }
                .foregroundStyle(inspectorToggle.wrappedValue ? AeroricColor.accent : AeroricColor.textSecondary)
                .accessibilityAddTraits(inspectorToggle.wrappedValue ? .isSelected : [])
            }
            .bareToolbarItem()
            ToolbarItem(placement: .primaryAction) {
                NativeIconButton(systemImage: "magnifyingglass", label: "搜索与命令 ⌘K",
                                 identifier: "workspace.search") { palettePresented = true }
            }
            .bareToolbarItem()
            ToolbarItem(placement: .primaryAction) {
                NativeIconButton(systemImage: "square.and.pencil", label: "新建会话 ⌘N",
                                 identifier: "workspace.new-session") { openDraft() }
            }
            .bareToolbarItem()
        }
        .onPreferenceChange(WindowTitleKey.self) { title in
            if windowTitle != title { windowTitle = title }
        }
        .background(alignment: .topLeading) { SidebarItemsReader(state: state) { selectionProbe($0) } }
        .modifier(HiddenWindowTitle())
        .modifier(NoTopScrollEdge())
        // 2026-10-27: no status bar (Ready / 运行中 / 待回应). The connection
        // state stays in the sidebar footer and the counts in the menu bar.
        .background(AeroricColor.canvas.ignoresSafeArea())
        .foregroundStyle(AeroricColor.text)
        // 2026-10-29 (owner preference): no scroll bars anywhere; every
        // ScrollView / List below inherits this.
        .scrollIndicators(.hidden)
        .environment(\.legacySurfacePreview,
                     LegacySurfacePreview.isAvailable && (legacyPreviewStored || LegacySurfacePreview.launchEnabled))
        // Arrow handling stays on the sidebar List; editors retain their
        // own cursor keys.
        .animation(AeroricMotion.animation(AeroricMotion.slow, reduceMotion: reduceMotion), value: sidebarCollapsed)
        .font(Font.system(size: AeroricType.body))
        .frame(minWidth: NativePanelGeometry.mainShell.minimumWindowWidth,
               minHeight: NativePanelGeometry.mainShell.minimumWindowHeight)
        .focusedValue(\.palettePresentation, $palettePresented)
        .focusedValue(\.workspaceSelection, navigationSelection)
        .focusedSceneValue(\.workspaceSelection, navigationSelection)
        .focusedValue(\.workspaceActivity, true)
        .focusedValue(\.sidebarCollapse, $sidebarCollapsed)
        .focusedValue(\.inspectorToggle, inspectorToggle)
        // Fill only the initial destination; never override a user target.
        .onAppear {
            if selection == nil {
                selection = initialSelection
            }
            if expandedProjectJSON.isEmpty {
                let current = state.sidebarItems.first {
                    $0.group == .projects && ($0.id == selection || $0.children?.contains { $0.id == selection } == true)
                }
                expandedProjects.wrappedValue = Set(current.map { [$0.id] } ?? [])
            }
        }
        .overlay {
            if palettePresented {
                CommandPalette(
                    isPresented: $palettePresented,
                    commands: state.paletteCommands,
                    onSelect: handleCommand
                )
                .zIndex(1)
            }
        }
    }

    private func handleCommand(_ command: PaletteCommand) {
        if command.id == "task.new" { openDraft() }
        // Section jumps are window-local navigation, like the sidebar rows.
        else if command.id.hasPrefix("section.") { navigationSelection.wrappedValue = command.id }
        else { onCommand(command) }
    }

    /// The current item's title, read by the launch tests through
    /// `detail.selection`. The visible crumb was removed (2026-10-26 UI
    /// review); this zero-size element keeps the accessibility contract.
    private func selectionProbe(_ items: [SidebarItem]) -> some View {
        let title = SidebarOrdering.item(id: selection, in: items)?.title ?? "Aeroric"
        return Color.clear
            .frame(width: 1, height: 1)
            .accessibilityElement()
            .accessibilityLabel(title)
            .accessibilityValue(title)
            .accessibilityIdentifier("detail.selection")
    }

    /// The 11 tool and system surfaces (Git, 数据库, IDE …): one toolbar menu
    /// and ⌘K, never permanent sidebar rows.
    private func moreToolsMenu(_ items: [SidebarItem]) -> some View {
        let tools = items.filter { $0.group == .tools || $0.group == .system }
        return Menu {
            ForEach([SidebarGroup.tools, .system], id: \.self) { group in
                let rows = tools.filter { $0.group == group }
                if !rows.isEmpty {
                    Section(group == .tools ? "工具" : "系统") {
                        ForEach(rows) { item in
                            Button {
                                navigationSelection.wrappedValue = item.id
                            } label: {
                                Label(item.title, systemImage: item.systemImage ?? "wrench.and.screwdriver")
                            }
                        }
                    }
                }
            }
        } label: {
            Image(systemName: "square.grid.2x2")
                .foregroundStyle(AeroricColor.textSecondary)
                .frame(width: NativePanelGeometry.iconButtonSize, height: NativePanelGeometry.iconButtonSize)
                .contentShape(Rectangle())
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("工具与服务（也可用 ⌘K）")
        .accessibilityLabel("工具与服务")
        .accessibilityIdentifier("workspace.more-tools")
    }

    private var navigationSelection: Binding<String?> {
        Binding(get: { selection }, set: {
            selection = $0
            navigationEpoch &+= 1 // Reselecting the current task also leaves preview.
        })
    }

    private var expandedProjects: Binding<Set<String>> {
        Binding(
            get: {
                guard let data = expandedProjectJSON.data(using: .utf8),
                      let ids = try? JSONDecoder().decode([String].self, from: data) else { return [] }
                return Set(ids)
            },
            set: { ids in
                if let data = try? JSONEncoder().encode(ids.sorted()),
                   let json = String(data: data, encoding: .utf8) { expandedProjectJSON = json }
            }
        )
    }

    private func openDraft() {
        navigationSelection.wrappedValue = SessionNavigation.newDraftSelection(from: selection, items: state.sidebarItems)
    }

    private func moveSidebarSelection(_ direction: MoveCommandDirection) {
        // `SidebarOrdering.rendered`, not `state.sidebarItems`: the app
        // supplies rows grouped arbitrarily (workspace surfaces then
        // projects) while the sidebar draws them bucketed. Walking the
        // supplied order moved the highlight to a row that is not visually
        // adjacent — measured 2026-10-13, ↓ from 任务 landed on Git because
        // Git is third in the supplied array but three groups down on screen.
        guard !palettePresented else { return }
        let navigationItems = state.sidebarItems.filter { $0.group == .work || $0.group == .projects }
        let items = sidebarCollapsed
            ? SidebarOrdering.rendered(navigationItems)
            : SidebarOrdering.rendered(navigationItems, expanded: expandedProjects.wrappedValue)
        guard !items.isEmpty else { return }
        let currentIndex = selection.flatMap { id in items.firstIndex(where: { $0.id == id }) }
        switch direction {
        case .down:
            let next = currentIndex.map { min($0 + 1, items.count - 1) } ?? 0
            navigationSelection.wrappedValue = items[next].id
        case .up:
            let previous = currentIndex.map { max($0 - 1, 0) } ?? 0
            navigationSelection.wrappedValue = items[previous].id
        default:
            break
        }
    }
}

/// Reads `state.sidebarItems` in its own body. The rows are computed from
/// most of the app's stores; read in `WorkspaceRootView.body`, any change to
/// one of them re-evaluated the whole window (measured 2026-11-12).
private struct SidebarItemsReader<State: WorkspaceStateProviding, Content: View>: View {
    let state: State
    @ViewBuilder let content: ([SidebarItem]) -> Content

    var body: some View { content(state.sidebarItems) }
}

/// Drag handle for the sidebar width. Clamps to the P4-04 range 180–360pt.
///
/// 1123: dragging stuttered. The handle measured the drag in its own
/// coordinates while moving with the sidebar's edge, so each step's reading
/// shifted by the step before; and every step saved the width to scene
/// storage. Now the drag is measured in window coordinates, the width lives
/// in `dragged` while the drag lasts (no animation), and it is saved once at
/// the end.
struct SidebarResizeHandle: View {
    @Binding var width: Double
    @Binding var dragged: Double?
    let effectiveWidth: CGFloat
    @State private var dragStartWidth: CGFloat?

    var body: some View {
        // The column hairline sits on the sidebar edge; the strip is the hit area.
        Color.clear
            .overlay(alignment: .leading) { HairlineDivider(.vertical) }
            .frame(maxHeight: .infinity)
            .contentShape(Rectangle())
            .onHover { inside in
                if inside { NSCursor.resizeLeftRight.push() } else { NSCursor.pop() }
            }
            .gesture(
                DragGesture(minimumDistance: 1, coordinateSpace: .global)
                    .onChanged { value in
                        if dragStartWidth == nil { dragStartWidth = effectiveWidth }
                        let next = Self.clamped((dragStartWidth ?? effectiveWidth) + value.translation.width)
                        var transaction = Transaction()
                        transaction.disablesAnimations = true
                        withTransaction(transaction) { dragged = next }
                    }
                    .onEnded { _ in
                        if let dragged { width = dragged }
                        dragged = nil
                        dragStartWidth = nil
                    }
            )
            .accessibilityIdentifier("sidebar.resize.handle")
            .accessibilityLabel("调整侧栏宽度")
    }

    static func clamped(_ value: CGFloat) -> Double {
        Double(min(NativePanelGeometry.mainShell.maximumSidebarWidth,
                   max(NativePanelGeometry.mainShell.minimumSidebarWidth, value)))
    }
}

// MARK: - Focused values (P4-04 Action 4)

/// The focused workspace window presents the command palette through this
/// binding; the menu command (Cmd+K) flips it. Multiple windows each
/// register their own binding — only the focused window's is seen here.
public struct PalettePresentationKey: FocusedValueKey {
    public typealias Value = Binding<Bool>
}

/// The focused window's sidebar selection: commands that target "the project
/// the user is looking at" bind through this (P4-04 Action 4's "focused
/// workspace decides the command target"). `focusedSceneValue` ensures the
/// value follows window focus, not just view focus.
public struct WorkspaceSelectionKey: FocusedValueKey {
    public typealias Value = Binding<String?>
}

/// Whether the focused scene is a workspace (settings/about windows register
/// nothing, so commands that need a workspace disable themselves).
public struct WorkspaceActivityKey: FocusedValueKey {
    public typealias Value = Bool
}

/// The focused workspace window's sidebar collapse state. The View-menu
/// command flips this binding; multiple windows each register their own, so
/// the toggle lands on the window the user is looking at.
public struct SidebarCollapseKey: FocusedValueKey {
    public typealias Value = Binding<Bool>
}

public struct InspectorToggleKey: FocusedValueKey {
    public typealias Value = Binding<Bool>
}

public struct NewSessionActionKey: FocusedValueKey {
    public typealias Value = () -> Void
}

/// ⌘W closes the file tab in front instead of the window (2026-10-26 C).
public struct CloseFileTabActionKey: FocusedValueKey {
    public typealias Value = () -> Void
}

public extension FocusedValues {
    var closeFileTabAction: (() -> Void)? {
        get { self[CloseFileTabActionKey.self] }
        set { self[CloseFileTabActionKey.self] = newValue }
    }
    var newSessionAction: (() -> Void)? {
        get { self[NewSessionActionKey.self] }
        set { self[NewSessionActionKey.self] = newValue }
    }
    var palettePresentation: Binding<Bool>? {
        get { self[PalettePresentationKey.self] }
        set { self[PalettePresentationKey.self] = newValue }
    }

    var sidebarCollapse: Binding<Bool>? {
        get { self[SidebarCollapseKey.self] }
        set { self[SidebarCollapseKey.self] = newValue }
    }

    var inspectorToggle: Binding<Bool>? {
        get { self[InspectorToggleKey.self] }
        set { self[InspectorToggleKey.self] = newValue }
    }

    var workspaceSelection: Binding<String?>? {
        get { self[WorkspaceSelectionKey.self] }
        set { self[WorkspaceSelectionKey.self] = newValue }
    }

    var workspaceActivity: Bool? {
        get { self[WorkspaceActivityKey.self] }
        set { self[WorkspaceActivityKey.self] = newValue }
    }
}

/// Nothing beside the sidebar toggle (2026-10-26 UI review): without the
/// old crumb the system would show the app name there. An empty title, not
/// `.toolbar(removing: .title)`: removing the item also drops the flexible
/// space that keeps the action buttons on the trailing edge.
private struct HiddenWindowTitle: ViewModifier {
    func body(content: Content) -> some View {
        content.navigationTitle("")
    }
}

private extension ToolbarContent {
    /// One bare icon: on macOS 26+ the toolbar would otherwise put the items
    /// in a shared glass capsule, which read as a border.
    @ToolbarContentBuilder func bareToolbarItem() -> some ToolbarContent {
        if #available(macOS 26.0, *) {
            sharedBackgroundVisibility(.hidden)
        } else {
            self
        }
    }
}

/// 2026-11-05 (owner): macOS 26+ draws a scroll-edge band under the title bar
/// over the content column — lighter than the canvas, changing on hover and
/// stopping short of the sidebar handle (a dark seam). The title bar here is
/// plain canvas.
private struct NoTopScrollEdge: ViewModifier {
    func body(content: Content) -> some View {
        if #available(macOS 26, *) {
            content.scrollEdgeEffectHidden(true, for: .top)
                .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
        } else {
            content
        }
    }
}
