import Foundation

/// H6 (2026-11-21): capability packs as `packs.list` returns them.

public struct LivePackServer: Equatable, Sendable {
    public var name: String
    public var description: String
    public var command: String
    public var args: [String]
    /// Key values come back masked (`••••••••`); saving the mask keeps the old value.
    public var env: [String: String]
    /// Set for a server reached by URL, which has no command.
    public var url: String?
    /// Request headers, every value masked; the mask keeps the old value only
    /// while the URL's scheme, host and port stay the same.
    public var headers: [String: String]
    public var enabled: Bool

    public static let mask = "••••••••"

    public init(name: String, description: String = "", command: String = "", args: [String] = [],
                env: [String: String] = [:], url: String? = nil, headers: [String: String] = [:],
                enabled: Bool = true) {
        self.name = name
        self.description = description
        self.command = command
        self.args = args
        self.env = env
        self.url = url
        self.headers = headers
        self.enabled = enabled
    }

    public static func decode(_ value: JSONValue) -> LivePackServer? {
        let f = value.fields
        guard let name = f["name"]?.stringValue else { return nil }
        return LivePackServer(name: name, description: f["description"]?.stringValue ?? "",
                              command: f["command"]?.stringValue ?? "",
                              args: (f["args"]?.arrayValue ?? []).compactMap(\.stringValue),
                              env: (f["env"]?.objectValue ?? [:]).compactMapValues(\.stringValue),
                              url: f["url"]?.stringValue,
                              headers: (f["headers"]?.objectValue ?? [:]).compactMapValues(\.stringValue),
                              enabled: f["enabled"]?.boolValue ?? true)
    }

    public var json: JSONValue {
        var fields: [String: JSONValue] = [
            "name": .string(name), "description": .string(description), "command": .string(command),
            "args": .array(args.map { .string($0) }), "env": .object(env.mapValues { .string($0) }),
            "enabled": .bool(enabled),
        ]
        if let url {
            fields["url"] = .string(url)
            fields["headers"] = .object(headers.mapValues { .string($0) })
        }
        return .object(fields)
    }
}

/// Which projects a pack is for, as `packs.saveServer` and `packs.setScope` take it.
public enum LivePackScope: Equatable, Sendable {
    case all
    /// By id; at least one.
    case projects([String])

    public var json: JSONValue {
        switch self {
        case .all: .object(["kind": .string("all")])
        case let .projects(ids): .object(["kind": .string("projects"), "ids": .array(ids.map { .string($0) })])
        }
    }
}

/// A command a pack runs when a session reaches `event`.
public struct LivePackHook: Equatable, Sendable {
    public var event: String
    public var command: String
    /// The tools an event about a tool is limited to, "Bash|Edit".
    public var matcher: String?
    /// Nil: the harness's own limit.
    public var timeoutSecs: Int?
    /// Its other settings as the author wrote them (`if`, `asyncRewake`), known
    /// by name or not. With any, only Claude is given the hook.
    public var claude: [String: JSONValue]

    public init(event: String, command: String = "", matcher: String? = nil, timeoutSecs: Int? = nil,
                claude: [String: JSONValue] = [:]) {
        self.event = event; self.command = command; self.matcher = matcher; self.timeoutSecs = timeoutSecs
        self.claude = claude
    }

    static func decode(_ value: JSONValue) -> LivePackHook? {
        value["event"]?.stringValue.map {
            LivePackHook(event: $0, command: value["command"]?.stringValue ?? "", matcher: value["matcher"]?.stringValue,
                         timeoutSecs: value["timeoutSecs"]?.numberText.flatMap { Int($0) },
                         claude: value["claude"]?.objectValue ?? [:])
        }
    }
}

/// A hook of the user's own, as `packs.saveHook` takes it.
public struct LiveOwnHook: Equatable, Sendable {
    /// Nil for a new one.
    public var id: String?
    public var name: String
    public var events: [String]
    public var matcher: String?
    public var command: String
    public var timeoutSecs: Int?

    public init(id: String? = nil, name: String, events: [String], matcher: String? = nil, command: String,
                timeoutSecs: Int? = nil) {
        self.id = id; self.name = name; self.events = events; self.matcher = matcher
        self.command = command; self.timeoutSecs = timeoutSecs
    }

    public var fields: [String: JSONValue] {
        var fields: [String: JSONValue] = ["name": .string(name), "events": .array(events.map { .string($0) }),
                                           "command": .string(command)]
        if let id { fields["id"] = .string(id) }
        if let matcher { fields["matcher"] = .string(matcher) }
        if let timeoutSecs { fields["timeoutSecs"] = .number(String(timeoutSecs)) }
        return fields
    }
}

/// Something of a plugin that was not brought in, and why.
public struct LiveLeftOut: Equatable, Sendable {
    /// As `LivePackItem.kind`, or what else it is.
    public var kind: String
    public var name: String
    public var reason: String

    public init(kind: String, name: String, reason: String) { self.kind = kind; self.name = name; self.reason = reason }

    static func decodeAll(_ value: JSONValue?) -> [LiveLeftOut] {
        (value?.arrayValue ?? []).map {
            LiveLeftOut(kind: $0["kind"]?.stringValue ?? "", name: $0["name"]?.stringValue ?? "", reason: $0["reason"]?.stringValue ?? "")
        }
    }
}

public struct LivePack: Equatable, Sendable, Identifiable {
    public var id: String
    public var name: String
    public var description: String
    /// `local`, `builtin`, `official-marketplace`…
    public var sourceKind: String
    /// `aeroric` for a server added in Aeroric, else the folder it was imported from.
    public var sourceOrigin: String
    public var revision: String?
    public var confirmed: Bool
    public var enabled: Bool
    /// The ids of the only projects it is for; nil is every project, empty is none.
    public var projects: [String]?
    public var skills: [String]
    public var servers: [LivePackServer]
    public var roles: [String]
    public var commands: [String]
    public var hooks: [LivePackHook]
    /// Set for a plugin that was installed, not a folder with a `pack.json`.
    public var version: String?
    /// For one from Git: the branch or tag asked for updates.
    public var reference: String?
    public var leftOut: [LiveLeftOut]

    public init(id: String, name: String, description: String = "", sourceKind: String = "local",
                sourceOrigin: String = "aeroric", revision: String? = nil, confirmed: Bool = true,
                enabled: Bool = true, projects: [String]? = nil, skills: [String] = [],
                servers: [LivePackServer] = [], roles: [String] = [], commands: [String] = [],
                hooks: [LivePackHook] = [], version: String? = nil, reference: String? = nil,
                leftOut: [LiveLeftOut] = []) {
        self.version = version; self.reference = reference; self.leftOut = leftOut
        self.id = id; self.name = name; self.description = description
        self.sourceKind = sourceKind; self.sourceOrigin = sourceOrigin; self.revision = revision
        self.confirmed = confirmed; self.enabled = enabled; self.projects = projects
        self.skills = skills; self.servers = servers; self.roles = roles; self.commands = commands; self.hooks = hooks
    }

    public static func decode(_ value: JSONValue) -> LivePack? {
        let f = value.fields
        guard let id = f["id"]?.stringValue else { return nil }
        let source = f["source"]?.fields ?? [:]
        let names = { (key: String, field: String) in
            (f[key]?.arrayValue ?? []).compactMap { $0[field]?.stringValue }
        }
        return LivePack(id: id, name: f["name"]?.stringValue ?? id, description: f["description"]?.stringValue ?? "",
                        sourceKind: source["kind"]?.stringValue ?? "", sourceOrigin: source["origin"]?.stringValue ?? "",
                        revision: source["revision"]?.stringValue, confirmed: f["confirmed"]?.boolValue ?? false,
                        enabled: f["enabled"]?.boolValue ?? true,
                        projects: f["projects"]?.arrayValue?.compactMap(\.stringValue),
                        skills: (f["skills"]?.arrayValue ?? []).compactMap(\.stringValue),
                        servers: (f["mcpServers"]?.arrayValue ?? []).compactMap(LivePackServer.decode),
                        roles: names("roles", "id"), commands: names("commands", "name"),
                        hooks: (f["hooks"]?.arrayValue ?? []).compactMap(LivePackHook.decode),
                        version: f["version"]?.stringValue, reference: source["reference"]?.stringValue,
                        leftOut: LiveLeftOut.decodeAll(f["leftOut"]))
    }

    /// A server the user added in Aeroric (editable on the page).
    public var isOwnServer: Bool { sourceKind == "local" && sourceOrigin == "aeroric" && servers.count == 1 }

    /// A hook the user added in Aeroric: shown as a hook, never as a pack.
    public var isOwnHook: Bool {
        sourceKind == "local" && sourceOrigin == "aeroric" && servers.isEmpty && !hooks.isEmpty
    }

    /// A server added on its own, by the user or from a project's `.mcp.json`:
    /// shown as a server, never as a pack. A folder brought in stays a pack
    /// even when one server is all it holds.
    public var isSingleServer: Bool {
        isOwnServer || (sourceKind == "local" && servers.count == 1 && skills.isEmpty && roles.isEmpty
            && commands.isEmpty && hooks.isEmpty && sourceOrigin.hasSuffix(".mcp.json"))
    }
}

/// One item at one place: given, or why not.
public struct LivePackItem: Equatable, Sendable {
    /// `skill` `mcpServer` `role` `command` `hook`.
    public var kind: String
    public var name: String
    public var ready: Bool
    public var basis: String

    public init(kind: String, name: String, ready: Bool, basis: String) {
        self.kind = kind; self.name = name; self.ready = ready; self.basis = basis
    }
}

public struct LivePackPlace: Equatable, Sendable {
    /// "Claude", "Codex（Agent 预设）"…
    public var place: String
    public var items: [LivePackItem]

    public init(place: String, items: [LivePackItem]) { self.place = place; self.items = items }
}

public struct LivePackView: Equatable, Sendable, Identifiable {
    public var pack: LivePack
    public var trusted: Bool
    public var places: [LivePackPlace]
    /// The version of a plugin that is kept to go back to: its commit, or its
    /// own number. Nil when there is none.
    public var previous: String?
    public var id: String { pack.id }

    public init(pack: LivePack, trusted: Bool, places: [LivePackPlace] = [], previous: String? = nil) {
        self.pack = pack; self.trusted = trusted; self.places = places; self.previous = previous
    }
}

public struct LivePackOverview: Equatable, Sendable {
    public var packs: [LivePackView]
    /// Folders under `packs/` that could not be read, with why.
    public var broken: [(folder: String, reason: String)]

    public init(packs: [LivePackView] = [], broken: [(folder: String, reason: String)] = []) {
        self.packs = packs; self.broken = broken
    }

    public static func == (a: LivePackOverview, b: LivePackOverview) -> Bool {
        a.packs == b.packs && a.broken.map(\.folder) == b.broken.map(\.folder)
            && a.broken.map(\.reason) == b.broken.map(\.reason)
    }

    public static func decode(_ value: JSONValue) -> LivePackOverview {
        let packs: [LivePackView] = (value["packs"]?.arrayValue ?? []).compactMap { entry in
            guard let pack = entry["pack"].flatMap(LivePack.decode) else { return nil }
            let places = (entry["places"]?.arrayValue ?? []).map { place in
                LivePackPlace(place: place["place"]?.stringValue ?? "",
                              items: (place["items"]?.arrayValue ?? []).map { item in
                                  LivePackItem(kind: item["kind"]?.stringValue ?? "", name: item["name"]?.stringValue ?? "",
                                               ready: item["ready"]?.boolValue ?? false, basis: item["basis"]?.stringValue ?? "")
                              })
            }
            return LivePackView(pack: pack, trusted: entry["trusted"]?.boolValue ?? false, places: places,
                                previous: entry["previous"]?.stringValue)
        }
        let broken = (value["broken"]?.arrayValue ?? []).map {
            (folder: $0["folder"]?.stringValue ?? "", reason: $0["reason"]?.stringValue ?? "")
        }
        return LivePackOverview(packs: packs, broken: broken)
    }
}
