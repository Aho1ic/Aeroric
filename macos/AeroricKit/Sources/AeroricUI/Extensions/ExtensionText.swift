import AeroricProtocol
import Foundation

/// What one Agent gets, or which of its sessions run something: one mark on a
/// row, with the reasons behind it.
public struct AgentMark: Equatable, Identifiable, Sendable {
    public struct Reason: Equatable, Sendable {
        public var place: String
        public var why: String

        public init(place: String, why: String) { self.place = place; self.why = why }
    }

    public var title: String
    public var ready: Bool
    /// One, or one for each of the Agent's two places when they differ.
    public var reasons: [Reason]
    public var id: String { title }

    static let preset = "（Agent 预设）"

    /// `places` as marks: the two places of Claude, and of Codex, are one mark
    /// while they agree, else "Claude" and "Claude 预设".
    public static func fold(_ places: [(place: String, ready: Bool, why: String)]) -> [AgentMark] {
        var order: [String] = []
        var byAgent: [String: [(place: String, ready: Bool, why: String)]] = [:]
        for entry in places {
            let agent = entry.place.replacingOccurrences(of: preset, with: "")
            if byAgent[agent] == nil { order.append(agent) }
            byAgent[agent, default: []].append(entry)
        }
        return order.flatMap { agent -> [AgentMark] in
            let entries = byAgent[agent] ?? []
            guard Set(entries.map(\.ready)).count == 1 else {
                return entries.map {
                    let title = short($0.place)
                    return AgentMark(title: title, ready: $0.ready, reasons: [Reason(place: title, why: $0.why)])
                }
            }
            let same = Set(entries.map(\.why)).count == 1
            return [AgentMark(title: agent, ready: entries[0].ready, reasons: (same ? [entries[0]] : entries).map {
                Reason(place: same ? agent : short($0.place), why: $0.why)
            })]
        }
    }

    /// "Claude（Agent 预设）" → "Claude 预设".
    static func short(_ place: String) -> String { place.replacingOccurrences(of: preset, with: " 预设") }

    /// `marks`, but nobody gets it, for this reason; a mark that is not ready
    /// already has one.
    public static func blocked(_ marks: [AgentMark], _ why: String?) -> [AgentMark] {
        guard let why else { return marks }
        return marks.map {
            $0.ready ? AgentMark(title: $0.title, ready: false, reasons: [Reason(place: $0.title, why: why)]) : $0
        }
    }

    /// "Claude：已写进…", a line for each reason.
    public var help: String {
        reasons.map { $0.why.isEmpty ? $0.place : "\($0.place)：\($0.why)" }.joined(separator: "\n")
    }
}

/// The words of the MCP 服务器 tab.
public enum ServerText {
    /// Behind the ⓘ of the list.
    static let rules = ["会话启动时运行或连接它们，把工具交给 Agent。", "用工具照常要批准。", "改动在会话下次启动时生效。"]

    /// By its name, else by the package or host it is reached at.
    static func art(_ server: LivePackServer) -> ExtensionArt {
        let named = ExtensionArt.of(server.name)
        if named.symbol != nil { return named }
        let reached = ExtensionArt.of(short(server))
        if reached.symbol != nil && server.url != nil { return ExtensionArt(symbol: reached.symbol, letters: named.letters, hue: reached.hue) }
        return ExtensionArt(symbol: server.url == nil ? "terminal" : "globe", letters: named.letters, hue: .slate)
    }

    /// Whether each Agent's new sessions get this server.
    public static func marks(_ view: LivePackView, server: String) -> [AgentMark] {
        AgentMark.fold(view.places.compactMap { place in
            place.items.first { $0.kind == "mcpServer" && $0.name == server }
                .map { (place: place.place, ready: $0.ready, why: PackText.basis($0, of: view.pack)) }
        })
    }

    /// As it would be typed: a part with spaces is quoted.
    public static func commandLine(_ command: String, _ args: [String]) -> String {
        ([command] + args).map { part in
            guard part.isEmpty || part.contains(where: { $0.isWhitespace || $0 == "\"" || $0 == "'" }) else { return part }
            return part.contains("'") ? "\"" + part.replacingOccurrences(of: "\"", with: "\\\"") + "\"" : "'\(part)'"
        }.joined(separator: " ")
    }

    /// Programs whose first plain argument is what they run.
    private static let runners: Set = ["npx", "pnpx", "bunx", "uvx", "pipx", "npm", "pnpm", "yarn", "bun", "deno", "node",
                                       "uv", "python", "python3", "docker"]
    /// What may stand before it.
    private static let leading: Set = ["-y", "--yes", "-q", "--quiet", "-m", "-u", "run", "exec", "dlx", "x", "tool"]

    /// The command up to the program or package it names, "npx -y @scope/server …".
    /// What follows can hold a key, so it is shown only where it is asked for.
    public static func program(_ command: String, _ args: [String]) -> String {
        var shown = 0
        if runners.contains((command as NSString).lastPathComponent) {
            shown = args.prefix(while: leading.contains).count
            if let named = args.dropFirst(shown).first,
               !named.hasPrefix("-"), !named.contains("="), !named.contains("://") { shown += 1 }
        }
        return commandLine(command, Array(args.prefix(shown))) + (shown < args.count ? " …" : "")
    }

    /// `NAME=value`, by name.
    public static func envLines(_ env: [String: String]) -> [String] {
        env.keys.sorted().map { "\($0)=\(env[$0] ?? "")" }
    }

    /// "GH_HOST=github.com  GH_TOKEN=••••••••".
    public static func env(_ env: [String: String]) -> String { envLines(env).joined(separator: "  ") }

    /// "mcp.example.com", "localhost:3000". The rest of a URL can hold a key,
    /// so it is shown only where it is asked for.
    public static func host(_ url: String) -> String {
        guard let parts = URLComponents(string: url), let host = parts.host, !host.isEmpty else { return "网址" }
        return host + (parts.port.map { ":\($0)" } ?? "")
    }

    /// The names alone, "Authorization、X-Team".
    public static func headerNames(_ headers: [String: String]) -> String {
        headers.keys.sorted().joined(separator: "、")
    }

    /// The whole command, or the URL.
    public static func target(_ server: LivePackServer) -> String {
        server.url ?? commandLine(server.command, server.args)
    }

    public static func target(_ server: LiveServerCandidate) -> String {
        server.url ?? (server.command.isEmpty ? "" : commandLine(server.command, server.args))
    }

    /// Of the command or the URL, what a row may show.
    public static func short(_ server: LivePackServer) -> String {
        server.url.map(host) ?? program(server.command, server.args)
    }

    /// The row's second line: what it is for, else what it runs or connects to.
    public static func purpose(_ server: LivePackServer) -> String {
        server.description.isEmpty ? short(server) : server.description
    }

    /// Where it is from, short: "你添加的", "插件“团队包”", "demo/.mcp.json".
    public static func origin(_ pack: LivePack) -> String {
        if pack.isOwnServer { return "你添加的" }
        if pack.isSingleServer {
            return pack.sourceOrigin.split(separator: "/").suffix(2).joined(separator: "/")
        }
        return "插件“\(pack.name)”"
    }

    // MARK: A test

    public static func stage(_ stage: String, byURL: Bool = false) -> String {
        switch stage {
        case "start": byURL ? "连接" : "启动"
        case "initialize": "初始化"
        case "tools": "读取工具列表"
        default: stage
        }
    }

    /// "1.2 秒", "14 秒".
    public static func seconds(_ ms: UInt64) -> String {
        let seconds = Double(ms) / 1000
        return seconds < 10 ? String(format: "%.1f 秒", max(seconds, 0.1)) : "\(Int(seconds.rounded())) 秒"
    }

    /// "连上了 · 5 个工具 · 1.2 秒", "停在初始化 · 60 秒", "已取消，停在启动 · 3.0 秒".
    public static func result(_ test: LiveServerTest, byURL: Bool = false) -> String {
        let time = seconds(test.elapsedMs)
        if test.ok { return "连上了 · \(test.tools.count) 个工具 · \(time)" }
        return (test.cancelled ? "已取消，停在" : "停在") + "\(stage(test.stage, byURL: byURL)) · \(time)"
    }

    /// What 测试 does.
    public static func testing(_ server: LivePackServer) -> String {
        server.url == nil ? "现在启动一次，看能不能连上、有哪些工具，然后关掉" : "现在连接一次，看能不能连上、有哪些工具，然后断开"
    }

    // MARK: Bringing servers in

    public static func title(_ kind: ServerBringIn.Kind) -> String {
        switch kind {
        case .text: "粘贴 JSON"
        case .claude: "从 Claude 带进来"
        case .codex: "从 Codex 带进来"
        case .project: "从项目带进来"
        }
    }

    /// What the sheet says under its title.
    public static func explanation(_ kind: ServerBringIn.Kind) -> String {
        switch kind {
        case .text: "粘贴 MCP 服务器的 JSON 配置，再勾选要添加的。"
        case .claude: "只读取 Claude 的配置，不改它。以后那边改了，这里不会跟着变。"
        case .codex: "只读取 Codex 的配置，不改它。以后那边改了，这里不会跟着变。"
        case .project: "读取项目里的 .mcp.json。项目里的文件别人也能改，所以添加后要先确认来源才会用。"
        }
    }

    /// An empty list, by where it was looked for.
    public static func nothing(_ kind: ServerBringIn.Kind) -> String {
        switch kind {
        case .text: "这段 JSON 里没有 MCP 服务器"
        case .claude: "Claude 的配置里没有 MCP 服务器"
        case .codex: "Codex 的配置里没有 MCP 服务器"
        case .project: "这个项目没有配置 MCP 服务器"
        }
    }

    /// Under what was added; `project` is the one it was brought in from.
    public static func afterAdding(project: String?) -> String {
        project.map { "只在“\($0)”里用，可以在列表里改。先在列表里点“确认来源”，看过后会话才会用。" }
            ?? "会话下次启动时生效；可以先在列表里点“测试”。"
    }
}

/// Text someone else wrote, drawn so that it can neither pass for the app's own
/// words nor hide what it is.
enum Written {
    /// A name or a sentence on one line, without what cannot be seen.
    static func line(_ text: String, most: Int = 200) -> String {
        var out = String.UnicodeScalarView()
        let scalars = text.unicodeScalars
        for scalar in scalars.prefix(most * 4) {
            if scalar.properties.isWhitespace {
                if out.last != " " { out.append(" ") }
            } else if !unseen(scalar) || scalar == "\u{200D}" {
                out.append(scalar)
            }
        }
        let said = String(out).trimmingCharacters(in: .whitespaces)
        return said.count > most || scalars.count > most * 4 ? said.prefix(most) + "…" : said
    }

    /// A command with its line breaks; what cannot be seen, or turns the
    /// reading order round, is written out: `\u{202E}`.
    static func code(_ text: String) -> String {
        guard text.unicodeScalars.contains(where: unseen) else { return text }
        var out = ""
        for scalar in text.unicodeScalars {
            if unseen(scalar) && scalar != "\n" && scalar != "\t" {
                out += "\\u{\(String(scalar.value, radix: 16, uppercase: true))}"
            } else {
                out.unicodeScalars.append(scalar)
            }
        }
        return out
    }

    /// A line that is part of what is agreed to: whole, with its breaks and
    /// what cannot be seen written out.
    static func whole(_ text: String) -> String {
        code(text).replacingOccurrences(of: "\n", with: "\\u{A}").replacingOccurrences(of: "\t", with: "\\u{9}")
    }

    private static func unseen(_ scalar: Unicode.Scalar) -> Bool {
        switch scalar.properties.generalCategory {
        case .control, .format, .lineSeparator, .paragraphSeparator: true
        default: false
        }
    }
}

/// The words of the Hook tab.
public enum HookText {
    /// Behind the ⓘ of the list.
    static let rules = ["每行是一条会自己运行的命令，圆点是它运行的时机，数字是那一段里有几个时机。",
                        "空心：写了，但没有会话会跑；半满：那一段里有的会跑，有的不会。", "在这里添加的在这里改；写在 Claude、Codex 设置里的，去它写在的文件里改；插件带来的，在“插件”里管理。"]

    private static let scripts: Set = ["sh", "bash", "zsh", "py", "js", "mjs", "cjs", "ts", "rb", "pl", "swift"]
    private static let skipped: Set = ["if", "then", "else", "fi", "test", "exec", "env", "command", "nohup", "sudo", "sh", "bash",
                                       "zsh", "python", "python3", "node", "bun", "deno", "npx", "uv", "uvx", "ruby", "run", "[", "[[",
                                       "!", "&&", "||", "{", "(", ":", "true", "set", "export"]

    /// A command as its author wrote it. In front of an installed plugin's the
    /// host puts the plugin's two variables and a look for its folder, once and
    /// always the same way. Only that is taken off, and only of such a plugin's:
    /// anyone else could write something of the kind there themselves.
    static func plain(_ command: String, of pack: LivePack?) -> String {
        pack?.version == nil ? command : plain(command)
    }

    /// The same for a preview, which is of a plugin in any case.
    static func plain(_ command: String) -> String {
        // By bytes, as the shell reads it: a letter of Swift's can be a quote
        // and what cannot be seen after it, or equal another sign.
        var rest = Array(command.utf8)[...]
        for name in ["CLAUDE_PLUGIN_ROOT", "CLAUDE_PLUGIN_DATA"] {
            guard skip("export \(name)=", in: &rest), skipWord(in: &rest), skip("; ", in: &rest) else { return command }
        }
        // It runs nothing once its version is gone (`Places::exports`).
        guard skip("[ -d \"$CLAUDE_PLUGIN_ROOT\" ] || exit 0; ", in: &rest), !rest.isEmpty else { return command }
        return String(decoding: rest, as: UTF8.self)
    }

    private static let plainSigns = Set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789/._-+=:,@%".utf8)

    private static func skip(_ text: String, in rest: inout ArraySlice<UInt8>) -> Bool {
        guard rest.starts(with: text.utf8) else { return false }
        rest = rest.dropFirst(text.utf8.count)
        return true
    }

    /// One word as the host quotes it: plain signs, or `'…'` with `'\\''` for a
    /// quote. Anything else the shell could act on stays in sight.
    private static func skipWord(in rest: inout ArraySlice<UInt8>) -> Bool {
        let quote = UInt8(ascii: "'")
        guard rest.first == quote else {
            let word = rest.prefix(while: plainSigns.contains)
            rest = rest.dropFirst(word.count)
            return !word.isEmpty
        }
        while true {
            rest = rest.dropFirst()
            guard let end = rest.firstIndex(of: quote) else { return false }
            rest = rest[(end + 1)...]
            guard skip("\\'", in: &rest) else { return true }
            guard rest.first == quote else { return false }
        }
    }

    /// "Hook · 工具运行后 · 只在 Edit 时 · 最多 30 秒": over a command that is looked at.
    static func heading(_ hook: LivePackHook) -> String {
        // These two are about no tool: the host gives them no matcher.
        let limited = !["stop", "userpromptsubmit"].contains(hook.event.lowercased())
        return ["Hook · \(event(hook.event))", limited ? hook.matcher.map { "只在 \($0) 时" } : nil,
                hook.timeoutSecs.map { "最多 \($0) 秒" }]
            .compactMap { $0 }.joined(separator: " · ")
    }

    /// Said over a hook's `settings`.
    static let onlyClaude = "只有 Claude 会运行它"

    /// The settings of a hook that only Claude knows, a line each, as JSON and
    /// whole: they are part of what is agreed to, and Claude can know more of
    /// them than this page does.
    static func settings(_ claude: [String: JSONValue]) -> [String] {
        claude.sorted { $0.key < $1.key }.map { "\(Written.whole($0.key)): \(json($0.value))" }
    }

    private static func json(_ value: JSONValue) -> String {
        switch value {
        case .null: "null"
        case let .bool(on): on ? "true" : "false"
        case let .number(text): text
        case let .string(text): quoted(text)
        case let .array(all): "[" + all.map(json).joined(separator: ", ") + "]"
        case let .object(fields):
            "{" + fields.sorted { $0.key < $1.key }.map { "\(quoted($0.key)): \(json($0.value))" }.joined(separator: ", ") + "}"
        }
    }

    /// By scalars: a letter of Swift's can be a quote and what follows it.
    private static func quoted(_ text: String) -> String {
        "\"" + Written.whole(text.unicodeScalars.map { $0 == "\"" || $0 == "\\" ? "\\\($0)" : String($0) }.joined()) + "\""
    }

    /// Said once where such commands are looked at.
    static let variables = "插件的命令运行前，会先设好它自己的两个变量：CLAUDE_PLUGIN_ROOT 和 CLAUDE_PLUGIN_DATA；插件不在了就不运行。"

    /// What a command is known by: the script it runs, else its program. The
    /// command itself can be a page long.
    public static func program(_ command: String) -> String {
        var parts = plain(command).split { $0.isWhitespace || "\"'`;|&(){}<>".contains($0) }.map(String.init)
        parts.removeAll { $0.first.map { $0.isLetter || $0 == "_" } ?? false && $0.contains("=") }
        let last = { (part: String) in (part as NSString).lastPathComponent }
        if let script = parts.first(where: { scripts.contains((last($0) as NSString).pathExtension.lowercased()) }) {
            return last(script)
        }
        var moving = false
        for part in parts {
            // Where it goes first is not what it runs.
            if moving { moving = false; continue }
            if part == "cd" { moving = true; continue }
            let name = last(part)
            guard !part.hasPrefix("-"), !part.hasPrefix("/dev/"), !skipped.contains(name.lowercased()),
                  name.contains(where: \.isLetter), !part.hasPrefix("$") || part.contains("/") else { continue }
            return name
        }
        return parts.first ?? command
    }

    /// What a row is called. A hook that is no command is a text or an address,
    /// and is known by how it begins.
    static func name(_ hook: LiveHook) -> String {
        guard hook.note?.contains("不是命令") ?? false else { return program(hook.command) }
        let text = hook.command.split(whereSeparator: \.isNewline).first.map(String.init) ?? hook.command
        return text.count > 40 ? text.prefix(40) + "…" : text
    }

    /// `PreToolUse` or `preToolUse` → "工具运行前"; one not known stays as it is.
    public static func event(_ event: String) -> String {
        switch event.lowercased() {
        case "sessionstart": "会话开始"
        case "sessionend": "会话结束"
        case "userpromptsubmit": "发出消息时"
        case "pretooluse": "工具运行前"
        case "posttooluse": "工具运行后"
        case "posttoolusefailure": "工具失败后"
        case "permissionrequest": "请求批准时"
        case "notification": "发通知时"
        case "stop": "回合结束"
        case "stopfailure": "回合出错"
        case "subagentstart": "子代理启动"
        case "subagentstop": "子代理结束"
        case "precompact": "压缩上下文前"
        case "postcompact": "压缩上下文后"
        case "notify": "回合结束"
        case "interrupt": "被打断时"
        case "setup": "初始化时"
        case "permissiondenied": "批准被拒后"
        case "teammateidle": "队友空闲时"
        case "taskcreated": "新建任务时"
        case "taskcompleted": "任务完成时"
        case "premodelrequest": "请求模型前"
        case "postmodelrequest": "请求模型后"
        case "modules": "写在插件代码里"
        default: event
        }
    }

    public static func marks(_ hook: LiveHook) -> [AgentMark] {
        AgentMark.fold(hook.runs.map { (place: $0.place, ready: $0.runs, why: $0.why) })
    }

    /// A group's heading: the host gives a pack's or a plugin's bare name.
    public static func title(_ group: LiveHookGroup) -> String {
        switch group.source {
        case "pack": "插件“\(group.title)”"
        case "plugin": group.title.hasSuffix("插件") ? group.title : "Claude 插件 \(group.title)"
        default: group.title
        }
    }
}

/// The words of the 插件 tab.
public enum PluginText {
    /// Behind the ⓘ of each group.
    static let packs = ["插件可以带技能、命令、子代理、Hook 和 MCP 服务器，装一次，各家的新会话都能用；哪一家用不上，点开写着原因。",
                        "装的是 Claude Code 格式的插件，或含 pack.json 的能力包。", "会运行命令或连接网址的，要先看过、确认来源。"]
    static let claude = ["只有直连的 Claude 会话会加载它们。", "安装、更新和开关在 Claude Code 里做。"]

    /// "从 github.com/a/b 的 main，提交 1a2b3c4".
    static func origin(_ found: LivePluginPreview) -> String {
        guard let revision = found.revision else { return found.origin.isEmpty ? "" : "从 \(place(found.origin))" }
        return "从 \(place(found.origin))\(found.reference.map { " 的 \($0)" } ?? "")，提交 \(revision.prefix(7))"
            + (found.version.map { "，版本 \($0)" } ?? "")
    }

    /// A folder, or a Git address without what every one of them has.
    static func place(_ origin: String) -> String {
        guard !origin.hasPrefix("/") else { return homePath(origin) }
        var short = origin.hasPrefix("https://") ? String(origin.dropFirst(8)) : origin
        if short.hasSuffix(".git") { short.removeLast(4) }
        return short
    }

    /// How much of one kind.
    public struct Count: Equatable, Sendable {
        /// As in `PackText.kind`.
        public var kind: String
        public var count: Int
        public var what: String
    }

    public static func counts(_ plugin: LivePlugin) -> [Count] {
        [Count(kind: "skill", count: plugin.skills, what: "技能"), Count(kind: "command", count: plugin.commands, what: "命令"),
         Count(kind: "role", count: plugin.agents, what: "子代理"), Count(kind: "hook", count: plugin.hooks, what: "Hook"),
         Count(kind: "mcpServer", count: plugin.servers, what: "MCP 服务器")].filter { $0.count > 0 }
    }

    /// "1.4.0 · claude-plugins-official · 只在一个项目里".
    public static func origin(_ plugin: LivePlugin) -> String {
        [plugin.version, plugin.marketplace, scope(plugin.scope)].filter { !$0.isEmpty }.joined(separator: " · ")
    }

    public static func scope(_ scope: String) -> String {
        switch scope {
        case "user", "": ""
        case "project": "装在项目里"
        case "local": "装在项目里，只给自己"
        case "managed": "由组织安装"
        default: scope
        }
    }
}
