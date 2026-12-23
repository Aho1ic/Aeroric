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

    /// Every reason once: one line when it is the same for all of them.
    public static func lines(_ marks: [AgentMark]) -> [(label: String, ready: Bool, why: String)] {
        let all = marks.flatMap { mark in mark.reasons.map { (label: $0.place, ready: mark.ready, why: $0.why) } }
        guard marks.count > 1, let first = all.first,
              all.allSatisfy({ $0.ready == first.ready && $0.why == first.why }) else { return all }
        return [(label: "所有 Agent", ready: first.ready, why: first.why)]
    }

    /// "Claude：已写进…", a line for each reason.
    public var help: String {
        reasons.map { $0.why.isEmpty ? $0.place : "\($0.place)：\($0.why)" }.joined(separator: "\n")
    }
}

/// The words of the MCP 服务器 tab.
public enum ServerText {
    /// Whether each Agent's new sessions get this server.
    public static func marks(_ view: LivePackView, server: String) -> [AgentMark] {
        AgentMark.fold(view.places.compactMap { place in
            place.items.first { $0.kind == "mcpServer" && $0.name == server }
                .map { (place: place.place, ready: $0.ready, why: PackText.basis($0, of: view.pack)) }
        })
    }

    /// The marks where a row has no room for them.
    public static func summary(_ marks: [AgentMark]) -> String {
        let ready = marks.filter(\.ready).count
        if marks.isEmpty { return "" }
        if ready == marks.count { return "都能用" }
        return ready == 0 ? "都没给" : "没给 " + marks.filter { !$0.ready }.map(\.title).joined(separator: "、")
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

    /// Where it is from, short: "你添加的", "能力包“团队包”", "demo/.mcp.json".
    public static func origin(_ pack: LivePack) -> String {
        if pack.isOwnServer { return "你添加的" }
        if pack.isSingleServer {
            return pack.sourceOrigin.split(separator: "/").suffix(2).joined(separator: "/")
        }
        return "能力包“\(pack.name)”"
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

/// The words of the Hook tab.
public enum HookText {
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
        default: event
        }
    }

    /// "Claude、Codex 预设"; an Agent whose two kinds of session agree is named once.
    public static func runs(_ hook: LiveHook) -> String {
        let marks = marks(hook)
        let running = marks.filter(\.ready).map { mark in
            // "Claude" alone would read as both kinds.
            marks.contains { $0.title == mark.title + " 预设" } ? "直连的 \(mark.title)" : mark.title
        }
        return running.isEmpty ? "不会运行" : running.joined(separator: "、")
    }

    public static func marks(_ hook: LiveHook) -> [AgentMark] {
        AgentMark.fold(hook.runs.map { (place: $0.place, ready: $0.runs, why: $0.why) })
    }

    /// A group's heading: the host gives a pack's or a plugin's bare name.
    public static func title(_ group: LiveHookGroup) -> String {
        switch group.source {
        case "pack": "能力包“\(group.title)”"
        case "plugin": group.title.hasSuffix("插件") ? group.title : "插件 \(group.title)"
        default: group.title
        }
    }
}

/// The words of the 插件 tab.
public enum PluginText {
    /// What a capability pack is, under the tabs.
    static let packs = "一个能力包可以带技能、MCP 服务器、角色、命令和 Hook。导入一次，各家的新会话都能用；某一家用不上的，展开后写明原因。"

    /// "3 个技能 · 1 个 Hook"; nil when its problem already says why there is nothing.
    public static func contents(_ plugin: LivePlugin) -> String? {
        let parts: [(Int, String)] = [(plugin.skills, "技能"), (plugin.commands, "命令"), (plugin.agents, "子代理"),
                                      (plugin.hooks, " Hook"), (plugin.servers, " MCP 服务器")]
        let text = parts.filter { $0.0 > 0 }.map { "\($0.0) 个\($0.1)" }.joined(separator: " · ")
        if text.isEmpty { return plugin.problem == nil ? "没有找到它带的内容" : nil }
        return text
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
