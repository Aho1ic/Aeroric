import AeroricProtocol

/// A well-known server the page offers to fill the form with. Each was reached
/// or found under this address on 2026-12-23; the form shows it before it is
/// saved, and 测试 says whether it still answers.
struct ServerIdea: Identifiable, Equatable {
    let id: String
    let title: String
    let line: String
    var url: String?
    var command = ""
    var args: [String] = []
    /// What the key field asks for.
    var key: String?

    static let all: [ServerIdea] = [
        ServerIdea(id: "context7", title: "Context7", line: "查各种库的最新文档", url: "https://mcp.context7.com/mcp"),
        ServerIdea(id: "playwright", title: "Playwright", line: "打开网页、点击、截图", command: "npx",
                   args: ["-y", "@playwright/mcp@latest"]),
        ServerIdea(id: "github", title: "GitHub", line: "议题、拉取请求和代码搜索", url: "https://api.githubcopilot.com/mcp/",
                   key: "GitHub 的个人访问令牌"),
        ServerIdea(id: "deepwiki", title: "DeepWiki", line: "读懂 GitHub 上的公开仓库", url: "https://mcp.deepwiki.com/mcp"),
        ServerIdea(id: "exa", title: "Exa", line: "搜索网页", url: "https://mcp.exa.ai/mcp"),
        ServerIdea(id: "chrome-devtools", title: "Chrome DevTools", line: "看网页的控制台、网络和性能", command: "npx",
                   args: ["-y", "chrome-devtools-mcp@latest"]),
    ]

    var draft: PackServerDraft {
        var draft = PackServerDraft()
        draft.name = id
        draft.description = line
        draft.kind = url == nil ? .command : .url
        draft.url = url ?? ""
        draft.command = command
        draft.args = args.joined(separator: "\n")
        draft.keyHint = key
        return draft
    }

    /// Whether `server` is this one, whatever it is called.
    func isThere(_ server: LivePackServer) -> Bool {
        if server.name.lowercased() == id { return true }
        if let url, let theirs = server.url { return ServerText.host(url) == ServerText.host(theirs) }
        guard let package = args.last?.split(separator: "@").first(where: { $0 != "latest" }) else { return false }
        return server.args.contains { $0.contains(package) }
    }
}
