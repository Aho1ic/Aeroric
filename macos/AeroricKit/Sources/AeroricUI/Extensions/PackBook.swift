import AeroricClient
import AeroricProtocol
import Foundation
import Observation

/// One MCP server of one pack.
public struct ServerRef: Hashable, Sendable {
    public var pack: String
    public var server: String

    public init(pack: String, server: String) { self.pack = pack; self.server = server }
}

/// A server's test as its row shows it.
public enum ServerTestState: Equatable, Sendable {
    case running(runID: String, since: Date, cancelling: Bool)
    case done(LiveServerTest)
    /// The host could not be asked.
    case failed(String)
}

/// 扩展 → MCP 服务器 and 插件 (H6, 2026-11-21): the capability packs, what each
/// harness gets from them, the user's own MCP servers and their tests.
@MainActor @Observable
public final class PackBook {
    public struct Calls: Sendable {
        public var list: @Sendable () async throws -> LivePackOverview
        public var saveServer: @Sendable (_ server: LivePackServer, _ replacing: Bool, LivePackScope?) async throws -> Void
        public var setScope: @Sendable (String, LivePackScope) async throws -> Void
        public var importFolder: @Sendable (String) async throws -> Void
        public var setEnabled: @Sendable (String, Bool) async throws -> Void
        public var setConfirmed: @Sendable (String, Bool) async throws -> Void
        public var remove: @Sendable (String) async throws -> Void
        public var testServer: @Sendable (ServerRef, String) async throws -> LiveServerTest
        public var cancelTest: @Sendable (String) async throws -> Bool
        public var preview: @Sendable (LiveServerSource) async throws -> LiveServerPreview
        public var add: @Sendable (LiveServerSource, [String]) async throws -> LiveServersAdded
        public var saveHook: @Sendable (LiveOwnHook, LivePackScope?) async throws -> Void
        public var previewPlugin: @Sendable (LivePluginSource, String) async throws -> LivePluginPreview
        public var installPlugin: @Sendable (LivePluginPreview, LivePackScope?) async throws -> Void
        public var rollBack: @Sendable (String) async throws -> Void
        public var cancelPlugin: @Sendable (String) async throws -> Void

        public init(list: @escaping @Sendable () async throws -> LivePackOverview,
                    saveServer: @escaping @Sendable (LivePackServer, Bool, LivePackScope?) async throws -> Void
                        = { _, _, _ in },
                    setScope: @escaping @Sendable (String, LivePackScope) async throws -> Void = { _, _ in },
                    importFolder: @escaping @Sendable (String) async throws -> Void = { _ in },
                    setEnabled: @escaping @Sendable (String, Bool) async throws -> Void = { _, _ in },
                    setConfirmed: @escaping @Sendable (String, Bool) async throws -> Void = { _, _ in },
                    remove: @escaping @Sendable (String) async throws -> Void = { _ in },
                    testServer: @escaping @Sendable (ServerRef, String) async throws -> LiveServerTest
                        = { _, _ in throw ConnectionError.notConnected },
                    cancelTest: @escaping @Sendable (String) async throws -> Bool = { _ in false },
                    preview: @escaping @Sendable (LiveServerSource) async throws -> LiveServerPreview
                        = { _ in throw ConnectionError.notConnected },
                    add: @escaping @Sendable (LiveServerSource, [String]) async throws -> LiveServersAdded
                        = { _, _ in throw ConnectionError.notConnected },
                    saveHook: @escaping @Sendable (LiveOwnHook, LivePackScope?) async throws -> Void = { _, _ in },
                    previewPlugin: @escaping @Sendable (LivePluginSource, String) async throws -> LivePluginPreview
                        = { _, _ in throw ConnectionError.notConnected },
                    installPlugin: @escaping @Sendable (LivePluginPreview, LivePackScope?) async throws -> Void = { _, _ in },
                    rollBack: @escaping @Sendable (String) async throws -> Void = { _ in },
                    cancelPlugin: @escaping @Sendable (String) async throws -> Void = { _ in }) {
            self.saveHook = saveHook; self.previewPlugin = previewPlugin; self.installPlugin = installPlugin
            self.rollBack = rollBack; self.cancelPlugin = cancelPlugin
            self.list = list; self.saveServer = saveServer; self.setScope = setScope; self.importFolder = importFolder
            self.setEnabled = setEnabled; self.setConfirmed = setConfirmed; self.remove = remove
            self.testServer = testServer; self.cancelTest = cancelTest; self.preview = preview; self.add = add
        }
    }

    public private(set) var overview = LivePackOverview()
    public private(set) var loaded = false
    public private(set) var loading = false
    public private(set) var tests: [ServerRef: ServerTestState] = [:]
    /// Counts the hosts attached; a page showing this book reads it again.
    public private(set) var generation = 0
    public var errorText: String?
    @ObservationIgnored private var calls: Calls?
    /// The newest read; an older one that answers later is dropped.
    @ObservationIgnored private var turn = 0

    public init() {}

    public func attach(client: PacksClient?) {
        guard let client else {
            attach(nil)
            return
        }
        attach(Calls(list: { try await client.list() },
                     saveServer: { try await client.saveServer($0, replacing: $1, scope: $2) },
                     setScope: { try await client.setScope(id: $0, scope: $1) },
                     importFolder: { try await client.importFolder($0) },
                     setEnabled: { try await client.setEnabled(id: $0, enabled: $1) },
                     setConfirmed: { try await client.setConfirmed(id: $0, confirmed: $1) },
                     remove: { try await client.remove(id: $0) },
                     testServer: { try await client.testServer(pack: $0.pack, server: $0.server, runID: $1) },
                     cancelTest: { try await client.cancelTest(runID: $0) },
                     preview: { try await client.previewServers($0) },
                     add: { try await client.addServers($0, names: $1) },
                     saveHook: { try await client.saveHook($0, scope: $1) },
                     previewPlugin: { try await client.plugins.preview($0, runID: $1) },
                     installPlugin: { try await client.plugins.install($0, scope: $1) },
                     rollBack: { try await client.plugins.rollBack(id: $0) },
                     cancelPlugin: { try await client.plugins.cancel(runID: $0) }))
    }

    public func attach(_ calls: Calls?) {
        self.calls = calls
        turn += 1
        generation += 1
        overview = LivePackOverview()
        loaded = false
        loading = false
        tests = [:]
        errorText = nil
    }

    public func refresh() async {
        guard let calls else {
            errorText = AgentConfigStore.describe(ConnectionError.notConnected)
            return
        }
        turn += 1
        let mine = turn
        loading = true
        let result: Result<LivePackOverview, Error>
        do { result = .success(try await calls.list()) } catch { result = .failure(error) }
        guard mine == turn else { return }
        loading = false
        switch result {
        case let .success(read):
            overview = read
            loaded = true
            errorText = nil
            let here = Set(read.packs.flatMap { view in
                view.pack.servers.map { ServerRef(pack: view.id, server: $0.name) }
            })
            for server in tests.keys where !here.contains(server) { forgetTest(of: server) }
        case let .failure(error):
            // The page was left while it read; it reads again when it is back.
            if Task.isCancelled { return }
            errorText = "读取失败：\(AgentConfigStore.describe(error))"
        }
    }

    /// Runs `change`, then reads the packs again; false (with `errorText`) on failure.
    @discardableResult
    private func change(_ what: String, _ run: (Calls) async throws -> Void) async -> Bool {
        guard let calls else { return false }
        do {
            try await run(calls)
            errorText = nil
            await refresh()
            return true
        } catch {
            errorText = "\(what)失败：\(AgentConfigStore.describe(error))"
            return false
        }
    }

    @discardableResult
    public func save(_ server: LivePackServer, replacing: Bool = false, scope: LivePackScope? = nil) async -> Bool {
        let saved = await change("保存") { try await $0.saveServer(server, replacing, scope) }
        // Its last test was of what it had before.
        if saved { forgetTests(of: server.name) }
        return saved
    }
    @discardableResult
    public func setScope(_ id: String, _ scope: LivePackScope) async -> Bool {
        await change("保存") { try await $0.setScope(id, scope) }
    }
    @discardableResult
    public func importFolder(_ path: String) async -> Bool { await change("导入") { try await $0.importFolder(path) } }
    public func setEnabled(_ id: String, _ on: Bool) async { await change("保存") { try await $0.setEnabled(id, on) } }
    public func setConfirmed(_ id: String, _ on: Bool) async {
        if await change("保存", { try await $0.setConfirmed(id, on) }), !on { forgetTests(of: id) }
    }
    public func remove(_ id: String) async {
        if await change("删除", { try await $0.remove(id) }) { forgetTests(of: id) }
    }

    /// Why nothing new can be called `name`; nil when it can. A server's folder
    /// has its name, and the disk does not tell `GitHub` from `github`: saving
    /// over another server would replace it, its key included.
    public func nameProblem(_ name: String) -> String? {
        guard loaded else { return "还没读到已有的服务器，先不能保存" }
        let name = name.trimmingCharacters(in: .whitespaces)
        let same = { (other: String) in other.lowercased() == name.lowercased() }
        let used = overview.packs.flatMap { [$0.id] + $0.pack.servers.map(\.name) }
        if used.contains(name) { return "已经有叫这个名字的了" }
        if let other = used.first(where: same) { return "已经有 \(other) 了，名字不分大小写" }
        return overview.broken.contains { same($0.folder) } ? "有个读不了的文件夹占着这个名字" : nil
    }

    /// The error, handed to the sheet that caused it instead of the page behind.
    public func takeError() -> String? {
        defer { errorText = nil }
        return errorText
    }

    // MARK: Tests

    /// Start the server once and see how far it gets.
    public func test(_ server: ServerRef) async {
        if case .running? = tests[server] { return }
        guard let calls else {
            tests[server] = .failed(AgentConfigStore.describe(ConnectionError.notConnected))
            return
        }
        let run = UUID().uuidString
        tests[server] = .running(runID: run, since: Date(), cancelling: false)
        let outcome: ServerTestState
        do {
            outcome = .done(try await calls.testServer(server, run))
        } catch {
            outcome = .failed(AgentConfigStore.describe(error))
            // Nobody waits for it any longer.
            if error as? ConnectionError == .timedOut { Task { _ = try? await calls.cancelTest(run) } }
        }
        // Edited, removed or attached elsewhere meanwhile: not this row's answer.
        guard isRunning(server, run) else { return }
        tests[server] = outcome
    }

    /// Ask the host to stop the test; its answer then says where it was.
    public func cancelTest(_ server: ServerRef) async {
        guard let calls, case let .running(run, since, false)? = tests[server] else { return }
        tests[server] = .running(runID: run, since: since, cancelling: true)
        let heard = (try? await calls.cancelTest(run)) ?? false
        // The host had not started it yet: it can be asked again.
        if !heard, isRunning(server, run) { tests[server] = .running(runID: run, since: since, cancelling: false) }
    }

    public func clearTest(_ server: ServerRef) {
        if case .running? = tests[server] { return }
        tests[server] = nil
    }

    private func isRunning(_ server: ServerRef, _ run: String) -> Bool {
        if case let .running(current, _, _)? = tests[server] { current == run } else { false }
    }

    private func forgetTests(of pack: String) {
        for server in tests.keys where server.pack == pack { forgetTest(of: server) }
    }

    /// Its result goes; one still running is stopped on the host too.
    private func forgetTest(of server: ServerRef) {
        if case let .running(run, _, _)? = tests[server], let calls { Task { _ = try? await calls.cancelTest(run) } }
        tests[server] = nil
    }

    // MARK: Hooks and plugins

    @discardableResult
    public func saveHook(_ hook: LiveOwnHook, scope: LivePackScope?) async -> Bool {
        await change("保存") { try await $0.saveHook(hook, scope) }
    }

    public func rollBack(_ id: String) async { await change("退回") { try await $0.rollBack(id) } }

    /// What the install sheet works on; the page reads the packs again after.
    public func install(_ source: LivePluginSource? = nil) -> PluginInstall {
        let calls = calls
        return PluginInstall(source: source, preview: { source, run in
            guard let calls else { throw ConnectionError.notConnected }
            return try await calls.previewPlugin(source, run)
        }, install: { preview, scope in
            guard let calls else { throw ConnectionError.notConnected }
            try await calls.installPlugin(preview, scope)
        }, cancel: { run in try? await calls?.cancelPlugin(run) }, onInstalled: { [weak self] in await self?.refresh() })
    }

    // MARK: Bringing servers in

    /// What the 带进来 sheet works on; the page reads the servers again after.
    public func bringIn(_ kind: ServerBringIn.Kind) -> ServerBringIn {
        let calls = calls
        return ServerBringIn(kind: kind, preview: { source in
            guard let calls else { throw ConnectionError.notConnected }
            return try await calls.preview(source)
        }, add: { source, names in
            guard let calls else { throw ConnectionError.notConnected }
            return try await calls.add(source, names)
        }, onAdded: { [weak self] in await self?.refresh() })
    }
}

/// Servers brought in from pasted JSON, Claude, Codex or a project: what the
/// source holds, which are ticked, and how adding them went.
@MainActor @Observable
public final class ServerBringIn: Identifiable {
    public enum Kind: String, CaseIterable, Sendable { case text, claude, codex, project }

    public let kind: Kind
    /// Pasted JSON.
    public var text = "" { didSet { if text != oldValue { startOver() } } }
    public var projectID: String? { didSet { if projectID != oldValue { startOver() } } }
    public private(set) var preview: LiveServerPreview?
    public private(set) var chosen: Set<String> = []
    public private(set) var reading = false
    public private(set) var adding = false
    public private(set) var result: LiveServersAdded?
    public private(set) var errorText: String?

    @ObservationIgnored private let readSource: @Sendable (LiveServerSource) async throws -> LiveServerPreview
    @ObservationIgnored private let addNames: @Sendable (LiveServerSource, [String]) async throws -> LiveServersAdded
    @ObservationIgnored private let onAdded: @MainActor () async -> Void
    @ObservationIgnored private var turn = 0

    public init(kind: Kind, preview: @escaping @Sendable (LiveServerSource) async throws -> LiveServerPreview,
                add: @escaping @Sendable (LiveServerSource, [String]) async throws -> LiveServersAdded,
                onAdded: @escaping @MainActor () async -> Void = {}) {
        self.kind = kind
        readSource = preview
        addNames = add
        self.onAdded = onAdded
    }

    /// Nil until something is pasted or a project is picked.
    public var source: LiveServerSource? {
        switch kind {
        case .text: text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : .text(text)
        case .claude: .claude
        case .codex: .codex
        case .project: projectID.map(LiveServerSource.project)
        }
    }

    /// The ones that can be ticked.
    public var offered: [String] { (preview?.servers ?? []).filter { $0.problem == nil }.map(\.name) }

    private func startOver() {
        turn += 1
        preview = nil
        chosen = []
        reading = false
        errorText = nil
    }

    public func read() async {
        guard let source, !adding else { return }
        startOver()
        let mine = turn
        reading = true
        let read: Result<LiveServerPreview, Error>
        do { read = .success(try await readSource(source)) } catch { read = .failure(error) }
        // Other text or another project meanwhile.
        guard mine == turn else { return }
        reading = false
        switch read {
        case let .success(found):
            preview = found
            // Pasted just now to be added; a file of the user's holds more than is wanted.
            if kind == .text { chosen = Set(offered) }
        case let .failure(error):
            errorText = AgentConfigStore.describe(error)
        }
    }

    public func toggle(_ name: String) {
        guard offered.contains(name), !adding else { return }
        if chosen.remove(name) == nil { chosen.insert(name) }
    }

    public func toggleAll() {
        guard !adding else { return }
        chosen = chosen.count == offered.count ? [] : Set(offered)
    }

    public func add() async {
        guard let source, !adding, !chosen.isEmpty else { return }
        adding = true
        errorText = nil
        do {
            result = try await addNames(source, offered.filter(chosen.contains))
            await onAdded()
        } catch {
            errorText = "添加失败：\(AgentConfigStore.describe(error))"
        }
        adding = false
    }
}

/// The page's words.
public enum PackText {
    public static func kind(_ kind: String) -> String {
        switch kind {
        case "skill": "技能"
        case "mcpServer": "MCP 服务器"
        case "role": "子代理"
        case "command": "命令"
        case "hook": "Hook"
        // What only a plugin has, and is left out of a pack.
        case "file": "文件"
        case "submodule": "Git 子模块"
        case "dependency": "依赖"
        case "option": "选项"
        case "outputStyle": "输出样式"
        case "lspServer": "语言服务器"
        case "theme": "主题"
        case "monitor": "监视器"
        case "workflow": "工作流"
        case "channel": "消息通道"
        case "bin": "命令行程序"
        default: kind
        }
    }

    public static func counts(_ pack: LivePack) -> [PluginText.Count] {
        [("skill", pack.skills.count), ("command", pack.commands.count), ("role", pack.roles.count), ("hook", pack.hooks.count),
         ("mcpServer", pack.servers.count)].filter { $0.1 > 0 }.map { .init(kind: $0.0, count: $0.1, what: Self.kind($0.0)) }
    }

    public static func source(_ pack: LivePack) -> String {
        if pack.isOwnServer { return "你添加的" }
        switch pack.sourceKind {
        case "builtin": return "Aeroric 内置"
        case "official-marketplace": return "官方市场"
        default:
            let from = pack.sourceOrigin.isEmpty ? "本机" : PluginText.place(pack.sourceOrigin)
            guard let version = pack.version else {
                return "从 \(from) 导入" + (pack.revision.map { " · 版本 \($0)" } ?? "")
            }
            // One of a folder has no commit, but its content has a mark.
            return "从 \(from) 安装 · " + (pack.revision.map { "提交 \($0.prefix(7))" } ?? "版本 \(version.prefix(7))")
        }
    }

    /// Everything sessions run or connect to once the source is confirmed: what
    /// each is, its command or URL, and what goes with it — the variables, as
    /// `NODE_OPTIONS` can load another file, or the names of the headers; and a
    /// hook's settings that only Claude knows.
    public static func reaches(_ pack: LivePack) -> [(what: String, target: String, with: [String], settings: [String])] {
        pack.servers.map { server in
            ("MCP 服务器 \(server.name)", ServerText.target(server),
             server.url == nil ? ServerText.envLines(server.env)
                 : server.headers.isEmpty ? [] : ["请求头 \(ServerText.headerNames(server.headers))"], [])
        } + pack.hooks.map { (HookText.heading($0), HookText.plain($0.command, of: pack), [], HookText.settings($0.claude)) }
    }

    /// What the confirm sheet says over that list.
    public static func confirming(_ pack: LivePack) -> String {
        let connects = pack.servers.contains { $0.url != nil }
        let runs = !pack.hooks.isEmpty || pack.servers.contains { $0.url == nil }
        return switch (runs, connects) {
        case (true, true): "确认后，会话会在这台 Mac 上运行这些命令，并连接这些网址："
        case (true, false): "确认后，会话会在这台 Mac 上运行："
        case (false, true): "确认后，会话会连接："
        case (false, false): "它不运行命令，也不连接网址。"
        }
    }

    /// The question before that.
    static func asked(_ pack: LivePack) -> String {
        pack.isSingleServer ? "删除这个 MCP 服务器？" : pack.isOwnHook ? "删除这条 Hook？" : "删除这个插件？"
    }

    /// Before a pack goes to the Trash.
    public static func removing(_ pack: LivePack) -> String {
        let said = "“\(pack.name)”会移到废纸篓，会话下次启动时不会带上它。"
        guard pack.servers.contains(where: { !$0.headers.isEmpty }) else { return said }
        return said + "它的密钥和请求头会删掉，放回来后"
            + (pack.isOwnServer ? "要重新填。" : "连不上，要先删掉，再\(again(pack))。")
    }

    /// How a pack not typed in here gets its header values back: there is no
    /// form for them.
    private static func again(_ pack: LivePack) -> String {
        pack.isSingleServer ? "从项目重新带进来" : pack.version == nil ? "重新导入" : "重新安装"
    }

    /// Why `item` of `pack` is given or not. Of a lost header value the host
    /// only says that it has to be given again, not how.
    static func basis(_ item: LivePackItem, of pack: LivePack) -> String {
        guard lostValue(item), !pack.isOwnServer else { return item.basis }
        return "\(item.basis)：先删掉，再\(again(pack))" + (pack.isSingleServer || pack.version != nil ? "" : "，pack.json 里要写着它的值")
    }

    /// Whether the host no longer has the header values of this server. It says
    /// so in the reason alone: a value is masked whether it is there or not.
    static func lostValues(_ view: LivePackView, server: String) -> Bool {
        view.places.contains { $0.items.contains { $0.name == server && lostValue($0) } }
    }

    private static func lostValue(_ item: LivePackItem) -> Bool {
        item.kind == "mcpServer" && !item.ready && item.basis.hasSuffix("的值不在这台 Mac 的凭据库里，要重新填")
    }
}

/// The add-server form.
public struct PackServerDraft: Equatable, Sendable {
    /// How the server is reached.
    public enum Kind: Hashable, Sendable { case command, url }

    public var name = ""
    public var description = ""
    /// Chosen when adding; the boxes of the other one are not sent.
    public var kind = Kind.command
    public var command = ""
    /// One argument per line, so an argument may hold spaces.
    public var args = ""
    /// One `KEY=VALUE` per line.
    public var env = ""
    public var url = ""
    /// Typed just now, to be sent as `Authorization`.
    public var key = ""
    /// The `Authorization` the server has is kept while no new one is given.
    public var keepsKey = false
    /// One `Name: value` per line, without the kept `Authorization`.
    public var headers = ""
    public var scope = PackScopeDraft()
    /// What key a server offered by the page needs.
    public var keyHint: String?
    /// Editing an existing server: the name is fixed.
    public var editing = false
    /// The server as it was. A box left alone gives back what it held, also
    /// what lines cannot spell (an empty argument, a line break in a value).
    private var original: LivePackServer?
    /// The host no longer has the values of its headers.
    private var lost = false

    public init() {}

    public init(_ server: LivePackServer, projects: [String]? = nil, lost: Bool = false) {
        name = server.name
        description = server.description
        kind = server.url == nil ? .command : .url
        command = server.command
        args = Self.text(server.args)
        env = Self.text(server.env)
        url = server.url ?? ""
        keepsKey = server.headers.keys.contains(where: Self.isAuthorization)
        headers = server.headers.filter { !Self.isAuthorization($0.key) }
            .sorted { $0.key < $1.key }.map { "\($0.key): \($0.value)" }.joined(separator: "\n")
        scope = PackScopeDraft(projects)
        editing = true
        original = server
        self.lost = lost
    }

    private static func text(_ args: [String]) -> String { args.joined(separator: "\n") }
    private static func text(_ env: [String: String]) -> String { ServerText.envLines(env).joined(separator: "\n") }
    private static func isAuthorization(_ name: String) -> Bool { name.lowercased() == "authorization" }
    private static func isBlank(_ text: String) -> Bool { text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    public var ready: Bool {
        !Self.isBlank(name) && !Self.isBlank(kind == .url ? url : command) && movedProblem == nil
            && lostKeyProblem == nil && lostHeadersProblem == nil && scope.problem == nil
    }

    /// Why the boxes cannot be saved as they are; nil when they can.
    public var problem: String? { kind == .url ? urlProblem ?? headersProblem : envProblem }

    /// Why the environment box cannot be saved as it is, instead of dropping a
    /// line or a key; nil when it can.
    public var envProblem: String? { readEnv().problem }

    /// The same for the headers.
    public var headersProblem: String? { readHeaders().problem }

    public var urlProblem: String? {
        Self.origin(url) == nil ? "写完整的网址，以 https:// 或 http:// 开头" : nil
    }

    /// Another scheme, host or port than the server had: the host hands what it
    /// keeps to no other place.
    public var moved: Bool {
        guard let was = original?.url, let now = Self.origin(url) else { return false }
        return now != Self.origin(was)
    }

    /// Why the new URL cannot be saved yet: something kept would go with it.
    public var movedProblem: String? {
        kind == .url && moved && (keeps.key || keeps.others) ? "换了网址，密钥和请求头要重新填" : nil
    }

    /// Why the key cannot be left alone.
    public var lostKeyProblem: String? { lost && keeps.key ? "原来的没有了，要重新填" : nil }

    /// The same for the headers.
    public var lostHeadersProblem: String? { lost && keeps.others ? "•••••••• 原来的值没有了，要重新填" : nil }

    /// Which of the values the server had would be kept.
    private var keeps: (key: Bool, others: Bool) {
        let kept = readHeaders().pairs.filter { $0.value == LivePackServer.mask }.keys
        return (kept.contains(where: Self.isAuthorization), kept.contains { !Self.isAuthorization($0) })
    }

    /// What the empty key field says.
    public var keyPlaceholder: String {
        !keepsKey || lost ? keyHint.map { "粘贴 \($0)" } ?? "粘贴密钥" : moved ? "要重新填" : "已保存，留空不改"
    }

    /// How the key is sent; nil while the one the server has stays.
    public var keyNote: String? {
        if keepsKey && Self.isBlank(key) { return nil }
        return Self.authorization(key).hasPrefix("Bearer ") ? "作为 Authorization: Bearer 发送" : "作为 Authorization 原样发送"
    }

    /// The header `key` is sent as. A token holds no space: with one it names
    /// its own scheme, as `Basic abc` does.
    private static func authorization(_ key: String) -> String {
        let key = key.trimmingCharacters(in: .whitespacesAndNewlines)
        if let bearer = key.range(of: "bearer ", options: [.caseInsensitive, .anchored]) {
            return "Bearer " + key[bearer.upperBound...].trimmingCharacters(in: .whitespaces)
        }
        return key.contains(" ") ? key : "Bearer " + key
    }

    private static func origin(_ url: String) -> String? {
        guard let parts = URLComponents(string: url.trimmingCharacters(in: .whitespacesAndNewlines)),
              let scheme = parts.scheme?.lowercased(), scheme == "https" || scheme == "http",
              let host = parts.host?.lowercased(), !host.isEmpty else { return nil }
        return "\(scheme)://\(host):\(parts.port ?? (scheme == "https" ? 443 : 80))"
    }

    public var server: LivePackServer {
        var server = LivePackServer(name: name.trimmingCharacters(in: .whitespaces),
                                    description: description.trimmingCharacters(in: .whitespacesAndNewlines),
                                    enabled: original?.enabled ?? true)
        if kind == .url {
            server.url = url.trimmingCharacters(in: .whitespacesAndNewlines)
            server.headers = readHeaders().pairs
        } else {
            server.command = command.trimmingCharacters(in: .whitespaces)
            server.args = argList
            server.env = readEnv().pairs
        }
        return server
    }

    private var argList: [String] {
        if let original, args == Self.text(original.args) { return original.args }
        return Self.entries(args, was: original?.args ?? []).map(\.text)
    }

    private func readEnv() -> (pairs: [String: String], problem: String?) {
        if let original, env == Self.text(original.env) { return (original.env, nil) }
        var pairs: [String: String] = [:]
        var problems: [String] = []
        for (line, text) in Self.entries(env, was: ServerText.envLines(original?.env ?? [:])) {
            let parts = text.split(separator: "=", maxSplits: 1, omittingEmptySubsequences: false).map(String.init)
            let key = parts[0].trimmingCharacters(in: .whitespaces)
            guard parts.count == 2, !key.isEmpty else {
                problems.append("第 \(line) 行要写成 名字=值")
                continue
            }
            // The host finds the old value by the name, and only for the whole mask.
            if parts[1].contains("•"), parts[1] != original?.env[key] { problems.append(Self.lost(key)) }
            if pairs[key] != nil { problems.append("\(key) 写了两次") }
            pairs[key] = parts[1]
        }
        return (pairs, problems.first)
    }

    /// The box, then the key: a new one, else the one the server has unless
    /// the box gives another.
    private func readHeaders() -> (pairs: [String: String], problem: String?) {
        var pairs: [String: String] = [:]
        var problems: [String] = []
        for (line, text) in Self.entries(headers, was: []) {
            let parts = text.split(separator: ":", maxSplits: 1, omittingEmptySubsequences: false)
                .map { $0.trimmingCharacters(in: .whitespaces) }
            guard parts.count == 2, !parts[0].isEmpty, !parts[1].isEmpty else {
                problems.append("第 \(line) 行要写成 名字: 值")
                continue
            }
            if parts[1].contains("•"), parts[1] != original?.headers[parts[0]] { problems.append(Self.lost(parts[0])) }
            // A header's name is the same in any case.
            if pairs.keys.contains(where: { $0.lowercased() == parts[0].lowercased() }) {
                problems.append("\(parts[0]) 写了两次")
            }
            pairs[parts[0]] = parts[1]
        }
        let typed = pairs.keys.contains(where: Self.isAuthorization)
        if !Self.isBlank(key) {
            if typed { problems.append("已经填了密钥，这里不用再写 Authorization") }
            pairs["Authorization"] = Self.authorization(key)
        } else if keepsKey, !typed, let kept = original?.headers.first(where: { Self.isAuthorization($0.key) }) {
            pairs[kept.key] = kept.value
        }
        return (pairs, problems.first)
    }

    private static func lost(_ name: String) -> String { "\(name) 的值要重新填：名字或 •••••••• 改过了" }

    /// The box's lines that say something, numbered. One the server had that
    /// holds line breaks of its own stays whole while it is left alone.
    private static func entries(_ text: String, was: [String]) -> [(line: Int, text: String)] {
        let whole = was.filter { $0.contains(where: \.isNewline) }.sorted { $0.count > $1.count }
        var found: [(line: Int, text: String)] = []
        var rest = text[...]
        var line = 1
        while !rest.isEmpty {
            let kept = whole.first { rest.hasPrefix($0) && rest.dropFirst($0.count).first?.isNewline != false }
            let entry = kept ?? String(rest.prefix { !$0.isNewline })
            if !entry.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { found.append((line, entry)) }
            line += entry.filter(\.isNewline).count + 1
            rest = rest.dropFirst(entry.count).dropFirst()
        }
        return found
    }
}
