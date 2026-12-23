import AeroricProtocol
import SwiftUI

// 2026-11-15 工作安排第一批: the 待办 sheets — 新建 / 编辑 and 交办. The page
// itself became part of the 任务 page on 2026-12-10 (`WorkBoardView`).

/// 新建 / 编辑 a todo: its words, and (new only) its project.
///
/// 2026-12-10, second pass (user: too plain): an icon badge and a line of
/// purpose up top; the title sits after an open circle, as a todo does in
/// a list; what can be added (a check, "接着修") are chips under the words,
/// the check a terminal line once on; keys shown as key caps; a faint
/// sky-to-iris wash behind the head of the sheet.
struct TodoEditorSheet: View {
    let store: TodoStore
    let projects: [(id: String, name: String)]
    let onClose: () -> Void
    @State private var draft: LiveTodo
    /// This sheet, for `TodoStore.save(_:from:)`: one successful save each.
    @State private var editor = UUID()
    @State private var showsCheck: Bool

    init(store: TodoStore, todo: LiveTodo, projects: [(id: String, name: String)], onClose: @escaping () -> Void) {
        self.store = store
        self.projects = projects
        self.onClose = onClose
        _draft = State(initialValue: todo)
        _showsCheck = State(initialValue: !todo.check.trimmingCharacters(in: .whitespaces).isEmpty)
    }

    private var isNew: Bool { draft.id.isEmpty }
    private var hasCheck: Bool { !draft.check.trimmingCharacters(in: .whitespaces).isEmpty }
    private var projectName: String? { projects.first { $0.id == draft.projectId }?.name }
    private var hasTitle: Bool { !draft.title.trimmingCharacters(in: .whitespaces).isEmpty }

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.l) {
            header
            card
            if let error = store.errorText {
                CapsuleErrorLine(error, identifier: "todo.edit.error") { store.errorText = nil }
            }
            footer
        }
        .padding(AeroricSpace.xl)
        .frame(width: 540)
        .background(alignment: .top) {
            LinearGradient(colors: [AeroricHue.sky.opacity(0.10), AeroricHue.iris.opacity(0.06), .clear],
                           startPoint: .topLeading, endPoint: .bottom)
                .frame(height: 150)
                .allowsHitTesting(false)
        }
        .animation(.easeOut(duration: 0.16), value: showsCheck)
        .animation(.easeOut(duration: 0.16), value: hasCheck)
    }

    private var header: some View {
        HStack(alignment: .center, spacing: AeroricSpace.m) {
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .fill(LinearGradient(colors: [AeroricHue.sky, AeroricHue.iris],
                                     startPoint: .topLeading, endPoint: .bottomTrailing))
                .frame(width: 34, height: 34)
                .overlay {
                    Image(systemName: isNew ? "checklist" : "square.and.pencil")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(AeroricColor.onAccent)
                }
                .shadow(color: AeroricHue.iris.opacity(0.3), radius: 6, y: 3)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(isNew ? "新建待办" : draft.isProposed ? "编辑提议" : "编辑待办")
                    .font(.system(size: AeroricType.headline, weight: .semibold))
                Text("记下要做的事，准备好了再交给 Agent")
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textSecondary)
            }
            Spacer(minLength: AeroricSpace.m)
            if isNew {
                CapsulePicker(title: projectName ?? "选一个项目", systemImage: "folder") {
                    ForEach(projects, id: \.id) { project in
                        Button(project.name) { draft.projectId = project.id }
                    }
                }
                .padding(.horizontal, AeroricSpace.xxs)
                .frame(height: 28)
                .background(WorkLook.cardFill, in: Capsule(style: .continuous))
                .overlay { Capsule(style: .continuous).strokeBorder(AeroricColor.separator1, lineWidth: 1) }
                .frame(maxWidth: 220)
                .fixedSize()
                .accessibilityIdentifier("todo.edit.project")
            } else if let projectName {
                WorkChip(text: projectName, systemImage: "folder")
            }
        }
    }

    /// The words, then what can be added to them.
    private var card: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .center, spacing: AeroricSpace.m) {
                Circle()
                    .strokeBorder(hasTitle ? AeroricHue.sky : AeroricColor.separator4, lineWidth: 1.5)
                    .frame(width: 18, height: 18)
                    .accessibilityHidden(true)
                TextField("要做什么", text: $draft.title)
                    .textFieldStyle(.plain)
                    .font(.system(size: AeroricType.body + 1, weight: .semibold))
                    .accessibilityIdentifier("todo.edit.title")
            }
            .padding(.bottom, AeroricSpace.m)
            ZStack(alignment: .topLeading) {
                if draft.notes.isEmpty {
                    Text("补充说明：背景、要改哪里、怎样算做完")
                        .font(.system(size: AeroricType.secondary))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .padding(.horizontal, 5)
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                }
                SteadyTextEditor(text: $draft.notes, fontSize: AeroricType.secondary, identifier: "todo.edit.notes")
            }
            .frame(height: 96)
            .padding(.leading, 18 + AeroricSpace.m - 5)
            if showsCheck { checkLine.padding(.top, AeroricSpace.m) }
            Divider().opacity(0.6).padding(.vertical, AeroricSpace.m)
            HStack(spacing: AeroricSpace.s) {
                AddOnChip(title: "验收命令", systemImage: "checkmark.seal", on: showsCheck,
                          identifier: "todo.edit.check.toggle") {
                    showsCheck.toggle()
                    if !showsCheck {
                        draft.check = ""
                        draft.fixOnFail = false
                    }
                }
                if hasCheck {
                    AddOnChip(title: "没过时接着修 · 最多 \(TodoText.fixRounds) 次",
                              systemImage: "arrow.triangle.2.circlepath", on: draft.fixOnFail,
                              identifier: "todo.edit.fix") { draft.fixOnFail.toggle() }
                }
                Spacer(minLength: 0)
                SheetInfoButton(title: "验收命令怎么用", lines: [
                    "会话这一轮结束后，在项目目录里用你的登录 shell 运行",
                    "10 分钟内退出码为 0 算通过，结果显示在待办上",
                    "通过了也要你点“验收通过”",
                    "打开“接着修”：没过时把输出发回原来的会话，最多 \(TodoText.fixRounds) 次",
                ], identifier: "todo.edit.check.info")
            }
        }
        .padding(AeroricSpace.l)
        .background(WorkLook.cardFill, in: AeroricRadius.shape(18))
        .overlay { AeroricRadius.shape(18).strokeBorder(AeroricColor.separator2, lineWidth: 1) }
        .shadow(color: AeroricColor.shadow.opacity(0.35), radius: 10, y: 4)
    }

    /// The check, as a line typed at a prompt.
    private var checkLine: some View {
        HStack(spacing: AeroricSpace.s) {
            Text("$")
                .font(.system(size: AeroricType.secondary, weight: .semibold, design: .monospaced))
                .foregroundStyle(AeroricColor.success)
            TextField("pytest tests/ 或 cargo test -p auth", text: $draft.check)
                .textFieldStyle(.plain)
                .font(.system(size: AeroricType.secondary, design: .monospaced))
                .accessibilityIdentifier("todo.edit.check")
        }
        .padding(.horizontal, AeroricSpace.m)
        .frame(height: 30)
        .background(WorkLook.laneFill, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .padding(.leading, 18 + AeroricSpace.m)
        .transition(.opacity.combined(with: .move(edge: .top)))
    }

    private var footer: some View {
        HStack(spacing: AeroricSpace.s) {
            KeyChip("↩")
            Text("保存").font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.textTertiary)
            KeyChip("esc").padding(.leading, AeroricSpace.s)
            Text("取消").font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.textTertiary)
            Spacer()
            Button("取消", action: onClose)
                .buttonStyle(AeroricCapsuleButtonStyle(.tinted))
                .keyboardShortcut(.cancelAction)
            Button(store.writing.contains(draft.id) ? "保存中…" : isNew ? "记下" : "保存") {
                SteadyTextEditor.finishComposing()
                Task {
                    store.errorText = nil
                    if await store.save(draft, from: editor) { onClose() }
                }
            }
            .buttonStyle(AeroricCapsuleButtonStyle(.primary))
            .keyboardShortcut(.defaultAction)
            .fixedSize()
            // B2-7: one save at a time, or a double click makes two todos.
            .disabled(!hasTitle || store.writing.contains(draft.id))
            .accessibilityIdentifier("todo.edit.save")
        }
    }
}

/// Something added to a todo: a capsule that fills with the accent when on.
private struct AddOnChip: View {
    let title: String
    let systemImage: String
    let on: Bool
    let identifier: String
    let toggle: () -> Void

    var body: some View {
        Button(action: toggle) {
            Label(title, systemImage: systemImage)
                .labelStyle(.titleAndIcon)
                .font(.system(size: AeroricType.caption, weight: .medium))
                .foregroundStyle(on ? AeroricColor.accent : AeroricColor.textSecondary)
                .padding(.horizontal, AeroricSpace.m)
                .frame(height: 24)
                .background(on ? AeroricColor.selection : WorkLook.laneFill, in: Capsule(style: .continuous))
                .contentShape(Capsule(style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityIdentifier(identifier)
    }
}

/// Rules in short lines, behind an ⓘ (2026-12-10: the sheets' long grey
/// paragraphs moved here).
struct SheetExplainer: View {
    let title: String
    let lines: [String]

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            Text(title).font(.system(size: AeroricType.body, weight: .semibold))
                .foregroundStyle(AeroricColor.text)
            ForEach(lines, id: \.self) { line in
                HStack(alignment: .firstTextBaseline, spacing: AeroricSpace.s) {
                    Circle().fill(AeroricColor.textTertiary).frame(width: 4, height: 4)
                    Text(line).fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .font(.system(size: AeroricType.secondary))
        .foregroundStyle(AeroricColor.textSecondary)
        .padding(AeroricSpace.l)
        .frame(width: 320, alignment: .leading)
    }
}

/// An ⓘ that opens a `SheetExplainer`.
struct SheetInfoButton: View {
    let title: String
    let lines: [String]
    let identifier: String
    @State private var shown = false

    var body: some View {
        Button { shown.toggle() } label: {
            Image(systemName: "info.circle").foregroundStyle(AeroricColor.textTertiary)
        }
        .buttonStyle(.plain)
        .help(title)
        .accessibilityLabel(title)
        .accessibilityIdentifier(identifier)
        .popover(isPresented: $shown, arrowEdge: .bottom) { SheetExplainer(title: title, lines: lines) }
    }
}

/// A card in a sheet: the lanes' grey, a large radius.
struct SheetCard<Content: View>: View {
    var padding: CGFloat = AeroricSpace.l
    @ViewBuilder let content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.m, content: content)
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(WorkLook.fieldFill, in: AeroricRadius.shape(18))
    }
}

/// 交办: pick the configuration and model (2026-11-17; the Agent alone when
/// the project's configurations are not at hand); the session gets the todo
/// as its prompt, shown here.
struct TodoAssignSheet: View {
    let store: TodoStore
    let todo: LiveTodo
    let agents: [AgentChoice]
    let targets: [RerunTarget]
    let onOpenTask: (String) -> Void
    let onClose: () -> Void
    @State private var agent: String
    @State private var configuration: String?
    @State private var model: String?

    init(store: TodoStore, todo: LiveTodo, agents: [AgentChoice], targets: [RerunTarget],
         onOpenTask: @escaping (String) -> Void, onClose: @escaping () -> Void) {
        self.store = store
        self.todo = todo
        self.agents = agents
        self.targets = targets
        self.onOpenTask = onOpenTask
        self.onClose = onClose
        let last = todo.assignments.last?.agent
        let agent = agents.first { $0.id == last }?.id ?? agents.first?.id ?? ""
        _agent = State(initialValue: agent)
        let pick = TodoText.defaultPick(todo, targets: targets, fallbackAgent: agent)
        _configuration = State(initialValue: pick?.configuration)
        _model = State(initialValue: pick?.model)
    }

    private var picked: RerunTarget? { targets.first { $0.id == configuration } }

    private var runner: LiveTodoRunner? {
        if targets.isEmpty { return agent.isEmpty ? nil : LiveTodoRunner(agent: agent) }
        guard let picked else { return nil }
        return LiveTodoRunner(agent: picked.agent, configurationId: picked.id, model: model)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.l) {
            Text(todo.assignments.isEmpty ? "交办给 Agent" : "重新交办")
                .font(.system(size: AeroricType.title, weight: .semibold))
            if targets.isEmpty {
                row("Agent") {
                    CapsulePicker(title: agents.first { $0.id == agent }?.title ?? "选一个 Agent", systemImage: "cpu") {
                        ForEach(agents) { choice in
                            Button(choice.title) { agent = choice.id }
                        }
                    }
                }
            } else {
                row("配置") {
                    CapsulePicker(title: picked.map { RerunText.title($0, among: targets) } ?? "选一个配置",
                                  systemImage: "cpu") {
                        ForEach(targets) { target in
                            Button(RerunText.title(target, among: targets)) {
                                configuration = target.id
                                model = target.models.first
                            }
                        }
                    }
                    .accessibilityIdentifier("todo.assign.configuration")
                }
                row("模型") {
                    CapsulePicker(title: model ?? "默认模型", systemImage: "sparkles") {
                        ForEach(picked?.models ?? [], id: \.self) { choice in
                            Button(choice) { model = choice }
                        }
                    }
                    .disabled(picked?.models.isEmpty ?? true)
                    .accessibilityIdentifier("todo.assign.model")
                }
            }
            VStack(alignment: .leading, spacing: AeroricSpace.s) {
                Text("会开一个新会话，名字是“\(todo.title)（待办）”，发出去的消息：")
                    .font(.system(size: AeroricType.secondary))
                    .foregroundStyle(AeroricColor.textSecondary)
                Text(TodoText.prompt(todo))
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .textSelection(.enabled)
                    .padding(AeroricSpace.m)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(AeroricRadius.shape(AeroricRadius.m).fill(AeroricColor.layer1))
                Text(TodoText.assignHint(todo, picksConfiguration: !targets.isEmpty))
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let error = store.errorText {
                CapsuleErrorLine(error, identifier: "todo.assign.error") { store.errorText = nil }
            }
            HStack {
                Spacer()
                Button("取消", action: onClose)
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted))
                Button(store.busy == todo.id ? "交办中…" : "交办") {
                    guard let runner else { return }
                    Task {
                        store.errorText = nil
                        if let task = await store.assign(todo, to: runner) {
                            onClose()
                            onOpenTask(task)
                        }
                    }
                }
                .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                .keyboardShortcut(.defaultAction)
                .disabled(runner == nil || store.busy != nil)
                .accessibilityIdentifier("todo.assign.go")
            }
        }
        .padding(AeroricSpace.xl)
        .frame(width: 520)
        // The project's configurations may arrive after the sheet opened.
        .onChange(of: targets) { _, targets in
            guard configuration == nil || !targets.contains(where: { $0.id == configuration }) else { return }
            let pick = TodoText.defaultPick(todo, targets: targets, fallbackAgent: agent)
            configuration = pick?.configuration
            model = pick?.model
        }
    }

    private func row(_ title: String, @ViewBuilder content: () -> some View) -> some View {
        HStack(spacing: AeroricSpace.m) {
            Text(title)
                .font(.system(size: AeroricType.secondary))
                .foregroundStyle(AeroricColor.textSecondary)
                .frame(width: 64, alignment: .leading)
            content()
            Spacer(minLength: 0)
        }
    }
}
