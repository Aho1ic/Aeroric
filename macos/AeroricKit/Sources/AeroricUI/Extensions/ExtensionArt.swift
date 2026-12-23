import SwiftUI

/// What stands for a thing on the 扩展 page: a symbol its name suggests, else
/// its first letters, in one of the app's hues. Always the same for one name.
struct ExtensionArt: Equatable {
    enum Hue: CaseIterable {
        case sky, jade, iris, indigo, amber, coral, rose, slate

        var color: Color {
            switch self {
            case .sky: AeroricHue.sky
            case .jade: AeroricHue.jade
            case .iris: AeroricHue.iris
            case .indigo: AeroricHue.indigo
            case .amber: AeroricHue.amber
            case .coral: AeroricHue.coral
            case .rose: AeroricHue.rose
            case .slate: AeroricHue.slate
            }
        }
    }

    var symbol: String?
    var letters: String
    var hue: Hue

    /// The first row with a word of the name decides.
    private static let table: [(words: Set<String>, symbol: String, hue: Hue)] = [
        (["test", "testing", "tests", "tdd", "qa", "eval", "evals"], "testtube.2", .jade),
        (["review", "reviewer", "audit", "verify", "verification", "check", "checklist", "lint", "completion"], "checkmark.seal", .jade),
        (["security", "secure", "auth", "guard", "permission", "permissions"], "lock.shield", .jade),
        (["debug", "debugging", "bug", "bugs", "diagnose", "fix"], "ladybug", .coral),
        (["brainstorm", "brainstorming", "idea", "ideas", "grill", "grilling"], "lightbulb", .amber),
        (["plan", "planning", "plans", "roadmap", "todo", "tasks", "task", "ticket", "triage"], "checklist", .indigo),
        (["git", "github", "gitlab", "commit", "pr", "branch", "worktree", "worktrees", "merge"], "arrow.triangle.branch", .slate),
        (["pdf", "docx", "doc", "docs", "document", "documents", "word", "readme", "context7"], "doc.text", .sky),
        (["pptx", "ppt", "slides", "deck", "presentation"], "rectangle.on.rectangle", .amber),
        (["xlsx", "excel", "sheet", "sheets", "spreadsheet", "csv", "table"], "tablecells", .jade),
        (["design", "ui", "ux", "frontend", "canvas", "figma", "theme", "brand", "css"], "paintpalette", .rose),
        (["image", "images", "photo", "imagegen", "picture", "screenshot"], "photo", .rose),
        (["video", "remotion", "film", "movie", "youtube", "bilibili"], "film", .coral),
        (["audio", "voice", "speech", "tts", "music", "podcast"], "waveform", .iris),
        (["devtools"], "wrench.and.screwdriver", .slate),
        (["browser", "playwright", "chrome", "web", "webapp"], "safari", .sky),
        (["search", "research", "find", "explore", "exa", "tavily", "lookup"], "magnifyingglass", .sky),
        (["wiki", "deepwiki", "book", "knowledge", "learn", "library", "obsidian", "notion"], "book", .iris),
        (["memory", "remember", "recall", "session", "sessions", "history", "insight"], "brain", .iris),
        (["agent", "agents", "subagent", "subagents", "crew", "team", "channel", "parallel", "dispatch"], "person.2", .rose),
        (["mail", "email", "gmail", "inbox"], "envelope", .sky),
        (["calendar", "schedule", "meeting", "vc", "minutes"], "calendar", .coral),
        (["im", "chat", "message", "slack", "feishu", "lark", "discord", "contact"], "bubble.left.and.bubble.right", .indigo),
        (["db", "database", "sql", "postgres", "mysql", "sqlite", "redis", "base", "data"], "cylinder.split.1x2", .amber),
        (["chart", "charts", "viz", "dataviz", "analytics", "metrics", "stats", "usage"], "chart.bar", .indigo),
        (["deploy", "release", "ship", "publish", "vercel", "cloudflare", "docker", "k8s"], "paperplane", .indigo),
        (["mac", "macos", "swift", "swiftui", "xcode", "ios", "iphone", "android", "desktop"], "macwindow", .slate),
        (["api", "sdk", "openapi", "rest", "graphql", "code"], "curlybraces", .indigo),
        (["shell", "bash", "terminal", "cli", "tmux", "command", "ssh"], "terminal", .slate),
        (["file", "files", "filesystem", "fs", "drive", "storage"], "folder", .amber),
        (["translate", "translation", "i18n", "language", "humanizer"], "character.bubble", .sky),
        (["write", "writing", "notes", "note", "blog", "article", "copy", "handoff"], "square.and.pencil", .amber),
        (["skill", "skills", "create", "creator", "builder", "generator", "prompt"], "wand.and.stars", .iris),
        (["refactor", "simplify", "clean", "cleanup", "architecture", "domain", "modeling"], "square.stack.3d.up", .iris),
        (["performance", "perf", "speed", "optimize", "benchmark"], "gauge.with.dots.needle.67percent", .coral),
        (["config", "settings", "setup", "configure", "install"], "slider.horizontal.3", .slate),
        (["notify", "notification", "alert", "reminder", "bell"], "bell", .coral),
        (["time", "clock", "loop", "cron"], "clock", .slate),
    ]

    static func words(_ name: String) -> [String] {
        name.lowercased().split { !$0.isLetter && !$0.isNumber }.map(String.init)
    }

    /// `fallback`: the symbol for a kind of thing whose names say little.
    static func of(_ name: String, fallback: String? = nil) -> ExtensionArt {
        let words = words(name)
        // The hash of a name must be the same in every run.
        let sum = name.unicodeScalars.reduce(0) { ($0 &* 31 &+ Int($1.value)) & 0xFFFF }
        // Not a colour the page says something with: amber, coral and jade are
        // close to those of a warning, a failure and a success.
        let quiet: [Hue] = [.sky, .iris, .indigo, .slate]
        let hue = quiet[sum % quiet.count]
        // The last words of a name say what it does, the first ones whose it is.
        for word in words.reversed() {
            if let row = table.first(where: { $0.words.contains(word) }) {
                return ExtensionArt(symbol: row.symbol, letters: letters(words), hue: row.hue)
            }
        }
        return ExtensionArt(symbol: fallback, letters: letters(words), hue: hue)
    }

    /// "Tb" for `team-board`, "Hu" for `humanizer`, "团" for "团队包".
    private static func letters(_ words: [String]) -> String {
        guard let first = words.first, let initial = first.first else { return "·" }
        guard initial.isASCII else { return String(initial) }
        let second = words.dropFirst().first?.first ?? first.dropFirst().first
        return (String(initial).uppercased()) + (second.map { String($0).lowercased() } ?? "")
    }
}

/// The picture at the head of a card, a row or the detail.
struct ExtensionTile: View {
    let art: ExtensionArt
    var size: CGFloat = 34
    /// In a capsule row the tile is round, as the row's end is.
    var round = false
    var dimmed = false

    var body: some View {
        let tint = dimmed ? AeroricColor.textTertiary : art.hue.color
        let shape = AnyShape(round ? AnyShape(Circle()) : AnyShape(AeroricRadius.shape(size * 0.29)))
        Group {
            if let symbol = art.symbol {
                Image(systemName: symbol).font(.system(size: size * 0.42, weight: .medium))
            } else {
                Text(art.letters).font(.system(size: size * 0.38, weight: .semibold, design: .rounded))
            }
        }
        .foregroundStyle(tint)
        .frame(width: size, height: size)
        .background(tint.opacity(0.13), in: shape)
        .accessibilityHidden(true)
    }
}
