import Foundation

/// 2026-12-22: what the 扩展 page asks for — testing an MCP server, bringing
/// servers in from elsewhere, and the hooks and Claude Code plugins it lists.

/// Where servers are brought in from. The host reads the source itself, once
/// to show it and once more to save, so a key never comes through the app.
public enum LiveServerSource: Equatable, Sendable {
    case text(String)
    case claude
    case codex
    case project(String)

    public var json: JSONValue {
        switch self {
        case let .text(text): .object(["kind": .string("text"), "text": .string(text)])
        case .claude: .object(["kind": .string("claude")])
        case .codex: .object(["kind": .string("codex")])
        case let .project(id): .object(["kind": .string("project"), "projectId": .string(id)])
        }
    }
}

public struct LiveServerTool: Equatable, Sendable {
    public var name: String
    public var description: String

    public init(name: String, description: String = "") { self.name = name; self.description = description }
}

/// The reply of `packs.testServer`.
public struct LiveServerTest: Equatable, Sendable {
    public var ok: Bool
    /// How far it got: `start` (for a URL, connecting) `initialize` `tools` `done`.
    public var stage: String
    public var elapsedMs: UInt64
    public var tools: [LiveServerTool]
    public var serverName: String?
    public var serverVersion: String?
    public var error: String?
    /// The last lines the server wrote to its error output.
    public var stderr: String?
    public var cancelled: Bool

    public init(ok: Bool, stage: String, elapsedMs: UInt64 = 0, tools: [LiveServerTool] = [],
                serverName: String? = nil, serverVersion: String? = nil, error: String? = nil,
                stderr: String? = nil, cancelled: Bool = false) {
        self.ok = ok; self.stage = stage; self.elapsedMs = elapsedMs; self.tools = tools
        self.serverName = serverName; self.serverVersion = serverVersion
        self.error = error; self.stderr = stderr; self.cancelled = cancelled
    }

    public static func decode(_ value: JSONValue) -> LiveServerTest {
        LiveServerTest(
            ok: value["ok"]?.boolValue ?? false, stage: value["stage"]?.stringValue ?? "",
            elapsedMs: value["elapsedMs"]?.numberText.flatMap(UInt64.init) ?? 0,
            tools: (value["tools"]?.arrayValue ?? []).compactMap { tool in
                tool["name"]?.stringValue.map {
                    LiveServerTool(name: $0, description: tool["description"]?.stringValue ?? "")
                }
            },
            serverName: value["serverName"]?.stringValue, serverVersion: value["serverVersion"]?.stringValue,
            error: value["error"]?.stringValue, stderr: value["stderr"]?.stringValue,
            cancelled: value["cancelled"]?.boolValue ?? false)
    }
}

/// One server found in a source, before it is brought in.
public struct LiveServerCandidate: Equatable, Sendable {
    public var name: String
    public var command: String
    public var args: [String]
    /// Values come masked.
    public var env: [String: String]
    /// Set for a server reached by URL, which has no command.
    public var url: String?
    /// Values come masked.
    public var headers: [String: String]
    /// Why it cannot be brought in; nil when it can.
    public var problem: String?

    public init(name: String, command: String = "", args: [String] = [], env: [String: String] = [:],
                url: String? = nil, headers: [String: String] = [:], problem: String? = nil) {
        self.name = name; self.command = command; self.args = args; self.env = env
        self.url = url; self.headers = headers; self.problem = problem
    }
}

/// The reply of `packs.previewServers`.
public struct LiveServerPreview: Equatable, Sendable {
    public var servers: [LiveServerCandidate]
    /// The file that was read; nil for pasted text.
    public var origin: String?

    public init(servers: [LiveServerCandidate] = [], origin: String? = nil) {
        self.servers = servers; self.origin = origin
    }

    public static func decode(_ value: JSONValue) -> LiveServerPreview {
        LiveServerPreview(servers: (value["servers"]?.arrayValue ?? []).compactMap { entry in
            guard let name = entry["name"]?.stringValue else { return nil }
            return LiveServerCandidate(name: name, command: entry["command"]?.stringValue ?? "",
                                       args: (entry["args"]?.arrayValue ?? []).compactMap(\.stringValue),
                                       env: (entry["env"]?.objectValue ?? [:]).compactMapValues(\.stringValue),
                                       url: entry["url"]?.stringValue,
                                       headers: (entry["headers"]?.objectValue ?? [:]).compactMapValues(\.stringValue),
                                       problem: entry["problem"]?.stringValue)
        }, origin: value["origin"]?.stringValue)
    }
}

/// The reply of `packs.addServers`.
public struct LiveServersAdded: Equatable, Sendable {
    public struct Failure: Equatable, Sendable {
        public var name: String
        public var reason: String

        public init(name: String, reason: String) { self.name = name; self.reason = reason }
    }

    public var added: [String]
    public var failed: [Failure]

    public init(added: [String] = [], failed: [Failure] = []) { self.added = added; self.failed = failed }

    public static func decode(_ value: JSONValue) -> LiveServersAdded {
        LiveServersAdded(added: (value["added"]?.arrayValue ?? []).compactMap(\.stringValue),
                         failed: (value["failed"]?.arrayValue ?? []).map {
                             Failure(name: $0["name"]?.stringValue ?? "", reason: $0["reason"]?.stringValue ?? "")
                         })
    }
}

/// Whether one kind of session runs a hook, and why.
public struct LiveHookRun: Equatable, Sendable {
    /// One of the six places of `LivePackPlace`.
    public var place: String
    public var runs: Bool
    public var why: String

    public init(place: String, runs: Bool, why: String = "") { self.place = place; self.runs = runs; self.why = why }
}

public struct LiveHook: Equatable, Sendable {
    public var event: String
    public var matcher: String?
    public var command: String
    public var enabled: Bool
    public var note: String?
    public var runs: [LiveHookRun]
    /// A pack's settings only Claude knows (`LivePackHook.claude`). Not in this
    /// reply: the page takes them from the pack.
    public var claude: [String: JSONValue] = [:]

    public init(event: String, matcher: String? = nil, command: String, enabled: Bool = true, note: String? = nil,
                runs: [LiveHookRun] = []) {
        self.event = event; self.matcher = matcher; self.command = command
        self.enabled = enabled; self.note = note; self.runs = runs
    }

    static func decode(_ value: JSONValue) -> LiveHook {
        LiveHook(event: value["event"]?.stringValue ?? "", matcher: value["matcher"]?.stringValue,
                 command: value["command"]?.stringValue ?? "", enabled: value["enabled"]?.boolValue ?? true,
                 note: value["note"]?.stringValue,
                 runs: (value["runs"]?.arrayValue ?? []).map {
                     LiveHookRun(place: $0["place"]?.stringValue ?? "", runs: $0["runs"]?.boolValue ?? false,
                                 why: $0["why"]?.stringValue ?? "")
                 })
    }
}

/// The hooks of one source (`extensions.hooks`).
public struct LiveHookGroup: Equatable, Sendable {
    /// `pack` `user` `plugin` `project`.
    public var source: String
    /// `claude` `codex`.
    public var harness: String
    public var title: String
    /// The pack they come from.
    public var pack: String?
    /// The file they are written in.
    public var path: String?
    /// Why the source could not be read in full.
    public var problem: String?
    public var hooks: [LiveHook]

    public init(source: String, harness: String = "claude", title: String, pack: String? = nil, path: String? = nil,
                problem: String? = nil, hooks: [LiveHook] = []) {
        self.pack = pack; self.source = source; self.harness = harness; self.title = title
        self.path = path; self.problem = problem; self.hooks = hooks
    }

    public static func decodeAll(_ value: JSONValue) -> [LiveHookGroup] {
        (value["groups"]?.arrayValue ?? []).map { group in
            LiveHookGroup(source: group["source"]?.stringValue ?? "", harness: group["harness"]?.stringValue ?? "",
                          title: group["title"]?.stringValue ?? "", pack: group["pack"]?.stringValue,
                          path: group["path"]?.stringValue,
                          problem: group["problem"]?.stringValue,
                          hooks: (group["hooks"]?.arrayValue ?? []).map(LiveHook.decode))
        }
    }
}

/// A plugin installed in Claude Code, with how much of each kind it brings.
public struct LivePlugin: Equatable, Sendable {
    public var name: String
    public var marketplace: String
    public var version: String
    /// `user` `project` `local`…
    public var scope: String
    public var path: String
    public var enabled: Bool
    public var skills: Int
    public var commands: Int
    public var agents: Int
    public var hooks: Int
    public var servers: Int
    public var problem: String?

    public init(name: String, marketplace: String = "", version: String = "", scope: String = "user",
                path: String = "", enabled: Bool = true, skills: Int = 0, commands: Int = 0, agents: Int = 0,
                hooks: Int = 0, servers: Int = 0, problem: String? = nil) {
        self.name = name; self.marketplace = marketplace; self.version = version; self.scope = scope
        self.path = path; self.enabled = enabled; self.skills = skills; self.commands = commands
        self.agents = agents; self.hooks = hooks; self.servers = servers; self.problem = problem
    }

    static func decode(_ value: JSONValue) -> LivePlugin? {
        guard let name = value["name"]?.stringValue else { return nil }
        func count(_ key: String) -> Int { value[key]?.numberText.flatMap { Int($0) } ?? 0 }
        return LivePlugin(name: name, marketplace: value["marketplace"]?.stringValue ?? "",
                          version: value["version"]?.stringValue ?? "", scope: value["scope"]?.stringValue ?? "",
                          path: value["path"]?.stringValue ?? "", enabled: value["enabled"]?.boolValue ?? false,
                          skills: count("skills"), commands: count("commands"), agents: count("agents"),
                          hooks: count("hooks"), servers: count("mcpServers"),
                          problem: value["problem"]?.stringValue)
    }
}

/// The reply of `extensions.plugins`.
public struct LivePluginList: Equatable, Sendable {
    public var plugins: [LivePlugin]
    public var problem: String?

    public init(plugins: [LivePlugin] = [], problem: String? = nil) { self.plugins = plugins; self.problem = problem }

    public static func decode(_ value: JSONValue) -> LivePluginList {
        LivePluginList(plugins: (value["plugins"]?.arrayValue ?? []).compactMap(LivePlugin.decode),
                       problem: value["problem"]?.stringValue)
    }
}
