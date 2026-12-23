import AeroricClient
import AeroricProtocol
import Foundation
import Observation

/// The four tabs of the 扩展 page.
public enum ExtensionsTab: String, CaseIterable, Sendable {
    case skills, servers, hooks, plugins

    public var title: String {
        switch self {
        case .skills: "技能"
        case .servers: "MCP 服务器"
        case .hooks: "Hook"
        case .plugins: "插件"
        }
    }

    var systemImage: String {
        switch self {
        case .skills: "sparkles"
        case .servers: "point.3.connected.trianglepath.dotted"
        case .hooks: "bolt"
        case .plugins: "shippingbox"
        }
    }
}

/// 2026-12-22: which tab the 扩展 page shows, and what its Hook and 插件 tabs
/// read. Both are read only when asked for: the hooks come from the user's own
/// configuration.
@MainActor @Observable
public final class ExtensionsBook {
    public struct Calls: Sendable {
        public var hooks: @Sendable (String?) async throws -> [LiveHookGroup]
        public var plugins: @Sendable () async throws -> LivePluginList

        public init(hooks: @escaping @Sendable (String?) async throws -> [LiveHookGroup],
                    plugins: @escaping @Sendable () async throws -> LivePluginList) {
            self.hooks = hooks; self.plugins = plugins
        }
    }

    static let tabKey = "aeroric.extensions.tab"

    /// Kept, so the page opens where it was left.
    public var tab: ExtensionsTab { didSet { defaults.set(tab.rawValue, forKey: Self.tabKey) } }
    /// The project whose own hooks count (nil: none).
    public var projectID: String?
    /// Nil until read.
    public private(set) var hooks: [LiveHookGroup]?
    public private(set) var hooksError: String?
    public private(set) var readingHooks = false
    public private(set) var plugins: LivePluginList?
    public private(set) var pluginsError: String?
    public private(set) var readingPlugins = false
    /// Counts the hosts attached; the tab showing reads again.
    public private(set) var generation = 0

    @ObservationIgnored private var calls: Calls?
    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private var hooksOf: String?
    @ObservationIgnored private var hooksTurn = 0
    @ObservationIgnored private var pluginsTurn = 0

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        tab = defaults.string(forKey: Self.tabKey).flatMap(ExtensionsTab.init) ?? .skills
    }

    public func attach(client: ExtensionsClient?) {
        attach(client.map { client in
            Calls(hooks: { try await client.hooks(projectID: $0) }, plugins: { try await client.plugins() })
        })
    }

    public func attach(_ calls: Calls?) {
        self.calls = calls
        generation += 1
        hooksTurn += 1
        pluginsTurn += 1
        hooks = nil
        plugins = nil
        hooksError = nil
        pluginsError = nil
        readingHooks = false
        readingPlugins = false
    }

    public func loadHooks() async {
        guard let calls else {
            hooksError = AgentConfigStore.describe(ConnectionError.notConnected)
            return
        }
        hooksTurn += 1
        let mine = hooksTurn
        let project = projectID
        readingHooks = true
        let read: Result<[LiveHookGroup], Error>
        do { read = .success(try await calls.hooks(project)) } catch { read = .failure(error) }
        // Another project was picked, or another host attached.
        guard mine == hooksTurn else { return }
        readingHooks = false
        switch read {
        case let .success(groups):
            hooks = groups.filter { !$0.hooks.isEmpty || $0.problem != nil }
            hooksOf = project
            hooksError = nil
        case let .failure(error):
            // The tab was left while it read; it reads again when it is back.
            if Task.isCancelled { return }
            // Another project's hooks must not stand under this one's name.
            if hooksOf != project { hooks = nil }
            hooksError = "读取 Hook 失败：\(AgentConfigStore.describe(error))"
        }
    }

    public func loadPlugins() async {
        guard let calls else {
            pluginsError = AgentConfigStore.describe(ConnectionError.notConnected)
            return
        }
        pluginsTurn += 1
        let mine = pluginsTurn
        readingPlugins = true
        let read: Result<LivePluginList, Error>
        do { read = .success(try await calls.plugins()) } catch { read = .failure(error) }
        guard mine == pluginsTurn else { return }
        readingPlugins = false
        switch read {
        case let .success(list):
            plugins = list
            pluginsError = nil
        case let .failure(error):
            if Task.isCancelled { return }
            pluginsError = "读取 Claude Code 插件失败：\(AgentConfigStore.describe(error))"
        }
    }

    public func clearHooksError() { hooksError = nil }
    public func clearPluginsError() { pluginsError = nil }
}
