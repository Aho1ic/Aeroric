import AppKit
import AeroricProtocol
import SwiftUI

/// A12 (2026-11-14): the 自动化 page — rules that open a new session in a
/// project at set times or (2026-12-22) when something happens in it, each
/// with its 运行记录.
public struct SchedulePage: View {
    @Bindable var store: ScheduleStore
    let projects: [(id: String, name: String)]
    let agents: [AgentChoice]
    /// 2026-11-22: a project's Agent configurations that can start.
    let targets: (String) -> [RerunTarget]
    let loadTargets: (String) async -> Void
    let onOpenTask: (String) -> Void
    @State private var editing: LiveScheduleRule?
    @State private var expanded: Set<String> = []
    @State private var deleting: LiveScheduleRule?

    public init(store: ScheduleStore, projects: [(id: String, name: String)], agents: [AgentChoice],
                targets: @escaping (String) -> [RerunTarget] = { _ in [] },
                loadTargets: @escaping (String) async -> Void = { _ in },
                onOpenTask: @escaping (String) -> Void) {
        self.store = store
        self.projects = projects
        self.agents = agents
        self.targets = targets
        self.loadTargets = loadTargets
        self.onOpenTask = onOpenTask
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.m) {
            HStack(spacing: AeroricSpace.m) {
                Text("到点，或者项目里有会话做完、没跑成、有新提交时，开一个新会话，发你写好的提示词。")
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .lineLimit(2)
                Spacer(minLength: AeroricSpace.m)
                Button {
                    editing = LiveScheduleRule(projectId: projects.first?.id ?? "", agent: agents.first?.id ?? "")
                } label: {
                    Label("新建", systemImage: "plus")
                }
                .buttonStyle(AeroricCapsuleButtonStyle(.primary, compact: true))
                .fixedSize()
                .disabled(projects.isEmpty)
                .accessibilityIdentifier("schedule.new")
            }
            if let error = store.errorText {
                CapsuleErrorLine(error, identifier: "schedule.error") { store.errorText = nil }
            }
            if store.rules.isEmpty {
                ContentUnavailableView("还没有自动化规则", systemImage: "clock.arrow.circlepath",
                                       description: Text(projects.isEmpty ? "先打开一个项目。" : "比如每天早上看看昨晚的新提交，或者会话一做完就检查一遍。"))
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: AeroricSpace.s) {
                        ForEach(store.rules) { rule in row(rule) }
                    }
                }
                .scrollIndicators(.hidden)
            }
        }
        .padding(AeroricSpace.l)
        .frame(maxWidth: NativePanelGeometry.mainShell.readingColumnWidth, maxHeight: .infinity, alignment: .topLeading)
        .frame(maxWidth: .infinity)
        .windowTitle(WindowTitle("自动化", subtitle: store.rules.isEmpty ? nil : "\(store.rules.count) 条",
                                 systemImage: "clock.arrow.circlepath"))
        .task { await store.reload() }
        .sheet(item: $editing) { rule in
            ScheduleEditorSheet(store: store, rule: rule, projects: projects, agents: agents, targets: targets,
                                loadTargets: loadTargets) { editing = nil }
        }
        .confirmationDialog("删除这条规则？", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }),
                            presenting: deleting) { rule in
            Button("删除“\(rule.name)”和它的运行记录", role: .destructive) { Task { await store.delete(rule) } }
        }
        .accessibilityIdentifier("schedule.page")
    }

    private func projectName(_ id: String) -> String {
        projects.first { $0.id == id }?.name ?? "项目已移除"
    }

    private func agentName(_ id: String) -> String {
        agents.first { $0.id == id }?.title ?? id
    }

    @ViewBuilder private func row(_ rule: LiveScheduleRule) -> some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            HStack(spacing: AeroricSpace.m) {
                Toggle("", isOn: Binding(get: { rule.enabled }, set: { on in Task { await store.setEnabled(rule, on) } }))
                    .toggleStyle(CapsuleToggleStyle())
                    .labelsHidden()
                    .accessibilityIdentifier("schedule.enabled.\(rule.id)")
                VStack(alignment: .leading, spacing: 2) {
                    Text(rule.name).font(.system(size: AeroricType.body, weight: .medium)).lineLimit(1)
                    Text([ScheduleText.when(rule), projectName(rule.projectId),
                          ScheduleText.runner(rule, targets: targets(rule.projectId), agentName: agentName(rule.agent)),
                          rule.check == nil ? nil : "先检查", rule.activeHours.map { "仅 " + ScheduleText.hours($0) },
                          rule.whenBusy == "after" && rule.trigger != .newCommit ? "忙时补跑" : nil,
                          rule.permissionMode == "auto_edit" ? "自动编辑" : nil].compactMap { $0 }.joined(separator: " · "))
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textSecondary)
                        .lineLimit(1)
                }
                Spacer(minLength: AeroricSpace.m)
                if let next = ScheduleText.next(rule) {
                    Text(next)
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .lineLimit(1)
                        .fixedSize()
                }
                Button(store.running == rule.id ? "运行中…" : "立即运行") { Task { await store.runNow(rule); expanded.insert(rule.id) } }
                    .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                    .fixedSize()
                    .disabled(store.running != nil)
                    .help(rule.trigger == nil ? "不等时间，现在按规则跑一次（照样先检查）" : "不等有事发生，现在跑一次（照样先检查）")
                    .accessibilityIdentifier("schedule.runNow.\(rule.id)")
                Menu {
                    Button("编辑…") { editing = rule }
                    Button(expanded.contains(rule.id) ? "收起运行记录" : "运行记录") { toggleRuns(rule) }
                    Divider()
                    Button("删除…", role: .destructive) { deleting = rule }
                } label: {
                    Image(systemName: "ellipsis")
                }
                .menuStyle(.borderlessButton)
                .menuIndicator(.hidden)
                .fixedSize()
                .accessibilityIdentifier("schedule.menu.\(rule.id)")
            }
            if expanded.contains(rule.id) {
                runsList(rule)
            }
        }
        .padding(.horizontal, AeroricSpace.l)
        .padding(.vertical, AeroricSpace.s)
        .background(RoundedRectangle(cornerRadius: 17, style: .continuous).fill(AeroricColor.layer1))
        .accessibilityIdentifier("schedule.row.\(rule.id)")
    }

    private func toggleRuns(_ rule: LiveScheduleRule) {
        if expanded.remove(rule.id) == nil {
            expanded.insert(rule.id)
            Task { await store.loadRuns(rule) }
        }
    }

    @ViewBuilder private func runsList(_ rule: LiveScheduleRule) -> some View {
        let runs = store.runs[rule.id] ?? []
        if runs.isEmpty {
            Text("还没有运行过")
                .font(.system(size: AeroricType.caption))
                .foregroundStyle(AeroricColor.textTertiary)
                .padding(.leading, AeroricSpace.xl)
        }
        ForEach(runs.prefix(20)) { run in
            HStack(spacing: AeroricSpace.m) {
                Text(ScheduleText.date(run.atMs))
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .frame(width: 96, alignment: .leading)
                Text(ScheduleText.outcome(run))
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(ScheduleText.failed(run) ? AeroricColor.warning : AeroricColor.textSecondary)
                    .lineLimit(1)
                    .fixedSize()
                if let event = run.event { cause(event) }
                if let detail = ScheduleText.detail(run) {
                    Text(detail)
                        .font(AeroricType.mono(AeroricType.caption))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .help(detail)
                }
                Spacer(minLength: AeroricSpace.m)
                if let task = run.taskId, run.outcome == "started" {
                    Button("打开会话") { onOpenTask(task) }
                        .buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
                        .fixedSize()
                }
            }
            .padding(.leading, AeroricSpace.xl)
            .frame(minHeight: 26)
        }
    }

    /// What fired a run: one session opens at a click, several are a menu;
    /// commits are only told.
    @ViewBuilder private func cause(_ event: LiveScheduleEvent) -> some View {
        let words = Text(ScheduleText.cause(event))
            .font(.system(size: AeroricType.caption))
            .lineLimit(1)
        Group {
            if event.sessions.count > 1 {
                Menu {
                    ForEach(event.sessions) { session in
                        Button(session.title) { onOpenTask(session.taskId) }
                    }
                } label: {
                    words
                }
                .menuStyle(.borderlessButton)
                .menuIndicator(.hidden)
                .foregroundStyle(AeroricColor.accent)
            } else if let session = event.sessions.first {
                Button { onOpenTask(session.taskId) } label: { words }
                    .buttonStyle(.plain)
                    .foregroundStyle(AeroricColor.accent)
            } else {
                words.foregroundStyle(AeroricColor.textSecondary)
            }
        }
        .fixedSize()
        .help(ScheduleText.causeHelp(event))
        .accessibilityIdentifier("schedule.run.cause")
    }
}

/// A12: 新建 / 编辑 a rule.
struct ScheduleEditorSheet: View {
    let store: ScheduleStore
    let projects: [(id: String, name: String)]
    let agents: [AgentChoice]
    let targets: (String) -> [RerunTarget]
    let loadTargets: (String) async -> Void
    let onClose: () -> Void
    @State private var draft: LiveScheduleRule
    @State private var kind: Kind
    @State private var time: Date
    @State private var day: Date
    @State private var weekdays: Set<Int>
    @State private var hours: Int
    @State private var check: String
    /// E16: the result structure as JSON text; empty asks for none.
    @State private var resultSchema: String
    @State private var limitHours: Bool
    @State private var hoursStart: Date
    @State private var hoursEnd: Date
    /// 前置检查 and 结果结构, open when the rule uses either.
    @State private var showsAdvanced: Bool
    @State private var appliedTemplate: String?
    @State private var contentHeight: CGFloat = 600

    enum Kind: Hashable { case once, daily, weekly, every }
    /// 按时间, or what has to happen.
    static var triggers: [CapsuleSlider<LiveScheduleTrigger?>.Segment] {
        var segments = [CapsuleSlider<LiveScheduleTrigger?>.Segment(value: nil, title: "按时间")]
        for trigger in LiveScheduleTrigger.allCases {
            segments.append(.init(value: trigger, title: ScheduleText.trigger(trigger)))
        }
        return segments
    }
    static let intervals = [1, 2, 4, 6, 12, 24]

    init(store: ScheduleStore, rule: LiveScheduleRule, projects: [(id: String, name: String)], agents: [AgentChoice],
         targets: @escaping (String) -> [RerunTarget] = { _ in [] },
         loadTargets: @escaping (String) async -> Void = { _ in },
         onClose: @escaping () -> Void) {
        self.store = store
        self.projects = projects
        self.agents = agents
        self.targets = targets
        self.loadTargets = loadTargets
        self.onClose = onClose
        _draft = State(initialValue: rule)
        _check = State(initialValue: rule.check ?? "")
        _resultSchema = State(initialValue: rule.resultSchema.map(ScheduleText.pretty) ?? "")
        _showsAdvanced = State(initialValue: rule.check != nil || rule.resultSchema != nil)
        let calendar = Calendar.current
        let today = calendar.startOfDay(for: Date())
        func at(_ minute: Int) -> Date { today.addingTimeInterval(Double(minute * 60)) }
        _limitHours = State(initialValue: rule.activeHours != nil)
        _hoursStart = State(initialValue: at(rule.activeHours?.start ?? 9 * 60))
        _hoursEnd = State(initialValue: at(rule.activeHours?.end ?? 18 * 60))
        // With a trigger its times say nothing; the controls start as a new
        // rule's, for a switch back to them.
        let times: LiveScheduleRepeat = rule.trigger == nil ? rule.repeatRule : .daily(minute: 9 * 60)
        switch times {
        case let .once(atMs):
            let date = Date(timeIntervalSince1970: Double(atMs) / 1000)
            _kind = State(initialValue: .once)
            _time = State(initialValue: date)
            _day = State(initialValue: date)
            _weekdays = State(initialValue: [1, 2, 3, 4, 5])
            _hours = State(initialValue: 6)
        case let .daily(minute):
            _kind = State(initialValue: .daily)
            _time = State(initialValue: at(minute))
            _day = State(initialValue: Date())
            _weekdays = State(initialValue: [1, 2, 3, 4, 5])
            _hours = State(initialValue: 6)
        case let .weekly(days, minute):
            _kind = State(initialValue: .weekly)
            _time = State(initialValue: at(minute))
            _day = State(initialValue: Date())
            _weekdays = State(initialValue: Set(days))
            _hours = State(initialValue: 6)
        case let .every(h, _):
            _kind = State(initialValue: .every)
            _time = State(initialValue: at(9 * 60))
            _day = State(initialValue: Date())
            _weekdays = State(initialValue: [1, 2, 3, 4, 5])
            _hours = State(initialValue: h)
        }
    }

    /// 2026-12-10 (user: hard to read): four labelled cards — 做什么, 谁来做,
    /// 什么时候, 高级 (folded unless used) — with the rules behind ⓘ instead of
    /// grey paragraphs; templates wrap instead of running off the edge.
    /// 2026-12-10 (user: the sheet runs off the screen): the title and the
    /// buttons stay put; what is between scrolls once it is taller than the
    /// screen allows.
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(draft.id.isEmpty ? "新建规则" : "编辑规则")
                .font(.system(size: AeroricType.headline, weight: .semibold))
                .padding([.horizontal, .top], AeroricSpace.xl)
                .padding(.bottom, AeroricSpace.m)
            ScrollView {
                VStack(alignment: .leading, spacing: AeroricSpace.l) {
                    if draft.id.isEmpty { templates }
                    section("做什么") {
                        SheetCard {
                            TextField("名字，比如：早上看新提交", text: $draft.name)
                                .textFieldStyle(.plain)
                                .font(.system(size: AeroricType.body + 1, weight: .semibold))
                                .accessibilityIdentifier("schedule.edit.name")
                            Divider().opacity(0.6)
                            ZStack(alignment: .topLeading) {
                                if draft.prompt.isEmpty {
                                    Text("提示词：要 Agent 做什么")
                                        .font(.system(size: AeroricType.secondary))
                                        .foregroundStyle(AeroricColor.textTertiary)
                                        .padding(.horizontal, 5)
                                        .allowsHitTesting(false)
                                        .accessibilityHidden(true)
                                }
                                SteadyTextEditor(text: $draft.prompt, fontSize: AeroricType.secondary, identifier: "schedule.edit.prompt")
                            }
                            .frame(height: 84)
                        }
                    }
                    section("谁来做") {
                        SheetCard(padding: AeroricSpace.m) {
                            WorkFlow(spacing: AeroricSpace.s) {
                                chip {
                                    CapsulePicker(title: projects.first { $0.id == draft.projectId }?.name ?? "选一个项目",
                                                  systemImage: "folder") {
                                        ForEach(projects, id: \.id) { project in
                                            Button(project.name) { draft.projectId = project.id }
                                        }
                                    }
                                }
                                .accessibilityIdentifier("schedule.edit.project")
                                chip {
                                    CapsulePicker(title: agents.first { $0.id == draft.agent }?.title ?? "选一个 Agent",
                                                  systemImage: "cpu") {
                                        ForEach(agents) { agent in
                                            Button(agent.title) {
                                                // Another Agent: a configuration of the last one goes.
                                                if agent.id != draft.agent, draft.configurationId != nil {
                                                    draft.configurationId = nil
                                                    draft.model = nil
                                                }
                                                draft.agent = agent.id
                                            }
                                        }
                                    }
                                }
                                .accessibilityIdentifier("schedule.edit.agent")
                                configurationChips
                            }
                        }
                    }
                    section("什么时候", info: SheetInfoButton(title: "什么时候会运行", lines: Self.rules(draft.trigger),
                                                          identifier: "schedule.edit.when.info")) {
                        SheetCard {
                            CapsuleSlider(selection: Binding(get: { draft.trigger }, set: pick), groupTitle: "什么时候",
                                          mode: .titleOnly, identifier: "schedule.edit.trigger", fill: true,
                                          segments: Self.triggers)
                            if let trigger = draft.trigger {
                                Text(ScheduleText.explains(trigger))
                                    .font(.system(size: AeroricType.caption))
                                    .foregroundStyle(AeroricColor.textSecondary)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .accessibilityIdentifier("schedule.edit.trigger.explains")
                            } else {
                                line("重复") {
                                    CapsuleSlider(selection: $kind, groupTitle: "重复方式", mode: .titleOnly, segments: [
                                        .init(value: .once, title: "一次"), .init(value: .daily, title: "每天"),
                                        .init(value: .weekly, title: "每周"), .init(value: .every, title: "间隔"),
                                    ])
                                    .fixedSize()
                                }
                                timeControls
                            }
                            Divider().opacity(0.6)
                            // Commits come up while its session is not over only when it
                            // waits for an answer; they are always kept for later.
                            if draft.trigger != .newCommit {
                                line("还在跑时") {
                                    CapsuleSlider(selection: $draft.whenBusy, groupTitle: "上一次还在跑时", mode: .titleOnly, segments: [
                                        .init(value: "skip", title: "跳过"), .init(value: "after", title: "结束后补一次"),
                                    ])
                                    .fixedSize()
                                }
                            }
                            line("权限") {
                                CapsuleSlider(selection: Binding(get: { draft.permissionMode ?? "ask" },
                                                                 set: { draft.permissionMode = $0 == "ask" ? nil : $0 }),
                                              groupTitle: "会话的权限", mode: .titleOnly, segments: [
                                    .init(value: "ask", title: "每次询问"), .init(value: "auto_edit", title: "自动编辑"),
                                ])
                                .fixedSize()
                            }
                            line("只在这段时间") {
                                if limitHours {
                                    ScheduleTimeField(time: $hoursStart, identifier: "schedule.edit.hours.start")
                                    Text("到").foregroundStyle(AeroricColor.textSecondary)
                                    ScheduleTimeField(time: $hoursEnd, identifier: "schedule.edit.hours.end")
                                }
                                Toggle("只在这段时间运行", isOn: $limitHours)
                                    .toggleStyle(.switch)
                                    .controlSize(.small)
                                    .labelsHidden()
                                    .accessibilityIdentifier("schedule.edit.hours")
                            }
                        }
                    }
                    advanced
                    if let error = store.errorText {
                        CapsuleErrorLine(error, identifier: "schedule.edit.error") { store.errorText = nil }
                    }
                }
                .padding(.horizontal, AeroricSpace.xl)
                .padding(.bottom, AeroricSpace.m)
                .background {
                    GeometryReader { geometry in
                        Color.clear.preference(key: SheetContentHeight.self, value: geometry.size.height)
                    }
                }
            }
            .frame(height: min(max(contentHeight, 120), Self.bodyLimit))
            .onPreferenceChange(SheetContentHeight.self) { contentHeight = $0 }
            .overlay(alignment: .bottom) {
                if contentHeight > Self.bodyLimit { Divider().opacity(0.6) }
            }
            HStack {
                Spacer()
                Button("取消", action: onClose)
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted))
                    .keyboardShortcut(.cancelAction)
                Button("保存") {
                    SteadyTextEditor.finishComposing()
                    Task {
                        store.errorText = nil
                        switch ScheduleText.schema(from: resultSchema) {
                        case let .failure(error):
                            store.errorText = error.message
                        case let .success(schema):
                            var rule = built
                            rule.resultSchema = schema
                            if await store.save(rule) { onClose() }
                        }
                    }
                }
                .buttonStyle(AeroricCapsuleButtonStyle(.primary))
                .keyboardShortcut(.defaultAction)
                .accessibilityIdentifier("schedule.edit.save")
            }
            .padding(.horizontal, AeroricSpace.xl)
            .padding(.vertical, AeroricSpace.l)
        }
        .frame(width: 540)
        .task(id: draft.projectId) { await loadTargets(draft.projectId) }
    }

    /// 按事件触发: a new rule that waits for events starts with 结束后补一次 —
    /// skipping loses what happens while it runs, a time comes again.
    private func pick(_ trigger: LiveScheduleTrigger?) {
        if draft.id.isEmpty, (draft.trigger == nil) != (trigger == nil) {
            draft.whenBusy = trigger == nil ? "skip" : "after"
        }
        draft.trigger = trigger
    }

    /// The rules behind ⓘ, for times or for events.
    static func rules(_ trigger: LiveScheduleTrigger?) -> [String] {
        let always = [
            "需要审批时会话停下来，进“任务 › 要你处理”",
            "“自动编辑”改文件不问，执行命令前问",
        ]
        guard let trigger else {
            return always + [
                "每条每天最多开 24 个会话",
                "错过的时间只补最近一次",
                "不在时段里的时间，推迟到下一段开始时补一次",
                "“立即运行”不受时段限制",
            ]
        }
        return always + (trigger == .newCommit ? [
            "自动化开的会话在跑时，提交都不算，你自己的也略过；它等你审批时照算",
        ] : [
            "自动化、委派、审查和讨论开的会话不算；交办的待办算",
            "还有后台命令或子 Agent 在跑的会话，跑完再算，最多等半小时",
        ]) + [
            "几件事一起发生，只开一个会话，都告诉它",
            "不在时段里、额度用完、每天超过 24 个会话时，攒到能跑时一起补一次",
            "“立即运行”不受时段限制，也不会用掉等着的事",
        ]
    }

    /// The most the middle of the sheet takes: the screen less room for the
    /// title, the buttons and the window around it.
    static var bodyLimit: CGFloat {
        max(360, (NSScreen.main?.visibleFrame.height ?? 900) - 240)
    }

    /// A card's small heading, with an optional ⓘ.
    private func section(_ title: String, info: SheetInfoButton? = nil,
                         @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            HStack(spacing: AeroricSpace.xs) {
                Text(title)
                    .font(.system(size: AeroricType.caption, weight: .medium))
                    .foregroundStyle(AeroricColor.textSecondary)
                if let info { info }
            }
            .padding(.leading, AeroricSpace.xs)
            content()
        }
    }

    /// A line inside a card: what it sets on the left, the control on the right.
    private func line(_ title: String, @ViewBuilder content: () -> some View) -> some View {
        HStack(spacing: AeroricSpace.m) {
            Text(title)
                .font(.system(size: AeroricType.secondary))
                .foregroundStyle(AeroricColor.text)
            Spacer(minLength: AeroricSpace.m)
            content()
        }
        .frame(minHeight: 28)
    }

    /// A picker in a white capsule, inside the grey card.
    private func chip(@ViewBuilder _ content: () -> some View) -> some View {
        content()
            .padding(.horizontal, AeroricSpace.xxs)
            .frame(height: 28)
            .background(WorkLook.cardFill, in: Capsule(style: .continuous))
            .fixedSize()
    }

    /// 前置检查 and 结果结构: folded until opened or used.
    private var advanced: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            Button {
                withAnimation(.easeOut(duration: 0.15)) { showsAdvanced.toggle() }
            } label: {
                HStack(spacing: AeroricSpace.xs) {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .semibold))
                        .rotationEffect(.degrees(showsAdvanced ? 90 : 0))
                    Text("前置检查和结果结构")
                    Text("可选").foregroundStyle(AeroricColor.textTertiary)
                }
                .font(.system(size: AeroricType.caption, weight: .medium))
                .foregroundStyle(AeroricColor.textSecondary)
                .padding(.leading, AeroricSpace.xs)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("schedule.edit.advanced")
            if showsAdvanced {
                SheetCard {
                    HStack(spacing: AeroricSpace.m) {
                        Image(systemName: "terminal").foregroundStyle(AeroricColor.textTertiary)
                        TextField("前置检查命令", text: $check)
                            .textFieldStyle(.plain)
                            .font(.system(size: AeroricType.secondary, design: check.isEmpty ? .default : .monospaced))
                            .accessibilityIdentifier("schedule.edit.check")
                        SheetInfoButton(title: "前置检查", lines: [
                            "在项目目录里用你的登录 shell 运行",
                            "30 秒内退出码为 0 才开会话；不为 0 就不唤醒模型",
                            "输出的前 2000 字附在提示词后面",
                            "例如 git fetch -q && git log HEAD..@{u} --oneline | grep .",
                        ], identifier: "schedule.edit.check.info")
                    }
                    Divider().opacity(0.6)
                    HStack(spacing: AeroricSpace.m) {
                        Image(systemName: "curlybraces").foregroundStyle(AeroricColor.textTertiary)
                        Text("结果结构").font(.system(size: AeroricType.secondary))
                        Spacer(minLength: 0)
                        SheetInfoButton(title: "结果结构", lines: [
                            "填一个 JSON Schema，例如 {\"type\": \"object\", \"required\": [\"status\"]}",
                            "Agent 要在最后一条回复里用 json 代码块交出结果",
                            "会话结束后检查，不合格或没给，这次运行记为失败",
                            "支持 type、properties、required、additionalProperties: false、items、enum",
                        ], identifier: "schedule.edit.result-schema.info")
                    }
                    ZStack(alignment: .topLeading) {
                        if resultSchema.isEmpty {
                            Text("JSON Schema")
                                .font(.system(size: AeroricType.caption, design: .monospaced))
                                .foregroundStyle(AeroricColor.textTertiary)
                                .padding(.horizontal, 5)
                                .allowsHitTesting(false)
                                .accessibilityHidden(true)
                        }
                        SteadyTextEditor(text: $resultSchema, fontSize: AeroricType.caption, monospaced: true,
                                         label: "结果结构", identifier: "schedule.edit.result-schema")
                    }
                    .padding(AeroricSpace.s)
                    .frame(height: 72)
                    .background(WorkLook.cardFill, in: AeroricRadius.shape(12))
                }
                .transition(.opacity)
            }
        }
    }

    /// 2026-11-22: the project's Agent configurations; picking one names
    /// the Agent, and its models are offered.
    @ViewBuilder private var configurationChips: some View {
        let configurations = targets(draft.projectId)
        let picked = configurations.first { $0.id == draft.configurationId }
        if !configurations.isEmpty || draft.configurationId != nil {
            chip {
                CapsulePicker(title: draft.configurationId.map { ScheduleText.configuration($0, targets: configurations) }
                                  ?? "不用配置（Agent 自己的登录）",
                              systemImage: "slider.horizontal.3") {
                    Button("不用配置（Agent 自己的登录）") {
                        draft.configurationId = nil
                        draft.model = nil
                    }
                    if !configurations.isEmpty { Divider() }
                    ForEach(configurations) { target in
                        Button(RerunText.title(target, among: configurations)) {
                            draft.configurationId = target.id
                            draft.agent = target.agent
                            draft.model = target.models.first
                        }
                    }
                }
            }
            .accessibilityIdentifier("schedule.edit.configuration")
            if let picked, !picked.models.isEmpty {
                chip {
                    CapsulePicker(title: draft.model ?? "默认模型", systemImage: "sparkles") {
                        ForEach(picked.models, id: \.self) { name in
                            Button(name) { draft.model = name }
                        }
                    }
                }
                .accessibilityIdentifier("schedule.edit.model")
            }
        }
    }

    /// 2026-11-14 常用模板: fills the draft, all of it editable.
    /// 2026-12-10 (user: lay the two rows out again): an even grid of
    /// small tiles, four to a row, under its own heading; the one applied
    /// stays marked.
    private var templates: some View {
        section("从模板开始") {
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: AeroricSpace.s), count: 4),
                      spacing: AeroricSpace.s) {
                ForEach(ScheduleTemplate.all) { template in
                    let picked = template.id == appliedTemplate
                    Button { apply(template) } label: {
                        HStack(spacing: AeroricSpace.s) {
                            Image(systemName: template.systemImage)
                                .font(.system(size: 11, weight: .medium))
                                .foregroundStyle(picked ? AeroricColor.accent : AeroricColor.textSecondary)
                                .frame(width: 14)
                            Text(template.name)
                                .lineLimit(1)
                                .minimumScaleFactor(0.85)
                            Spacer(minLength: 0)
                        }
                        .font(.system(size: AeroricType.caption, weight: .medium))
                        .foregroundStyle(picked ? AeroricColor.text : AeroricColor.textSecondary)
                        .padding(.horizontal, AeroricSpace.m)
                        .frame(height: 30)
                        .frame(maxWidth: .infinity)
                        .background(picked ? AeroricColor.selection : WorkLook.fieldFill,
                                    in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                        .contentShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .help(template.prompt)
                    .accessibilityLabel("模板：\(template.name)")
                    .accessibilityAddTraits(picked ? .isSelected : [])
                    .accessibilityIdentifier("schedule.template.\(template.id)")
                }
            }
        }
    }

    private func apply(_ template: ScheduleTemplate) {
        appliedTemplate = template.id
        let today = Calendar.current.startOfDay(for: Date())
        func at(_ minute: Int) -> Date { today.addingTimeInterval(Double(minute * 60)) }
        draft.name = template.name
        draft.prompt = template.prompt
        check = template.check ?? ""
        if template.check != nil { showsAdvanced = true }
        draft.permissionMode = template.permissionMode
        pick(template.trigger)
        switch template.repeatRule {
        case let .once(atMs):
            kind = .once
            day = Date(timeIntervalSince1970: Double(atMs) / 1000)
        case let .daily(minute):
            kind = .daily
            time = at(minute)
        case let .weekly(days, minute):
            kind = .weekly
            weekdays = Set(days)
            time = at(minute)
        case let .every(h, _):
            kind = .every
            hours = h
            draft.repeatRule = .every(hours: h, fromMs: UInt64(Date().timeIntervalSince1970 * 1000))
        }
    }

    /// 2026-12-10 (user): the system's own date and time controls — a
    /// date opens the calendar, a time is typed — and weekdays as round
    /// chips that read in light mode too.
    @ViewBuilder private var timeControls: some View {
        switch kind {
        case .once:
            line("日期") { ScheduleDateButton(date: $day) }
            line("时间") { ScheduleTimeField(time: $day, identifier: "schedule.edit.time") }
        case .daily:
            line("时间") { ScheduleTimeField(time: $time, identifier: "schedule.edit.time") }
        case .weekly:
            line("周几") {
                HStack(spacing: AeroricSpace.xs) {
                    ForEach(1...7, id: \.self) { day in
                        WeekdayChip(title: ScheduleText.weekdayNames[day - 1], on: weekdays.contains(day)) {
                            if weekdays.contains(day) { weekdays.remove(day) } else { weekdays.insert(day) }
                        }
                    }
                }
            }
            line("时间") { ScheduleTimeField(time: $time, identifier: "schedule.edit.time") }
        case .every:
            line("间隔") {
                CapsuleSlider(selection: $hours, groupTitle: "间隔", mode: .titleOnly,
                              segments: Self.intervals.map { .init(value: $0, title: $0 == 24 ? "1 天" : "\($0) 小时") })
                    .fixedSize()
            }
        }
    }

    /// The draft with its times taken from the controls.
    private var built: LiveScheduleRule {
        var rule = draft
        let parts = Calendar.current.dateComponents([.hour, .minute], from: time)
        let minute = (parts.hour ?? 9) * 60 + (parts.minute ?? 0)
        rule.repeatRule = switch kind {
        case .once: .once(atMs: UInt64(day.timeIntervalSince1970 * 1000))
        case .daily: .daily(minute: minute)
        case .weekly: .weekly(weekdays: weekdays.sorted(), minute: minute)
        case .every:
            if case let .every(_, from) = draft.repeatRule {
                .every(hours: hours, fromMs: from)
            } else {
                .every(hours: hours, fromMs: UInt64(Date().timeIntervalSince1970 * 1000))
            }
        }
        // Not offered for commits; what was put off is kept, never skipped.
        if rule.trigger == .newCommit { rule.whenBusy = "after" }
        let trimmed = check.trimmingCharacters(in: .whitespacesAndNewlines)
        rule.check = trimmed.isEmpty ? nil : trimmed
        rule.activeHours = limitHours ? LiveActiveHours(start: Self.minute(hoursStart), end: Self.minute(hoursEnd)) : nil
        return rule
    }

    private static func minute(_ date: Date) -> Int {
        let parts = Calendar.current.dateComponents([.hour, .minute], from: date)
        return (parts.hour ?? 0) * 60 + (parts.minute ?? 0)
    }
}

/// A time typed with the keyboard: the system's text-field date picker
/// (click an hour or a minute and type, ↑/↓ to step), no stepper arrows.
struct ScheduleTimeField: View {
    @Binding var time: Date
    let identifier: String

    var body: some View {
        DatePicker("时间", selection: $time, displayedComponents: .hourAndMinute)
            .datePickerStyle(.field)
            .labelsHidden()
            .font(.system(size: AeroricType.secondary).monospacedDigit())
            .fixedSize()
            .padding(.horizontal, AeroricSpace.m)
            .frame(height: 26)
            .background(WorkLook.cardFill, in: Capsule(style: .continuous))
            .accessibilityIdentifier(identifier)
    }
}

/// A date as a capsule; clicking it opens the system calendar.
struct ScheduleDateButton: View {
    @Binding var date: Date
    @State private var open = false

    var body: some View {
        Button { open.toggle() } label: {
            Label(date.formatted(.dateTime.year().month().day().weekday(.abbreviated).locale(Locale(identifier: "zh_CN"))),
                  systemImage: "calendar")
                .labelStyle(.titleAndIcon)
                .font(.system(size: AeroricType.secondary))
                .foregroundStyle(AeroricColor.text)
                .padding(.horizontal, AeroricSpace.m)
                .frame(height: 26)
                .background(WorkLook.cardFill, in: Capsule(style: .continuous))
                .contentShape(Capsule(style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityLabel("日期")
        .accessibilityIdentifier("schedule.edit.date")
        .popover(isPresented: $open, arrowEdge: .bottom) {
            // 2026-12-10: our own month grid. The system's graphical picker
            // drew a focus ring in the system accent (a purple rim) and set
            // the selected day off the middle of its highlight.
            MonthCalendar(date: $date, from: Calendar.current.startOfDay(for: Date())) { open = false }
                .padding(AeroricSpace.l)
        }
    }
}

/// One day of the week: filled with the accent when on, a white circle
/// with a hairline when off — both read on the light card.
struct WeekdayChip: View {
    let title: String
    let on: Bool
    let toggle: () -> Void

    var body: some View {
        Button(action: toggle) {
            Text(title)
                .font(.system(size: AeroricType.caption, weight: on ? .semibold : .regular))
                .foregroundStyle(on ? AeroricColor.onAccent : AeroricColor.text)
                .frame(width: 26, height: 26)
                .background(Circle().fill(on ? AeroricColor.accent : WorkLook.cardFill))
                .overlay(Circle().strokeBorder(on ? Color.clear : AeroricColor.separator2, lineWidth: 1))
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("周\(title)")
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}

/// A month of days to pick one from, in the manner of Calendar and
/// Reminders: the month and arrows on top, 一…日 under it, each day centred
/// in a circle; the picked day filled with the accent, today in accent
/// text. Picking keeps the time of `date`.
struct MonthCalendar: View {
    @Binding var date: Date
    /// No day before this can be picked.
    let from: Date
    let onPick: () -> Void
    @State private var month: Date = .now
    private let calendar: Calendar = {
        var calendar = Calendar(identifier: .gregorian)
        calendar.locale = Locale(identifier: "zh_CN")
        calendar.firstWeekday = 2
        return calendar
    }()

    /// The days shown for the month holding `month`: blanks (nil) before
    /// the first, so it falls under its weekday (Monday first).
    static func days(of month: Date, in calendar: Calendar) -> [Date?] {
        guard let interval = calendar.dateInterval(of: .month, for: month),
              let count = calendar.range(of: .day, in: .month, for: month)?.count else { return [] }
        let weekday = calendar.component(.weekday, from: interval.start)
        let lead = (weekday - calendar.firstWeekday + 7) % 7
        return Array(repeating: nil, count: lead)
            + (0..<count).compactMap { calendar.date(byAdding: .day, value: $0, to: interval.start) }
    }

    var body: some View {
        VStack(spacing: AeroricSpace.s) {
            HStack {
                Text(month.formatted(.dateTime.year().month(.wide).locale(Locale(identifier: "zh_CN"))))
                    .font(.system(size: AeroricType.body, weight: .semibold))
                Spacer()
                arrow("chevron.left", by: -1, label: "上个月")
                Button("今天") { month = .now }
                    .buttonStyle(.plain)
                    .font(.system(size: AeroricType.caption, weight: .medium))
                    .foregroundStyle(AeroricColor.accent)
                arrow("chevron.right", by: 1, label: "下个月")
            }
            .padding(.horizontal, 2)
            let columns = Array(repeating: GridItem(.fixed(30), spacing: 2), count: 7)
            LazyVGrid(columns: columns, spacing: 2) {
                ForEach(["一", "二", "三", "四", "五", "六", "日"], id: \.self) { name in
                    Text(name)
                        .font(.system(size: AeroricType.caption, weight: .medium))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .frame(width: 30, height: 20)
                }
                ForEach(Array(Self.days(of: month, in: calendar).enumerated()), id: \.offset) { _, day in
                    if let day { cell(day) } else { Color.clear.frame(width: 30, height: 30) }
                }
            }
        }
        .frame(width: 7 * 30 + 6 * 2)
        .onAppear { month = date }
    }

    private func arrow(_ image: String, by step: Int, label: String) -> some View {
        Button {
            month = calendar.date(byAdding: .month, value: step, to: month) ?? month
        } label: {
            Image(systemName: image)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(AeroricColor.textSecondary)
                .frame(width: 24, height: 24)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }

    private func cell(_ day: Date) -> some View {
        let picked = calendar.isDate(day, inSameDayAs: date)
        let today = calendar.isDateInToday(day)
        let allowed = day >= calendar.startOfDay(for: from)
        return Button {
            let time = calendar.dateComponents([.hour, .minute], from: date)
            date = calendar.date(bySettingHour: time.hour ?? 9, minute: time.minute ?? 0, second: 0, of: day) ?? day
            onPick()
        } label: {
            Text("\(calendar.component(.day, from: day))")
                .font(.system(size: AeroricType.secondary, weight: picked || today ? .semibold : .regular)
                    .monospacedDigit())
                .foregroundStyle(picked ? AeroricColor.onAccent
                    : !allowed ? AeroricColor.textTertiary.opacity(0.6)
                    : today ? AeroricColor.accent : AeroricColor.text)
                .frame(width: 28, height: 28)
                .background(Circle().fill(picked ? AeroricColor.accent : .clear))
                .frame(width: 30, height: 30)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .disabled(!allowed)
        .accessibilityLabel(day.formatted(.dateTime.month().day().weekday(.wide).locale(Locale(identifier: "zh_CN"))))
        .accessibilityAddTraits(picked ? .isSelected : [])
    }
}

/// The height of a sheet's scrolling middle.
struct SheetContentHeight: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}
