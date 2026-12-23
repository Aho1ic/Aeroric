import AeroricProtocol
import SwiftUI

/// Add or edit one MCP server of the user's own.
struct ServerForm: View {
    @State var draft: PackServerDraft
    /// 保存 was pressed on lines that cannot be saved. Not said before: a line
    /// being typed is not a mistake yet.
    @State var linesChecked = false
    /// Those it can be limited to.
    var projects: [PackProject] = []
    var room = CGFloat.infinity
    /// Why nothing new can have this name; nil when it can.
    var nameProblem: (String) -> String? = { _ in nil }
    let onCancel: () -> Void
    /// Nil when saved, else why not.
    let onSave: (PackServerDraft) async -> String?
    /// What the boxes show, letters being composed included (their placeholders).
    @State private var argsShown = ""
    @State private var envShown = ""
    @State private var headersShown = ""

    /// What may have to be scrolled to.
    private enum Part { case url, lines, scope }

    private var problem: String? {
        draft.editing ? nil : nameProblem(draft.name)
    }

    var body: some View {
        SavingSheet(title: draft.editing ? "编辑 \(draft.name)" : "添加 MCP 服务器",
                    note: draft.kind == .url ? "会话启动时连接这个网址。要网页登录的暂不支持。" : "会话启动时在这台 Mac 上运行。",
                    room: room, ready: draft.ready && problem == nil, identifier: "extensions.servers.form",
                    onCancel: onCancel) { proxy in
            SteadyTextEditor.finishComposing()
            linesChecked = true
            guard draft.problem == nil else {
                proxy.scrollTo(draft.kind == .url && draft.urlProblem != nil ? Part.url : .lines)
                return nil
            }
            return await onSave(draft)
        } content: { proxy in
            VStack(alignment: .leading, spacing: AeroricSpace.l) {
                if !draft.editing {
                    field("名字", problem: problem) {
                        CapsuleField(placeholder: "字母、数字、- 和 _，如 github", text: $draft.name)
                            .accessibilityLabel("名字")
                            .accessibilityIdentifier("extensions.servers.form.name")
                    }
                }
                field("用途") {
                    CapsuleField(placeholder: "一句话，如：查 GitHub 的议题和拉取请求", text: $draft.description)
                        .accessibilityLabel("用途")
                }
                if !draft.editing {
                    field("怎么连接") {
                        CapsuleSlider(selection: $draft.kind, groupTitle: "怎么连接", mode: .titleOnly,
                                      identifier: "extensions.servers.form.kind",
                                      segments: [.init(value: .command, title: "本机命令"), .init(value: .url, title: "网址")])
                            .fixedSize()
                    }
                }
                switch draft.kind {
                case .command: commandFields
                case .url: urlFields
                }
                field("在哪些项目里用", note: draft.scope.problem) {
                    ProjectScopeField(scope: $draft.scope, projects: projects, identifier: "extensions.servers.form.projects")
                }
                .id(Part.scope)
            }
            // The projects open under it, where a low sheet does not reach.
            .onChange(of: draft.scope.limited) { proxy.scrollTo(Part.scope, anchor: .bottom) }
        }
        .onAppear {
            argsShown = draft.args
            envShown = draft.env
            headersShown = draft.headers
        }
    }

    @ViewBuilder private var commandFields: some View {
        field("命令") {
            CapsuleField(placeholder: "如 npx", text: $draft.command)
                .accessibilityLabel("命令")
                .accessibilityIdentifier("extensions.servers.form.command")
        }
        // Not `TextEditor`, which wipes what an input method is composing.
        field("参数，每行一个", note: draft.args.contains(LivePackServer.mask) ? "•••••••• 没动的保持原值" : nil) {
            box($draft.args, shown: $argsShown, placeholder: "-y\n@modelcontextprotocol/server-github",
                label: "参数，每行一个", identifier: "extensions.servers.form.args")
        }
        field("环境变量，每行一个 名字=值", problem: linesChecked ? draft.envProblem : nil,
              note: draft.env.contains(LivePackServer.mask) ? "名字和 •••••••• 都没动的保持原值" : nil) {
            box($draft.env, shown: $envShown, placeholder: "GITHUB_TOKEN=…",
                label: "环境变量，每行一个 名字=值", identifier: "extensions.servers.form.env")
        }
        .id(Part.lines)
    }

    @ViewBuilder private var urlFields: some View {
        field("网址", problem: draft.movedProblem ?? (linesChecked ? draft.urlProblem : nil)) {
            CapsuleField(placeholder: "https://example.com/mcp", text: $draft.url)
                .accessibilityLabel("网址")
                .accessibilityIdentifier("extensions.servers.form.url")
        }
        .id(Part.url)
        field("密钥（可选）", problem: draft.lostKeyProblem, note: draft.keyNote,
              action: draft.keepsKey ? ("清除密钥", { draft.keepsKey = false }) : nil) {
            CapsuleField(placeholder: draft.keyPlaceholder, text: $draft.key, secure: true)
                .accessibilityLabel("密钥")
                .accessibilityIdentifier("extensions.servers.form.key")
        }
        field("请求头，每行一个 名字: 值", problem: draft.lostHeadersProblem ?? (linesChecked ? draft.headersProblem : nil),
              note: draft.headers.contains(LivePackServer.mask) && !draft.moved ? "名字和 •••••••• 都没动的保持原值" : nil) {
            box($draft.headers, shown: $headersShown, placeholder: "X-Team: demo",
                label: "请求头，每行一个 名字: 值", identifier: "extensions.servers.form.headers")
        }
        .id(Part.lines)
    }

    private func field(_ title: String, problem: String? = nil, note: String? = nil,
                       action: (title: String, run: () -> Void)? = nil,
                       @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            HStack(spacing: AeroricSpace.m) {
                Text(title).foregroundStyle(AeroricColor.textSecondary)
                if let problem { Text(problem).foregroundStyle(AeroricColor.warning) }
                if problem == nil, let note { Text(note).foregroundStyle(AeroricColor.textTertiary) }
                if let action {
                    Spacer(minLength: 0)
                    Button(action.title, action: action.run)
                        .buttonStyle(.plain)
                        .foregroundStyle(AeroricColor.accent)
                }
            }
            .font(.system(size: AeroricType.caption))
            .padding(.horizontal, AeroricSpace.xs)
            content()
        }
    }

    private func box(_ text: Binding<String>, shown: Binding<String>, placeholder: String, label: String,
                     identifier: String) -> some View {
        PasteBox(text: text, shown: shown, placeholder: placeholder, label: label, identifier: identifier)
            .frame(height: 72)
    }
}

/// A monospaced box of several lines, with an example while it is empty.
struct PasteBox: View {
    @Binding var text: String
    @Binding var shown: String
    let placeholder: String
    let label: String
    let identifier: String
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        ZStack(alignment: .topLeading) {
            if shown.isEmpty {
                Text(placeholder)
                    .font(.system(size: AeroricType.secondary, design: .monospaced))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .padding(.leading, 5)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            }
            SteadyTextEditor(text: $text, fontSize: AeroricType.secondary, monospaced: true, isEditable: isEnabled,
                             label: label, identifier: identifier, onDisplay: { shown = $0 })
        }
        .padding(.horizontal, AeroricSpace.m)
        .padding(.vertical, AeroricSpace.m)
        .background(AeroricColor.layer1.opacity(0.85), in: AeroricRadius.shape(AeroricRadius.l))
        .overlay { AeroricRadius.shape(AeroricRadius.l).strokeBorder(AeroricColor.separator2, lineWidth: 1) }
    }
}
