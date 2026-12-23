import AeroricProtocol
import SwiftUI

/// A hook of the user's own, as the form holds it.
public struct HookDraft: Equatable, Sendable {
    /// The moments it can run at, in the order a session comes to them.
    /// `notification` is Claude's alone.
    static let events = ["sessionStart", "userPromptSubmit", "preToolUse", "permissionRequest", "postToolUse",
                         "subagentStop", "preCompact", "stop", "notification"]
    /// Those that are about a tool.
    static let toolEvents: Set = ["preToolUse", "permissionRequest", "postToolUse"]
    static let limits = 1...600

    /// Nil for a new one.
    public var id: String?
    public var name = ""
    public var chosen: Set<String> = []
    public var matcher = ""
    public var command = ""
    public var seconds = "60"
    public var scope = PackScopeDraft()

    public init() {}

    public init(_ pack: LivePack) {
        id = pack.id
        name = pack.name
        chosen = Set(pack.hooks.map(\.event))
        matcher = pack.hooks.lazy.compactMap(\.matcher).first ?? ""
        command = pack.hooks.first?.command ?? ""
        seconds = pack.hooks.first?.timeoutSecs.map(String.init) ?? "60"
        scope = PackScopeDraft(pack.projects)
    }

    public var aboutTools: Bool { !chosen.isDisjoint(with: Self.toolEvents) }

    public var secondsProblem: String? {
        Int(seconds.trimmingCharacters(in: .whitespaces)).map(Self.limits.contains) == true ? nil : "填 1 到 600"
    }

    public var ready: Bool {
        !Self.isBlank(name) && !Self.isBlank(command) && !chosen.isEmpty && secondsProblem == nil && scope.problem == nil
    }

    /// Whose sessions run it.
    var reach: String { chosen == ["notification"] ? "只有 Claude 的新会话会运行它。" : "Claude 和 Codex 的新会话会运行它。" }

    private static func isBlank(_ text: String) -> Bool { text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    public var hook: LiveOwnHook {
        let matcher = matcher.trimmingCharacters(in: .whitespacesAndNewlines)
        return LiveOwnHook(id: id, name: name.trimmingCharacters(in: .whitespacesAndNewlines),
                           events: Self.events.filter(chosen.contains),
                           matcher: aboutTools && !matcher.isEmpty ? matcher : nil,
                           command: command.trimmingCharacters(in: .whitespacesAndNewlines),
                           timeoutSecs: Int(seconds.trimmingCharacters(in: .whitespaces)))
    }
}

/// Add or edit one hook.
struct HookForm: View {
    @State var draft: HookDraft
    var projects: [PackProject] = []
    var room = CGFloat.infinity
    let onCancel: () -> Void
    /// Nil when saved, else why not.
    let onSave: (HookDraft) async -> String?
    @State private var commandShown = ""

    private enum Part { case scope }

    /// What a hook may do that a user should know before writing one.
    static let risks = ["它用你的全部权限在这台 Mac 上运行，不在沙盒里。", "输入是一份 JSON，从标准输入读。",
                        "退出码 2 会拦下这一步；工具运行前和请求批准时的 Hook，能在批准卡出现之前放行或拒绝。",
                        "走 Agent 配置的会话里，它看得到这个会话的网关令牌。"]

    var body: some View {
        SavingSheet(title: draft.id == nil ? "添加 Hook" : "编辑 Hook", note: draft.reach, room: room,
                    ready: draft.ready, identifier: "extensions.hooks.form", onCancel: onCancel) { _ in
            SteadyTextEditor.finishComposing()
            return await onSave(draft)
        } content: { proxy in
            VStack(alignment: .leading, spacing: AeroricSpace.l) {
                FormField(title: "用途") {
                    CapsuleField(placeholder: "一句话，如：做完了提醒我", text: $draft.name)
                        .accessibilityLabel("用途")
                        .accessibilityIdentifier("extensions.hooks.form.name")
                }
                FormField(title: "什么时候运行（可多选）", note: draft.chosen.contains("notification") ? "“发通知时”只在 Claude 里运行" : nil) {
                    FlowLayout(spacing: AeroricSpace.s) { ForEach(HookDraft.events, id: \.self, content: moment) }
                }
                if draft.aboutTools {
                    FormField(title: "只在用这些工具时（可选）", note: "用 | 隔开；不填就是全部") {
                        CapsuleField(placeholder: "Bash|Edit|Write", text: $draft.matcher)
                            .accessibilityLabel("只在用这些工具时")
                            .accessibilityIdentifier("extensions.hooks.form.matcher")
                    }
                }
                FormField(title: "运行什么", info: SheetInfoButton(title: "Hook 怎么运行", lines: Self.risks,
                                                             identifier: "extensions.hooks.form.info")) {
                    PasteBox(text: $draft.command, shown: $commandShown,
                             placeholder: "osascript -e 'display notification \"做完了\"'", label: "运行什么",
                             identifier: "extensions.hooks.form.command")
                        .frame(height: 84)
                }
                FormField(title: "最多运行几秒", problem: draft.secondsProblem) {
                    CapsuleField(placeholder: "60", text: $draft.seconds)
                        .frame(width: 96)
                        .accessibilityLabel("最多运行几秒")
                        .accessibilityIdentifier("extensions.hooks.form.seconds")
                }
                FormField(title: "在哪些项目里用", note: draft.scope.problem) {
                    ProjectScopeField(scope: $draft.scope, projects: projects, identifier: "extensions.hooks.form.projects")
                }
                .id(Part.scope)
            }
            .onChange(of: draft.scope.limited) { proxy.scrollTo(Part.scope, anchor: .bottom) }
        }
        .onAppear { commandShown = draft.command }
    }

    private func moment(_ event: String) -> some View {
        let on = draft.chosen.contains(event)
        return Button(HookText.event(event)) {
            if on { draft.chosen.remove(event) } else { draft.chosen.insert(event) }
        }
        .buttonStyle(AeroricChipStyle(selected: on))
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityIdentifier("extensions.hooks.form.event.\(event)")
    }
}

/// A caption over a field, with what is wrong or worth knowing beside it.
struct FormField<Content: View>: View {
    let title: String
    var problem: String?
    var note: String?
    var info: SheetInfoButton?
    @ViewBuilder let content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            HStack(spacing: AeroricSpace.m) {
                Text(title).foregroundStyle(AeroricColor.textSecondary)
                if let info { info }
                if let problem { Text(problem).foregroundStyle(AeroricColor.warning) }
                if problem == nil, let note { Text(note).foregroundStyle(AeroricColor.textTertiary) }
            }
            .font(.system(size: AeroricType.caption))
            .padding(.horizontal, AeroricSpace.xs)
            content()
        }
    }
}
