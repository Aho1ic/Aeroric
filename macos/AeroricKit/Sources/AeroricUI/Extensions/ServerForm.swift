import AeroricProtocol
import SwiftUI

/// Add or edit one MCP server of the user's own.
struct ServerForm: View {
    @State var draft: PackServerDraft
    /// 保存 was pressed on lines that cannot be saved. Not said before: a line
    /// being typed is not a mistake yet.
    @State var linesChecked = false
    /// Why nothing new can have this name; nil when it can.
    var nameProblem: (String) -> String? = { _ in nil }
    let onCancel: () -> Void
    /// Nil when saved, else why not.
    let onSave: (LivePackServer) async -> String?
    @State private var errorText: String?
    @State private var saving = false
    /// What the boxes show, letters being composed included (their placeholders).
    @State private var argsShown = ""
    @State private var envShown = ""

    private var problem: String? {
        draft.editing ? nil : nameProblem(draft.name)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.l) {
            Text(draft.editing ? "编辑 \(draft.name)" : "添加 MCP 服务器")
                .font(.system(size: AeroricType.headline, weight: .semibold))
            if !draft.editing {
                field("名字", problem: problem) {
                    CapsuleField(placeholder: "字母、数字、- 和 _，如 github", text: $draft.name)
                        .accessibilityIdentifier("extensions.servers.form.name")
                }
            }
            field("用途") {
                CapsuleField(placeholder: "一句话，如：查 GitHub 的议题和拉取请求", text: $draft.description)
            }
            field("命令") {
                CapsuleField(placeholder: "如 npx", text: $draft.command)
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
            if let errorText {
                CapsuleErrorLine(errorText, identifier: "extensions.servers.form.error") { self.errorText = nil }
            }
            HStack(spacing: AeroricSpace.m) {
                Text("会话启动时在这台 Mac 上运行。")
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
                Spacer()
                Button("取消", action: onCancel)
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted))
                    .keyboardShortcut(.cancelAction)
                    .disabled(saving)
                Button("保存") {
                    SteadyTextEditor.finishComposing()
                    linesChecked = true
                    guard draft.envProblem == nil else { return }
                    saving = true
                    Task {
                        errorText = await onSave(draft.server)
                        saving = false
                    }
                }
                .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                .disabled(!draft.ready || problem != nil || saving)
                .accessibilityIdentifier("extensions.servers.form.save")
            }
        }
        .padding(AeroricSpace.xl)
        .frame(width: 500)
        .onAppear {
            argsShown = draft.args
            envShown = draft.env
        }
    }

    private func field(_ title: String, problem: String? = nil, note: String? = nil,
                       @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            HStack(spacing: AeroricSpace.m) {
                Text(title).foregroundStyle(AeroricColor.textSecondary)
                if let problem { Text(problem).foregroundStyle(AeroricColor.warning) }
                if problem == nil, let note { Text(note).foregroundStyle(AeroricColor.textTertiary) }
            }
            .font(.system(size: AeroricType.caption))
            .padding(.leading, AeroricSpace.xs)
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
