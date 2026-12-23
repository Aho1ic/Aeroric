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
    let localProjects: [(id: String, name: String)]
    @State private var sheets = ServerSheets()
    @State private var importing = false

    public init(book: ExtensionsBook, packs: PackBook, skills: SkillCatalogBook,
                projects: [(id: String, name: String)], localProjects: [(id: String, name: String)]) {
        self.book = book
        self.packs = packs
        self.skills = skills
        self.projects = projects
        self.localProjects = localProjects
    }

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
                    ServersTab(book: packs, sheet: $sheets.current, openPlugins: { book.tab = .plugins })
                case .hooks:
                    HooksTab(book: book, projects: localProjects)
                case .plugins:
                    PluginsTab(book: book, packs: packs)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .background(AeroricColor.canvas)
        .sheet(item: $sheets.current) { sheet in
            switch sheet.content {
            case let .form(draft):
                ServerForm(draft: draft, nameProblem: { packs.nameProblem($0) }, onCancel: { sheets.current = nil }) { server in
                    await sheets.save(server, replacing: draft.editing, from: sheet.id, in: packs)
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
            ProjectScopePicker(projectID: $book.projectID, projects: localProjects,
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
                .help("选一个含 pack.json 的文件夹；导入后先确认来源，它的 MCP 服务器和 Hook 才会运行")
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

/// A sheet of the MCP 服务器 tab.
struct ServerSheet: Identifiable {
    enum Content {
        case form(PackServerDraft)
        case bringIn(ServerBringIn)
    }

    /// Each opening its own, so a late answer is known from one for this sheet.
    let id = UUID()
    let content: Content

    static func form(_ draft: PackServerDraft) -> ServerSheet { ServerSheet(content: .form(draft)) }
    static func bringIn(_ work: ServerBringIn) -> ServerSheet { ServerSheet(content: .bringIn(work)) }
}

/// Which sheet is up.
@MainActor @Observable
final class ServerSheets {
    var current: ServerSheet?

    /// Saves for the form in the sheet `form`: nil when saved, else why not. It
    /// closes that sheet only; when it is gone, a failure stays on the page.
    func save(_ server: LivePackServer, replacing: Bool = false, from form: UUID, in packs: PackBook) async -> String? {
        let saved = await packs.save(server, replacing: replacing)
        guard current?.id == form else { return nil }
        if saved {
            current = nil
            return nil
        }
        return packs.takeError() ?? "没有保存"
    }
}
