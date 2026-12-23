import Foundation

/// 2026-12-23: installing a plugin written for Claude Code (`plugins.*`).

public enum LivePluginSource: Equatable, Sendable {
    /// `subdir`: the one chosen of several, as the preview named it.
    case folder(String, subdir: String? = nil)
    case git(url: String, reference: String?, subdir: String?)
    /// What its source holds now, for one that is installed.
    case update(id: String)

    public var json: JSONValue {
        switch self {
        case let .folder(path, subdir):
            var fields: [String: JSONValue] = ["kind": .string("folder"), "path": .string(path)]
            if let subdir { fields["subdir"] = .string(subdir) }
            return .object(fields)
        case let .git(url, reference, subdir):
            var fields: [String: JSONValue] = ["kind": .string("git"), "url": .string(url)]
            if let reference { fields["reference"] = .string(reference) }
            if let subdir { fields["subdir"] = .string(subdir) }
            return .object(fields)
        case let .update(id): return .object(["kind": .string("update"), "id": .string(id)])
        }
    }
}

/// What a source holds, before any of it is installed.
public struct LivePluginPreview: Equatable, Sendable {
    /// One of several plugins in a repository.
    public struct Choice: Equatable, Sendable {
        public var name: String
        public var description: String
        public var subdir: String

        public init(name: String, description: String = "", subdir: String) {
            self.name = name; self.description = description; self.subdir = subdir
        }
    }

    /// What an update does to the installed one, in words.
    public struct Changes: Equatable, Sendable {
        public var added: [String]
        public var removed: [String]
        public var changed: [String]
        public var files: Int
        public var needsConfirm: Bool

        public init(added: [String] = [], removed: [String] = [], changed: [String] = [], files: Int = 0,
                    needsConfirm: Bool = false) {
            self.added = added; self.removed = removed; self.changed = changed
            self.files = files; self.needsConfirm = needsConfirm
        }
    }

    public var previewID: String
    public var upToDate: Bool
    public var id: String
    public var name: String
    public var version: String?
    public var description: String
    public var origin: String
    public var reference: String?
    public var revision: String?
    public var contentHash: String
    public var choices: [Choice]
    public var skills: [String]
    public var commands: [String]
    public var roles: [String]
    public var servers: [LiveServerCandidate]
    public var hooks: [LivePackHook]
    public var leftOut: [LiveLeftOut]
    /// Why it cannot be installed as it is.
    public var problem: String?
    public var changes: Changes?

    public init(previewID: String = "", upToDate: Bool = false, id: String = "", name: String = "", version: String? = nil,
                description: String = "", origin: String = "", reference: String? = nil, revision: String? = nil,
                contentHash: String = "", choices: [Choice] = [], skills: [String] = [], commands: [String] = [],
                roles: [String] = [], servers: [LiveServerCandidate] = [], hooks: [LivePackHook] = [],
                leftOut: [LiveLeftOut] = [], problem: String? = nil, changes: Changes? = nil) {
        self.previewID = previewID; self.upToDate = upToDate; self.id = id; self.name = name; self.version = version
        self.description = description; self.origin = origin; self.reference = reference; self.revision = revision
        self.contentHash = contentHash; self.choices = choices; self.skills = skills; self.commands = commands
        self.roles = roles; self.servers = servers; self.hooks = hooks; self.leftOut = leftOut
        self.problem = problem; self.changes = changes
    }

    public static func decode(_ value: JSONValue) -> LivePluginPreview {
        func names(_ value: JSONValue?) -> [String] { (value?.arrayValue ?? []).compactMap(\.stringValue) }
        let source = value["source"]
        return LivePluginPreview(
            previewID: value["previewId"]?.stringValue ?? "", upToDate: value["upToDate"]?.boolValue ?? false,
            id: value["id"]?.stringValue ?? "", name: value["name"]?.stringValue ?? "",
            version: value["version"]?.stringValue, description: value["description"]?.stringValue ?? "",
            origin: source?["origin"]?.stringValue ?? "", reference: source?["reference"]?.stringValue,
            revision: source?["revision"]?.stringValue, contentHash: value["contentHash"]?.stringValue ?? "",
            choices: (value["choices"]?.arrayValue ?? []).map {
                Choice(name: $0["name"]?.stringValue ?? "", description: $0["description"]?.stringValue ?? "",
                       subdir: $0["subdir"]?.stringValue ?? "")
            },
            skills: names(value["skills"]), commands: names(value["commands"]), roles: names(value["roles"]),
            servers: LiveServerPreview.decode(value).servers,
            hooks: (value["hooks"]?.arrayValue ?? []).compactMap(LivePackHook.decode),
            leftOut: LiveLeftOut.decodeAll(value["leftOut"]), problem: value["problem"]?.stringValue,
            changes: value["changes"].flatMap { changes in
                guard changes.objectValue != nil else { return nil }
                // Without a word on it, it has to be looked at.
                return Changes(added: names(changes["added"]), removed: names(changes["removed"]),
                               changed: names(changes["changed"]),
                               files: changes["files"]?.numberText.flatMap { Int($0) } ?? 0,
                               needsConfirm: changes["needsConfirm"]?.boolValue ?? true)
            })
    }
}
