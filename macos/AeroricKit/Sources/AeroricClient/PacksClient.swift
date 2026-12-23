import AeroricProtocol
import Foundation

/// `packs.*` (H6, 2026-11-21): the MCP servers and capability packs on the
/// 扩展 page.
public struct PacksClient: Sendable {
    let connection: HostConnection

    public init(connection: HostConnection) {
        self.connection = connection
    }

    /// The same host's `plugins.*`.
    public var plugins: PluginsClient { PluginsClient(connection: connection) }

    public func list() async throws -> LivePackOverview {
        let frame = try await connection.request("packs.list", params: .object([:]))
        return LivePackOverview.decode(frame.result)
    }

    /// Add a server of the user's own (a pack of its own), or with `replacing`
    /// change the one of that name. Without a `scope` a new one is for every
    /// project and a changed one keeps the projects it has.
    public func saveServer(_ server: LivePackServer, replacing: Bool, scope: LivePackScope?) async throws {
        var params: [String: JSONValue] = ["server": server.json, "replace": .bool(replacing)]
        if let scope { params["scope"] = scope.json }
        _ = try await connection.request("packs.saveServer", params: .object(params))
    }

    /// Add a hook of the user's own (a pack of its own), or with an `id` change it.
    public func saveHook(_ hook: LiveOwnHook, scope: LivePackScope?) async throws {
        var params = hook.fields
        if let scope { params["scope"] = scope.json }
        _ = try await connection.request("packs.saveHook", params: .object(params))
    }

    /// Which projects' sessions get the pack.
    public func setScope(id: String, scope: LivePackScope) async throws {
        _ = try await connection.request("packs.setScope", params: .object(["id": .string(id), "scope": scope.json]))
    }

    /// Copy a pack folder in; it waits for the user to confirm its source.
    public func importFolder(_ path: String) async throws {
        _ = try await connection.request("packs.import", params: .object(["path": .string(path)]))
    }

    public func setEnabled(id: String, enabled: Bool) async throws {
        _ = try await connection.request("packs.setEnabled",
                                         params: .object(["id": .string(id), "enabled": .bool(enabled)]))
    }

    public func setConfirmed(id: String, confirmed: Bool) async throws {
        _ = try await connection.request("packs.setConfirmed",
                                         params: .object(["id": .string(id), "confirmed": .bool(confirmed)]))
    }

    /// Moves the pack's folder to the Trash.
    public func remove(id: String) async throws {
        _ = try await connection.request("packs.remove", params: .object(["id": .string(id)]))
    }

    /// Start or connect to the server, ask it for its tools, and let it go. The host gives it
    /// 60 seconds; the wait here is longer, so its answer is the one shown.
    public func testServer(pack: String, server: String, runID: String) async throws -> LiveServerTest {
        let frame = try await connection.request(
            "packs.testServer",
            params: .object(["pack": .string(pack), "server": .string(server), "runId": .string(runID)]),
            timeout: .seconds(80))
        return LiveServerTest.decode(frame.result)
    }

    /// False: no such test is running.
    public func cancelTest(runID: String) async throws -> Bool {
        let frame = try await connection.request("packs.cancelTest", params: .object(["runId": .string(runID)]))
        return frame.result["cancelled"]?.boolValue ?? false
    }

    /// The servers a source holds, with their keys masked.
    public func previewServers(_ source: LiveServerSource) async throws -> LiveServerPreview {
        let frame = try await connection.request("packs.previewServers", params: .object(["source": source.json]))
        return LiveServerPreview.decode(frame.result)
    }

    /// Bring in the named servers; the host reads the source again for them.
    public func addServers(_ source: LiveServerSource, names: [String]) async throws -> LiveServersAdded {
        let frame = try await connection.request(
            "packs.addServers",
            params: .object(["source": source.json, "names": .array(names.map { .string($0) })]))
        return LiveServersAdded.decode(frame.result)
    }
}

/// `plugins.*` (2026-12-23): installing plugins written for Claude Code.
public struct PluginsClient: Sendable {
    let connection: HostConnection

    public init(connection: HostConnection) {
        self.connection = connection
    }

    /// Reads the source without installing any of it. From Git the host takes
    /// up to two minutes; the wait here is longer, so its answer is the one shown.
    public func preview(_ source: LivePluginSource, runID: String) async throws -> LivePluginPreview {
        let frame = try await connection.request("plugins.preview",
                                                 params: .object(["source": source.json, "runId": .string(runID)]),
                                                 timeout: .seconds(150))
        return LivePluginPreview.decode(frame.result)
    }

    /// Installs, or updates to, exactly what was previewed.
    public func install(_ preview: LivePluginPreview, scope: LivePackScope?) async throws {
        var params: [String: JSONValue] = ["previewId": .string(preview.previewID), "contentHash": .string(preview.contentHash)]
        if let scope { params["scope"] = scope.json }
        _ = try await connection.request("plugins.install", params: .object(params))
    }

    /// Back to the version before.
    public func rollBack(id: String) async throws {
        _ = try await connection.request("plugins.rollBack", params: .object(["id": .string(id)]))
    }

    public func cancel(runID: String) async throws {
        _ = try await connection.request("plugins.cancel", params: .object(["runId": .string(runID)]))
    }
}

/// `extensions.*` (2026-12-22): what only the 扩展 page reads.
public struct ExtensionsClient: Sendable {
    let connection: HostConnection

    public init(connection: HostConnection) {
        self.connection = connection
    }

    /// Every hook that may run by itself; a project adds its own.
    public func hooks(projectID: String?) async throws -> [LiveHookGroup] {
        var params: [String: JSONValue] = [:]
        if let projectID { params["projectId"] = .string(projectID) }
        return LiveHookGroup.decodeAll(try await connection.request("extensions.hooks", params: .object(params)).result)
    }

    /// The plugins installed in Claude Code.
    public func plugins() async throws -> LivePluginList {
        LivePluginList.decode(try await connection.request("extensions.plugins", params: .object([:])).result)
    }
}
