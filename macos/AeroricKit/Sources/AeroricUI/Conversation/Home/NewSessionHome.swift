import AeroricProtocol
import SwiftUI
import AppKit

/// New-session home (Q12): the Propel motto, the floating composer with the
/// host-sourced pickers, and the scenario tabs with recipe cards right below
/// it, the whole group centred in the window. Every action is injected; this view cannot discover profiles,
/// start agents or send on its own.
public struct NewSessionHome: View {
    @Binding private var draft: NewSessionDraft
    private let projectID: String?
    private let projects: [TaskStore.ProjectEntry]
    private let configurations: [SessionConfiguration]
    private let blockingReasons: [String]
    private let onOpenProjectDraft: (String) -> Void
    private let onSubmit: () -> Void
    private let onCheckSubmission: () -> Void
    /// D: the project's branches (nil when it is not a git repository).
    private let branches: BranchList?
    private let onSwitchBranch: (String) -> Void
    /// Settings → Agents → 新会话默认 Harness.
    private let preferredHarness: String
    /// R1-3a: each family's capability table and the logins agents refused.
    private let capabilities: [String: LiveCapabilities]
    private let expiredLogins: [ExpiredLogin]
    @State private var loginHelp: ExpiredLogin?
    /// 2026-11-12: the configurations a discussion member can use, and how
    /// to start one (an error or nil).
    private let discussionTargets: [RerunTarget]
    private let onStartDiscussion: ((LiveDiscussionStart) async -> String?)?
    /// 2026-11-13: members to start a discussion with (围绕这份稿子讨论);
    /// taken once, then `onPrefillTaken`.
    private let discussionPrefill: DiscussionPrefill?
    private let onPrefillTaken: () -> Void
    @State private var discussing = false
    @State private var members: [LiveDiscussionChoice] = []
    @State private var moderator = 0
    @State private var rounds = DiscussionText.defaultRounds
    @State private var anonymous = false
    @State private var format: DiscussionText.FormatChoice = .auto
    @State private var revisions = DiscussionText.defaultRevisions
    @State private var requirements = DiscussionText.defaultRequirements
    @State private var discussionError: String?
    @State private var startingDiscussion = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public struct BranchList: Equatable, Sendable {
        public var current: String?
        public var names: [String]
        public init(current: String?, names: [String]) { self.current = current; self.names = names }
    }

    private let choices: ConfigurationChoices
    @State private var scenario: Scenario = .build
    @State private var showingRecipes = false
    @Environment(BuiltinSkillBook.self) private var skillBook: BuiltinSkillBook?
    @State private var pendingRecipe: ScenarioRecipe?
    @State private var focusRequest = 0
    @State private var selectingAttachment = false

    public static let heading = PropelMotto.text
    static let columnWidth: CGFloat = 760

    public init(draft: Binding<NewSessionDraft>, projectID: String?, projects: [TaskStore.ProjectEntry],
                configurations: [SessionConfiguration], blockingReasons: [String],
                onOpenProjectDraft: @escaping (String) -> Void,
                onSubmit: @escaping () -> Void, onCheckSubmission: @escaping () -> Void,
                branches: BranchList? = nil, onSwitchBranch: @escaping (String) -> Void = { _ in },
                preferredHarness: String = "codex",
                capabilities: [String: LiveCapabilities] = [:], expiredLogins: [ExpiredLogin] = [],
                discussionTargets: [RerunTarget] = [],
                onStartDiscussion: ((LiveDiscussionStart) async -> String?)? = nil,
                discussionPrefill: DiscussionPrefill? = nil, onPrefillTaken: @escaping () -> Void = {},
                choices: ConfigurationChoices = .shared) {
        self.choices = choices
        _draft = draft
        self.projectID = projectID
        self.projects = projects
        self.configurations = configurations
        self.blockingReasons = blockingReasons
        self.onOpenProjectDraft = onOpenProjectDraft
        self.onSubmit = onSubmit
        self.onCheckSubmission = onCheckSubmission
        self.branches = branches
        self.onSwitchBranch = onSwitchBranch
        self.preferredHarness = preferredHarness
        self.capabilities = capabilities
        self.expiredLogins = expiredLogins
        self.discussionTargets = discussionTargets
        self.onStartDiscussion = onStartDiscussion
        self.discussionPrefill = discussionPrefill
        self.onPrefillTaken = onPrefillTaken
    }

    /// R1-3a: the selected harness and Agent config on this Mac, when its
    /// login was refused (an own login matches only an own login).
    private var expiredLogin: ExpiredLogin? {
        NewSessionLayout.expiredLogin(expiredLogins, harness: harness, configID: draft.configurationID)
    }

    private var availability: [String: Bool] { NewSessionLayout.availability(configurations) }

    /// The slider's harness: the draft's when it has one in the slider, else the default.
    private var harness: String {
        let chosen = draft.selectedHarness
        if NewSessionLayout.harnessOrder.contains(chosen), draft.configurationID != nil || availability[chosen] == true {
            return chosen
        }
        return NewSessionLayout.defaultHarness(preferred: preferredHarness, availability: availability)
    }

    /// 1123: the choices made so far carry over in the new harness's terms
    /// (`NewSessionDraft.switchHarness`).
    private func selectHarness(_ value: String) {
        guard draft.isEditable else { return }
        var next = draft
        let model = next.task.model
        next.switchHarness(value, configurations: configurations)
        if let target = ComposerPickerOptions.selectedConfiguration(configurations, draft: next) {
            // The model did not carry over: the one remembered for this entry.
            if next.task.model != model { next.pick(target, choices: choices) } else { next.complete(target, choices: choices) }
        }
        draft = next
    }

    /// 2026-12-08: what was picked here comes back with the configuration.
    private func choose(_ change: (inout NewSessionDraft) -> Void) {
        var next = draft
        change(&next)
        draft = next
        choices.note(next, in: configurations)
    }

    /// A fresh draft gets the default harness and its first usable entry; a
    /// choice the user made is never replaced, only moved to its entry's
    /// newer version.
    private func adoptDefaults() {
        guard draft.isEditable, !configurations.isEmpty else { return }
        guard draft.configurationID == nil else {
            var next = draft
            next.refresh(from: configurations)
            if let current = ComposerPickerOptions.selectedConfiguration(configurations, draft: next) {
                next.complete(current, choices: choices)
            }
            if next != draft { draft = next }
            return
        }
        selectHarness(NewSessionLayout.defaultHarness(preferred: preferredHarness, availability: availability))
    }

    private var project: TaskStore.ProjectEntry? { projects.first { $0.id == projectID } }
    private var selected: SessionConfiguration? {
        ComposerPickerOptions.selectedConfiguration(configurations, draft: draft)
    }

    public var body: some View {
        GeometryReader { viewport in
            ScrollView {
                VStack(spacing: 0) {
                    // 2026-10-28 (第五轮): motto, the row above the input, the
                    // input and the scenarios move as one group, centred a
                    // little above the middle of the window.
                    // Owner 2026-12-09: the motto and what is above it stay as
                    // they were (no characters here).
                    PropelMotto().padding(.bottom, AeroricSpace.huge)

                    aboveComposer.padding(.bottom, AeroricSpace.s)
                    composer
                    if discussing {
                        DiscussionSetup(targets: discussionTargets, capabilities: capabilities,
                                        preferredHarness: harness, members: $members,
                                        moderator: $moderator, rounds: $rounds, anonymous: $anonymous,
                                        topic: draft.task.prompt, format: $format, revisions: $revisions,
                                        requirements: $requirements,
                                        isEditable: draft.isEditable && !startingDiscussion)
                            .padding(.top, AeroricSpace.m)
                            .transition(modeTransition(.offset(y: -AeroricSpace.l)))
                    }
                    status.padding(.top, AeroricSpace.m)
                        .frame(maxWidth: .infinity, alignment: .leading)

                    CapsuleSlider(selection: $scenario, groupTitle: "场景", size: .large,
                                  identifier: "new-session.scenario",
                                  segments: Scenario.allCases.map { .init(value: $0, title: $0.title, systemImage: $0.symbol) })
                    .fixedSize()
                    .padding(.top, AeroricSpace.xxxl + AeroricSpace.xs) // 36 below the composer with the status padding
                    .padding(.bottom, AeroricSpace.l)

                    FlowLayout(spacing: AeroricSpace.s, centered: true) {
                        ForEach(scenario.recipes) { recipe in
                            RecipeChip(recipe: recipe, skilled: invocation(for: recipe) != nil) { choose(recipe) }
                                .disabled(!draft.isEditable)
                        }
                    }
                }
                .frame(maxWidth: Self.columnWidth)
                .padding(.horizontal, AeroricSpace.huge)
                .padding(.top, AeroricSpace.huge)
                .padding(.bottom, AeroricSpace.huge + 2 * AeroricSpace.xxl)
                .frame(maxWidth: .infinity, minHeight: viewport.size.height)
            }
            .scrollIndicators(.hidden)
        }
        .onAppear(perform: adoptDefaults)
        .sheet(item: $loginHelp) { LoginHelpSheet(login: $0) }
        .onChange(of: configurations) { _, _ in adoptDefaults() }
        // The latest choice can arrive from another project after the page
        // has appeared, holding that project's version (review 1209b V2 c).
        .onChange(of: [draft.configurationID, draft.configurationVersion]) { _, _ in adoptDefaults() }
        .onChange(of: discussionPrefill?.id, initial: true) { _, _ in takePrefill() }
        .background(AeroricColor.canvas)
        .foregroundStyle(AeroricColor.text)
        .confirmationDialog("输入框里已有内容", isPresented: Binding(
            get: { pendingRecipe != nil }, set: { if !$0 { pendingRecipe = nil } }
        ), presenting: pendingRecipe) { recipe in
            Button("替换为「\(recipe.title)」模板") { insert(recipe, .replace) }
            Button("追加到末尾") { insert(recipe, .append) }
            Button("取消", role: .cancel) {}
        }
        .fileImporter(isPresented: $selectingAttachment, allowedContentTypes: [.item],
                      allowsMultipleSelection: true) { result in
            // Explicit selection grants a reference only: no reads, uploads or sending.
            guard case let .success(urls) = result, draft.isEditable else { return }
            SessionAttachmentReferences.append(urls, to: &draft.task.attachmentPaths)
        }
        .accessibilityIdentifier("new-session.home")
    }

    // MARK: - Composer

    private var slashSuggestions: [SlashCommand.Suggestion] {
        draft.isEditable ? SlashCommand.newSessionSuggestions(for: draft.task.prompt, harness: harness,
                                                              capabilities: capabilities[harness] ?? LiveCapabilities()) : []
    }

    private func pick(_ suggestion: SlashCommand.Suggestion) {
        switch suggestion.command {
        case "/plan":
            draft.selectPermission("plan")
            draft.task.prompt = ""
        default:
            draft.task.prompt = suggestion.command + " "
        }
        focusRequest += 1
    }

    @ViewBuilder private var composer: some View {
        if !slashSuggestions.isEmpty {
            SlashSuggestionPopup(suggestions: slashSuggestions, identifier: "new-session.slash", onPick: pick)
                .padding(.bottom, AeroricSpace.s)
        }
        if let login = expiredLogin {
            LoginBar(login: login) { loginHelp = login }
                .padding(.bottom, AeroricSpace.s)
        }
        ComposerCard(
            text: $draft.task.prompt, attachments: $draft.task.attachmentPaths,
            placeholder: discussing ? "写下要讨论的问题" : "描述你想完成的事，或输入 / 使用命令",
            minLines: 3, isEditable: draft.isEditable && !startingDiscussion,
            acceptsAttachments: !discussing,
            sendState: sendState,
            identifierPrefix: "new-session", focusRequest: focusRequest,
            onSend: discussing ? startDiscussion : onSubmit,
            builtins: skillBook?.callWords ?? BuiltinSkillBook.callWords(Set(ScenarioCatalog.recipes.compactMap(\.skill)))
        ) {
            if discussing {
                Label("只读讨论", systemImage: "bubble.left.and.bubble.right")
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .padding(.horizontal, AeroricSpace.s)
                    .transition(.opacity)
            } else {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: AeroricSpace.xxs) { addMenu; configurationPicker; modelPicker; permissionPicker; effortPicker }
                    HStack(spacing: AeroricSpace.xxs) { addMenu; configurationPicker; modelPicker; permissionPicker }
                    HStack(spacing: AeroricSpace.xxs) { addMenu; configurationPicker; modelPicker }
                }
                .disabled(!draft.isEditable)
                .transition(.opacity)
            }
        }
    }

    private var sendState: ComposerSendState {
        guard discussing else { return blockingReasons.first.map(ComposerSendState.blocked) ?? .ready }
        if startingDiscussion { return .running }
        return DiscussionText.blocked(topic: draft.task.prompt, projectID: projectID, members: members)
            .map(ComposerSendState.blocked) ?? .ready
    }

    /// 2026-11-13: switch to a discussion with the prefilled members; the
    /// topic is already the draft's text.
    private func takePrefill() {
        guard let prefill = discussionPrefill, onStartDiscussion != nil else { return }
        discussing = true
        members = prefill.members
        moderator = min(prefill.moderator, max(0, prefill.members.count - 1))
        format = prefill.format
        onPrefillTaken()
    }

    /// 2026-11-12: start a discussion with the composer's text as its topic.
    private func startDiscussion() {
        guard let onStartDiscussion,
              DiscussionText.blocked(topic: draft.task.prompt, projectID: projectID, members: members) == nil
        else { return }
        startingDiscussion = true
        discussionError = nil
        Task {
            let error = await onStartDiscussion(LiveDiscussionStart(
                topic: draft.task.prompt, members: members, moderator: moderator, rounds: rounds,
                anonymous: anonymous, format: DiscussionText.format(format, topic: draft.task.prompt),
                revisions: revisions, requirements: requirements))
            startingDiscussion = false
            discussionError = error
            if error == nil {
                members = []
                moderator = 0
                rounds = DiscussionText.defaultRounds
                anonymous = false
                format = .auto
                revisions = DiscussionText.defaultRevisions
                requirements = DiscussionText.defaultRequirements
            }
        }
    }

    /// 单人 / 讨论; shown when the host can run discussions. 2026-12-09: a
    /// capsule that flips over (`FlipModeButton`) instead of a two-segment
    /// slider. What appears, disappears and moves with the mode goes in the
    /// slide's spring, as before.
    @ViewBuilder private var modeSlider: some View {
        if onStartDiscussion != nil {
            FlipModeButton(discussing: Binding(get: { discussing }, set: { value in
                if reduceMotion { discussing = value } else {
                    withAnimation(SlidingCapsulePicker<Bool>.slide) { discussing = value }
                }
            }))
                .fixedSize()
                .disabled(!draft.isEditable || startingDiscussion)
        }
    }

    /// A fade, with `motion` unless Reduce Motion is on.
    private func modeTransition(_ motion: AnyTransition) -> AnyTransition {
        reduceMotion ? .opacity : .opacity.combined(with: motion)
    }

    /// D: project and branch on the left, the harness slider on the right.
    private var aboveComposer: some View {
        HStack(spacing: AeroricSpace.xs) {
            modeSlider
            workspacePicker
            // Review 1209c: a long branch name pushed the row past the input's
            // edges. When it does not fit, the two switches show only their
            // icons and the branch is shorter (the mode button stays outside,
            // so its flip is never rebuilt).
            ViewThatFits(in: .horizontal) {
                switchesAndBranch(compact: false)
                switchesAndBranch(compact: true)
            }
            Spacer(minLength: AeroricSpace.l)
            if !discussing {
                HarnessSlider(selection: harness, availability: availability, onSelect: selectHarness)
                    .disabled(!draft.isEditable)
                    .transition(modeTransition(.move(edge: .trailing)))
            }
        }
    }

    private func switchesAndBranch(compact: Bool) -> some View {
        HStack(spacing: AeroricSpace.xs) {
            if !discussing {
                copyToggle(compact: compact).transition(modeTransition(.scale(scale: 0.85, anchor: .leading)))
                reviewToggle(compact: compact).transition(modeTransition(.scale(scale: 0.85, anchor: .leading)))
            }
            if let branches {
                BranchPicker(current: branches.current, branches: branches.names, onSelect: onSwitchBranch,
                             maxTitleWidth: compact ? 96 : 160)
                    .disabled(!draft.isEditable)
            }
        }
    }

    /// References plus the combined capabilities. The capabilities are not
    /// wired to the host yet, so they can only be switched off (a restored
    /// preference), never on.
    private var addMenu: some View {
        Menu {
            Button("添加资料引用…", systemImage: "paperclip") { selectingAttachment = true }
            if skillBook != nil {
                Button("工作配方…", systemImage: "sparkles") { showingRecipes = true }
            }
            Toggle("开工前澄清", isOn: Binding(get: { draft.capabilities.clarify },
                                           set: { draft.capabilities.clarify = $0 }))
                .help("第一轮只列出推断的需求和验收条款，你确认后才开工")
            Section("组合能力 · 即将支持") {
                capabilityToggle("团队协作", \.team)
                capabilityToggle("任务工具进化", \.evolution)
            }
        } label: {
            Image(systemName: "plus")
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(AeroricColor.textSecondary)
                .frame(width: 26, height: 26)
                .contentShape(Circle())
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .popover(isPresented: $showingRecipes, arrowEdge: .bottom) {
            if let skillBook {
                BuiltinRecipePanel(book: skillBook) { recipe in
                    showingRecipes = false
                    choose(recipe)
                }
                .task { if !skillBook.loaded { await skillBook.refresh() } }
            }
        }
        .help("添加")
        .accessibilityLabel("添加")
        .accessibilityIdentifier("new-session.add")
    }

    private func capabilityToggle(_ title: String, _ key: WritableKeyPath<SessionCapabilities, Bool>) -> some View {
        Toggle(title, isOn: Binding(get: { draft.capabilities[keyPath: key] },
                                    set: { draft.capabilities[keyPath: key] = $0 }))
            .disabled(!draft.capabilities[keyPath: key])
    }

    /// 目检 1204a: the review loop from the first turn on. The session's own
    /// switch exists only once it is created, by which time a quick first
    /// turn has already ended unreviewed.
    private func reviewToggle(compact: Bool) -> some View {
        let on = draft.capabilities.review
        return Button {
            draft.capabilities.review.toggle()
        } label: {
            Label("审查回环", systemImage: "eye")
                .labelStyle(CompactLabelStyle(compact: compact))
                .font(.system(size: AeroricType.caption, weight: .medium))
                .foregroundStyle(on ? AeroricColor.accent : AeroricColor.textSecondary)
                .padding(.horizontal, AeroricSpace.m)
                .frame(height: 24)
                .background(Capsule(style: .continuous).fill(on ? AeroricColor.accent.opacity(0.14) : .clear))
                .overlay(Capsule(style: .continuous)
                    .strokeBorder(on ? AeroricColor.accent.opacity(0.4) : AeroricColor.separator1, lineWidth: 1))
        }
        .buttonStyle(.plain)
        .fixedSize()
        .disabled(!draft.isEditable)
        .help(NewSessionLayout.reviewHelp)
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityLabel("审查回环")
        .accessibilityIdentifier("new-session.review")
    }

    /// R2-3b: run the session in an isolated copy; off by default.
    private func copyToggle(compact: Bool) -> some View {
        let remote = project?.path.hasPrefix("ssh://") == true
        let on = draft.task.isolated && !remote
        return Button {
            draft.task.isolated.toggle()
        } label: {
            Label("独立副本", systemImage: "square.on.square")
                .labelStyle(CompactLabelStyle(compact: compact))
                .font(.system(size: AeroricType.caption, weight: .medium))
                .foregroundStyle(on ? AeroricColor.accent : AeroricColor.textSecondary)
                .padding(.horizontal, AeroricSpace.m)
                .frame(height: 24)
                .background(Capsule(style: .continuous).fill(on ? AeroricColor.accent.opacity(0.14) : .clear))
                .overlay(Capsule(style: .continuous)
                    .strokeBorder(on ? AeroricColor.accent.opacity(0.4) : AeroricColor.separator1, lineWidth: 1))
        }
        .buttonStyle(.plain)
        .fixedSize()
        .disabled(remote || !draft.isEditable)
        .help(remote ? "远程项目不支持独立副本"
              : "在项目目录的一份独立副本里运行；改动由你决定是否带回原目录")
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityLabel("独立副本")
        .accessibilityIdentifier("new-session.copy")
    }

    private var workspacePicker: some View {
        ComposerPicker(title: project?.name ?? "选择项目", systemImage: "folder",
                       menu: ComposerPickerOptions.workspaces(projects, selectedID: projectID),
                       identifier: "new-session.project") { id in
            if id != projectID { onOpenProjectDraft(id) }
        }
    }

    private var configurationPicker: some View {
        ComposerPicker(title: ComposerPickerOptions.configurationTitle(configurations, draft: draft),
                       systemImage: AgentGlyph.symbol(for: selected?.agent),
                       mark: .harness(selected?.harness ?? harness),
                       menu: ComposerPickerOptions.configurations(configurations, draft: draft, harness: harness,
                                                                  remote: project?.path.hasPrefix("ssh://") == true),
                       identifier: "new-session.configuration") { id in
            guard let configuration = configurations.first(where: { "\($0.id)@\($0.version)" == id }) else { return }
            var next = draft
            next.pick(configuration, choices: choices)
            draft = next
        }
    }

    private var permissionPicker: some View {
        ComposerPicker(title: draft.task.permissionMode.isEmpty ? "权限"
                           : ComposerPickerOptions.permissionTitle(draft.task.permissionMode),
                       systemImage: "lock.shield",
                       menu: ComposerPickerOptions.permissions(selected, draft: draft,
                                                               capabilities: capabilities[harness] ?? LiveCapabilities()),
                       identifier: "new-session.permission") { mode in choose { $0.selectPermission(mode) } }
    }

    private var modelPicker: some View {
        ComposerPicker(title: draft.task.model ?? "模型", systemImage: "cpu", mark: .model,
                       menu: ComposerPickerOptions.models(selected, draft: draft),
                       identifier: "new-session.model") { model in choose { $0.task.model = model } }
    }

    @ViewBuilder private var effortPicker: some View {
        if let menu = ComposerPickerOptions.efforts(selected, draft: draft) {
            ComposerPicker(title: draft.task.effort.map(ComposerPickerOptions.effortTitle) ?? "思考强度",
                           systemImage: "brain", menu: menu,
                           identifier: "new-session.effort") { effort in choose { $0.task.effort = effort } }
        }
    }

    // MARK: - Status

    /// 2026-10-27: an empty prompt is shown by the disabled send button, not
    /// spelled out under the composer.
    ///
    /// 2026-12-10: with no project picked, nothing is spelled out either —
    /// "选择项目" in the composer says it, and what else is missing (the
    /// configuration) follows from the project.
    private var shownReasons: [String] {
        if blockingReasons.contains(TaskDraft.noProjectMessage) { return [] }
        return blockingReasons.filter { $0 != TaskDraft.emptyPromptMessage }
    }

    @ViewBuilder private var status: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.xs) {
            if discussing {
                if startingDiscussion { ProgressView("正在开始讨论…").controlSize(.small) }
                if let discussionError {
                    Text(discussionError).foregroundStyle(AeroricColor.danger)
                        .accessibilityIdentifier("new-session.discussion-error")
                }
            } else if let reason = shownReasons.first {
                Label(shownReasons.count > 1 ? "\(reason)（另有 \(shownReasons.count - 1) 项）" : reason,
                      systemImage: "info.circle")
                    .foregroundStyle(AeroricColor.textSecondary)
                    .help(shownReasons.joined(separator: "\n"))
                    .accessibilityIdentifier("new-session.blocking-reason")
            }
            switch draft.submission {
            case .editing: EmptyView()
            case .sending: ProgressView("正在交办…").controlSize(.small)
            case let .failed(reason):
                Text(reason).foregroundStyle(AeroricColor.danger)
            case let .unknown(reason):
                Text("接收结果未知，草稿已保留，请先核对原交办。\(reason)")
                    .foregroundStyle(AeroricColor.warning)
                Button("核对原交办", action: onCheckSubmission)
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                    .accessibilityIdentifier("new-session.check-submission")
            }
        }
        .font(.system(size: AeroricType.secondary))
        .padding(.horizontal, AeroricSpace.s)
    }

    // MARK: - Recipes

    private func choose(_ recipe: ScenarioRecipe) {
        guard draft.isEditable else { return }
        if draft.task.prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            insert(recipe, .replace)
        } else {
            pendingRecipe = recipe
        }
    }

    /// How this draft's harness calls the card's skill; nil keeps the plain template.
    private func invocation(for recipe: ScenarioRecipe) -> String? {
        guard let skill = recipe.skill, let skillBook else { return nil }
        return skillBook.invocation(skill: skill, harness: harness, configurationID: draft.configurationID)
    }

    private func insert(_ recipe: ScenarioRecipe, _ insertion: ScenarioCatalog.Insertion) {
        draft.task.prompt = ScenarioCatalog.merged(draft.task.prompt, with: recipe, as: insertion,
                                                   invocation: invocation(for: recipe))
        pendingRecipe = nil
        focusRequest += 1
    }
}

/// A label with its title, or only its icon when space is short.
private struct CompactLabelStyle: LabelStyle {
    let compact: Bool

    func makeBody(configuration: Configuration) -> some View {
        if compact {
            configuration.icon
        } else {
            HStack(spacing: AeroricSpace.xs) { configuration.icon; configuration.title }
        }
    }
}
