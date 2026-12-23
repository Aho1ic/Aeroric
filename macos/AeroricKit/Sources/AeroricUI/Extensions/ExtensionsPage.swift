import AeroricProtocol
import Observation
import SwiftUI
import UniformTypeIdentifiers

/// 侧栏 → 扩展 (2026-12-22): what an Agent can be given beyond itself, by kind
/// — skills, MCP servers, hooks and plugins, each on its own tab.
public struct ExtensionsPage: View {
    @Bindable var book: ExtensionsBook
    let packs: PackBook
    let skills: SkillCatalogBook
    let projects: [(id: String, name: String)]
    /// Those whose files are on this Mac.
    let localProjects: [PackProject]
    @State private var sheets = ServerSheets()
    @State private var importing = false
    /// The most a sheet over the page may take.
    @State private var height = CGFloat.infinity

    public init(book: ExtensionsBook, packs: PackBook, skills: SkillCatalogBook,
                projects: [(id: String, name: String)], localProjects: [PackProject]) {
        self.book = book
        self.packs = packs
        self.skills = skills
        self.projects = projects
        self.localProjects = localProjects
    }

    private var localNames: [(id: String, name: String)] { localProjects.map { ($0.id, $0.name) } }

    public var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: AeroricSpace.m) {
                CapsuleSlider(selection: $book.tab, groupTitle: "扩展", identifier: "extensions.tabs",
                              segments: ExtensionsTab.allCases.map {
                                  .init(value: $0, title: $0.title, systemImage: $0.systemImage)
                              })
                              .fixedSize()
                Spacer(minLength: AeroricSpace.m)
                controls
            }
            .padding(.horizontal, AeroricSpace.xl)
            .padding(.vertical, AeroricSpace.m)
            HairlineDivider()
            Group {
                switch book.tab {
                case .skills:
                    SkillCatalogPage(book: skills, projects: projects)
                case .servers:
                    ServersTab(book: packs, projects: localProjects, sheet: $sheets.current,
                               openPlugins: { book.tab = .plugins })
                case .hooks:
                    HooksTab(book: book, projects: localNames)
                case .plugins:
                    PluginsTab(book: book, packs: packs, projects: localProjects, sheet: $sheets.current)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .background(AeroricColor.canvas)
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
        .sheet(item: $sheets.current) { sheet in
            switch sheet.content {
            case let .form(draft):
                ServerForm(draft: draft, projects: localProjects, room: height, nameProblem: { packs.nameProblem($0) },
                           onCancel: { sheets.current = nil }) { draft in
                    await sheets.save(draft.server, replacing: draft.editing, scope: draft.scope.change,
                                      from: sheet.id, in: packs)
                }
            case let .scope(pack):
                ScopeSheet(pack: pack, projects: localProjects, scope: PackScopeDraft(pack.projects), room: height,
                           onCancel: { sheets.current = nil }) { scope in
                    await sheets.setScope(scope, of: pack.id, from: sheet.id, in: packs)
                }
            case let .bringIn(work):
                ServerBringInSheet(work: work, projects: localProjects) { sheets.current = nil }
            }
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.folder]) { result in
            if case let .success(url) = result { Task { await packs.importFolder(url.path) } }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("extensions.page")
    }

    /// What the tab in front can do as a whole. The skill list has its own row.
    @ViewBuilder private var controls: some View {
        switch book.tab {
        case .skills:
            EmptyView()
        case .servers:
            if packs.loading { ProgressView().controlSize(.small) }
            refresh { await packs.refresh() }
            addMenu
        case .hooks:
            if book.readingHooks { ProgressView().controlSize(.small) }
            ProjectScopePicker(projectID: $book.projectID, projects: localNames,
                               help: "选一个项目，把它自己的 Hook 也列出来", identifier: "extensions.hooks.project")
            refresh { await book.loadHooks() }
        case .plugins:
            if packs.loading || book.readingPlugins { ProgressView().controlSize(.small) }
            refresh {
                await packs.refresh()
                await book.loadPlugins()
            }
            Button { importing = true } label: { Label("导入能力包…", systemImage: "plus") }
                .buttonStyle(AeroricCapsuleButtonStyle(.primary, compact: true))
                .fixedSize()
                .help("选一个含 pack.json 的文件夹；导入后先确认来源，它的 MCP 服务器和 Hook 才会用上")
                .accessibilityIdentifier("extensions.plugins.import")
        }
    }

    private func refresh(_ run: @escaping () async -> Void) -> some View {
        NativeIconButton(systemImage: "arrow.clockwise", label: "刷新", identifier: "extensions.refresh") {
            Task { await run() }
        }
    }

    private var addMenu: some View {
        Menu {
            Button("填写…") { sheets.current = .form(PackServerDraft()) }
            Button("粘贴 JSON…") { bringIn(.text) }
            Divider()
            Button("从 Claude 带进来…") { bringIn(.claude) }
            Button("从 Codex 带进来…") { bringIn(.codex) }
            Button("从项目带进来…") { bringIn(.project) }
                .disabled(localProjects.isEmpty)
        } label: {
            Label("添加", systemImage: "plus")
        }
        .menuStyle(.button)
        .menuIndicator(.hidden)
        .buttonStyle(AeroricCapsuleButtonStyle(.primary, compact: true))
        .fixedSize()
        .accessibilityLabel("添加 MCP 服务器")
        .accessibilityIdentifier("extensions.servers.add")
    }

    private func bringIn(_ kind: ServerBringIn.Kind) { sheets.current = .bringIn(packs.bringIn(kind)) }
}

/// A sheet over the MCP 服务器 or the 插件 tab.
struct ServerSheet: Identifiable {
    enum Content {
        case form(PackServerDraft)
        case scope(LivePack)
        case bringIn(ServerBringIn)
    }

    /// Each opening its own, so a late answer is known from one for this sheet.
    let id = UUID()
    let content: Content

    static func form(_ draft: PackServerDraft) -> ServerSheet { ServerSheet(content: .form(draft)) }
    static func scope(_ pack: LivePack) -> ServerSheet { ServerSheet(content: .scope(pack)) }
    static func bringIn(_ work: ServerBringIn) -> ServerSheet { ServerSheet(content: .bringIn(work)) }
}

/// Which sheet is up.
@MainActor @Observable
final class ServerSheets {
    var current: ServerSheet?

    /// Saves for the form in the sheet `form`: nil when saved, else why not. It
    /// closes that sheet only; when it is gone, a failure stays on the page.
    func save(_ server: LivePackServer, replacing: Bool = false, scope: LivePackScope? = nil, from form: UUID,
              in packs: PackBook) async -> String? {
        finish(await packs.save(server, replacing: replacing, scope: scope), form, packs)
    }

    /// The same for the sheet that asks for a pack's projects.
    func setScope(_ scope: LivePackScope, of pack: String, from form: UUID, in packs: PackBook) async -> String? {
        finish(await packs.setScope(pack, scope), form, packs)
    }

    private func finish(_ saved: Bool, _ form: UUID, _ packs: PackBook) -> String? {
        guard current?.id == form else { return nil }
        if saved {
            current = nil
            return nil
        }
        return packs.takeError() ?? "没有保存"
    }
}
