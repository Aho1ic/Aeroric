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
        public var saveServer: @Sendable (_ server: LivePackServer, _ replacing: Bool) async throws -> Void
        public var importFolder: @Sendable (String) async throws -> Void
        public var setEnabled: @Sendable (String, Bool) async throws -> Void
        public var setConfirmed: @Sendable (String, Bool) async throws -> Void
        public var remove: @Sendable (String) async throws -> Void
        public var testServer: @Sendable (ServerRef, String) async throws -> LiveServerTest
        public var cancelTest: @Sendable (String) async throws -> Bool
        public var preview: @Sendable (LiveServerSource) async throws -> LiveServerPreview
        public var add: @Sendable (LiveServerSource, [String]) async throws -> LiveServersAdded

        public init(list: @escaping @Sendable () async throws -> LivePackOverview,
                    saveServer: @escaping @Sendable (LivePackServer, Bool) async throws -> Void = { _, _ in },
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
                        = { _, _ in throw ConnectionError.notConnected }) {
            self.list = list; self.saveServer = saveServer; self.importFolder = importFolder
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
                     saveServer: { try await client.saveServer($0, replacing: $1) },
                     importFolder: { try await client.importFolder($0) },
                     setEnabled: { try await client.setEnabled(id: $0, enabled: $1) },
                     setConfirmed: { try await client.setConfirmed(id: $0, confirmed: $1) },
                     remove: { try await client.remove(id: $0) },
                     testServer: { try await client.testServer(pack: $0.pack, server: $0.server, runID: $1) },
                     cancelTest: { try await client.cancelTest(runID: $0) },
                     preview: { try await client.previewServers($0) },
                     add: { try await client.addServers($0, names: $1) }))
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
    public func save(_ server: LivePackServer, replacing: Bool = false) async -> Bool {
        let saved = await change("保存") { try await $0.saveServer(server, replacing) }
        // Its last test was of the command it had before.
        if saved { forgetTests(of: server.name) }
        return saved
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
        case "role": "角色"
        case "command": "命令"
        case "hook": "Hook"
        default: kind
        }
    }

    /// "1 个 MCP 服务器 · 2 个技能".
    public static func contents(_ pack: LivePack) -> String {
        let parts: [(Int, String)] = [(pack.servers.count, " MCP 服务器"), (pack.skills.count, "技能"),
                                      (pack.commands.count, "命令"), (pack.roles.count, "角色"),
                                      (pack.hooks.count, " Hook")]
        // "1 个 MCP 服务器": a space before Latin letters, none before Chinese.
        let text = parts.filter { $0.0 > 0 }.map { "\($0.0) 个\($0.1)" }.joined(separator: " · ")
        return text.isEmpty ? "空包" : text
    }

    public static func source(_ pack: LivePack) -> String {
        if pack.isOwnServer { return "你添加的" }
        switch pack.sourceKind {
        case "builtin": return "Aeroric 内置"
        case "official-marketplace": return "官方市场"
        default:
            let from = pack.sourceOrigin.isEmpty ? "本机" : homePath(pack.sourceOrigin)
            return "从 \(from) 导入" + (pack.revision.map { " · 版本 \($0)" } ?? "")
        }
    }

    /// "OMP：2/3 项可用".
    public static func place(_ place: LivePackPlace) -> String {
        let ready = place.items.filter(\.ready).count
        return "\(place.place)：\(ready)/\(place.items.count) 项可用"
    }

    /// "MCP 服务器 github：已写进…".
    public static func item(_ item: LivePackItem) -> String {
        "\(kind(item.kind)) \(item.name)：\(item.basis)"
    }

    /// Every command sessions run once the source is confirmed, with what each
    /// is and its variables: `NODE_OPTIONS` can load another file.
    public static func commands(_ pack: LivePack) -> [(what: String, command: String, env: [String])] {
        pack.servers.map { ("MCP 服务器 \($0.name)", ServerText.commandLine($0.command, $0.args), ServerText.envLines($0.env)) }
            + pack.hooks.map { ("Hook · \(HookText.event($0.event))", $0.command, []) }
    }
}

/// The add-server form.
public struct PackServerDraft: Equatable {
    public var name = ""
    public var description = ""
    public var command = ""
    /// One argument per line, so an argument may hold spaces.
    public var args = ""
    /// One `KEY=VALUE` per line.
    public var env = ""
    /// Editing an existing server: the name is fixed.
    public var editing = false
    /// The server as it was. A box left alone gives back what it held, also
    /// what lines cannot spell (an empty argument, a line break in a value).
    private var original: LivePackServer?

    public init() {}

    public init(_ server: LivePackServer) {
        name = server.name
        description = server.description
        command = server.command
        args = Self.text(server.args)
        env = Self.text(server.env)
        editing = true
        original = server
    }

    private static func text(_ args: [String]) -> String { args.joined(separator: "\n") }
    private static func text(_ env: [String: String]) -> String { ServerText.envLines(env).joined(separator: "\n") }

    public var ready: Bool {
        !name.trimmingCharacters(in: .whitespaces).isEmpty && !command.trimmingCharacters(in: .whitespaces).isEmpty
    }

    /// Why the environment box cannot be saved as it is, instead of dropping a
    /// line or a key; nil when it can.
    public var envProblem: String? { readEnv().problem }

    public var server: LivePackServer {
        LivePackServer(name: name.trimmingCharacters(in: .whitespaces),
                       description: description.trimmingCharacters(in: .whitespacesAndNewlines),
                       command: command.trimmingCharacters(in: .whitespaces),
                       args: argList, env: readEnv().pairs, enabled: original?.enabled ?? true)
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
            if parts[1].contains("•"), parts[1] != original?.env[key] { problems.append("\(key) 的值要重新填：名字或 •••••••• 改过了") }
            if pairs[key] != nil { problems.append("\(key) 写了两次") }
            pairs[key] = parts[1]
        }
        return (pairs, problems.first)
    }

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
