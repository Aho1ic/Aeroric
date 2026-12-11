import AeroricProtocol
import AppKit
import SwiftUI

/// What the pane asks the host for; `SessionsClient` is both.
public typealias ToolActions = BrowserActions & ComputerActions

/// 2026-12-08 设置 › 浏览器与电脑: whether agents may use Aeroric's browser and
/// the Mac's apps, for every project and per project. The live picture opens
/// from a session's info card.
struct ToolsSettingsPane: View {
    let actions: (any ToolActions)?
    let projects: [SettingsProject]
    @State private var browserDefault: Bool?
    @State private var computerDefault: Bool?
    @State private var permissions: LiveComputerPermissions?
    @State private var browsers: [String: LiveProjectBrowser] = [:]
    @State private var computers: [String: LiveProjectComputer] = [:]
    @State private var opened: String?
    @State private var errorText: String?
    /// 2026-12-11: 完全权限, and the second confirmation before turning it on.
    @State private var fullAccess: Bool?
    @State private var confirmingFullAccess = false

    /// The host keeps the machine-wide default under an empty project id.
    private static let everywhere = ""

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.xl) {
            SettingsCard("默认") {
                SettingsRow("浏览器操作", detail: "Agent 在后台查网页、填表。新站点和提交、登录等动作仍要你批准。") {
                    toggle("浏览器操作", on: browserDefault, id: "settings.tools.browser") { actions, on in
                        browserDefault = try await actions.browserSetSettings(projectId: Self.everywhere, enabled: on, blockedHosts: nil).enabled
                    }
                }
                SettingsRow("电脑操作", detail: "Agent 在后台操作 Mac App，不动鼠标、不抢前台。新 App 和发送、删除等动作仍要你批准。") {
                    toggle("电脑操作", on: computerDefault, id: "settings.tools.computer") { actions, on in
                        computerDefault = try await actions.computerSetEnabled(projectId: Self.everywhere, enabled: on).enabled
                    }
                }
                if let permissions { permissionRows(permissions) }
            }
            SettingsCard("完全权限") {
                SettingsRow("电脑和浏览器操作不再询问", detail: Self.fullAccessDetail(fullAccess == true)) {
                    Toggle("电脑和浏览器操作不再询问", isOn: Binding(
                        get: { fullAccess ?? false },
                        set: { on in
                            if on {
                                confirmingFullAccess = true
                            } else {
                                run { fullAccess = try await $0.setAgentFullAccess(false) }
                            }
                        }))
                        .toggleStyle(.switch)
                        .labelsHidden()
                        .disabled(actions == nil || fullAccess == nil)
                        .accessibilityIdentifier("settings.tools.full-access")
                }
            }
            .confirmationDialog("让 Agent 不经询问操作电脑和浏览器？", isPresented: $confirmingFullAccess,
                                titleVisibility: .visible) {
                Button("打开完全权限", role: .destructive) {
                    run { fullAccess = try await $0.setAgentFullAccess(true) }
                }
                Button("取消", role: .cancel) {}
            } message: {
                Text(Self.fullAccessWarning)
            }
            if !projects.isEmpty {
                SettingsCard("按项目") {
                    ForEach(projects) { project in
                        projectRow(project)
                        if opened == project.id { projectDetail(project) }
                    }
                }
            }
            if let errorText {
                Text(errorText).font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.danger)
            }
        }
        .task { await load() }
        .accessibilityIdentifier("settings.tools")
    }

    private func toggle(_ title: String, on: Bool?, id: String,
                        set: @escaping (any ToolActions, Bool) async throws -> Void) -> some View {
        Toggle(title, isOn: Binding(get: { on ?? false }, set: { value in run { try await set($0, value) } }))
            .toggleStyle(.switch)
            .labelsHidden()
            .disabled(actions == nil || on == nil)
            .accessibilityIdentifier(id)
    }

    @ViewBuilder private func permissionRows(_ p: LiveComputerPermissions) -> some View {
        if !p.ready {
            SettingsRow("系统授权", detail: p.problem ?? "在“隐私与安全性”里给 Aeroric Computer Use 打开这两项") {
                HStack(spacing: AeroricSpace.s) {
                    grant("辅助功能", p.accessibility, LiveComputerSettingsLink.accessibility)
                    grant("屏幕录制", p.screenRecording, LiveComputerSettingsLink.screenRecording)
                }
            }
        }
        SettingsRow("显示 Agent 光标", detail: "操作时在 App 窗口上画出位置") {
            toggle("显示 Agent 光标", on: p.overlay, id: "settings.tools.overlay") { actions, on in
                try await actions.computerSetOverlay(on)
                permissions = try await actions.computerPermissions()
            }
        }
    }

    private func grant(_ title: String, _ granted: Bool, _ link: String) -> some View {
        Button {
            if let url = URL(string: link) { NSWorkspace.shared.open(url) }
        } label: {
            Label(title, systemImage: granted ? "checkmark.circle.fill" : "arrow.up.forward.app")
        }
        .buttonStyle(AeroricCapsuleButtonStyle(granted ? .ghost : .tinted, compact: true))
        .disabled(granted)
    }

    private func projectRow(_ project: SettingsProject) -> some View {
        SettingsRow(project.name) {
            HStack(spacing: AeroricSpace.m) {
                chip("浏览器", "globe", browsers[project.id]?.enabled) { actions, on in
                    browsers[project.id] = try await actions.browserSetSettings(projectId: project.id, enabled: on, blockedHosts: nil)
                }
                chip("电脑", "macwindow", computers[project.id]?.enabled) { actions, on in
                    computers[project.id] = try await actions.computerSetEnabled(projectId: project.id, enabled: on)
                }
                Button { opened = opened == project.id ? nil : project.id } label: {
                    Image(systemName: "chevron.right").rotationEffect(.degrees(opened == project.id ? 90 : 0))
                        .frame(width: 20, height: 20).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help("授权和阻止的站点")
                .accessibilityLabel("\(project.name)的授权")
            }
        }
    }

    private func chip(_ title: String, _ symbol: String, _ on: Bool?,
                      set: @escaping (any ToolActions, Bool) async throws -> Void) -> some View {
        Button { run { try await set($0, !(on ?? false)) } } label: { Label(title, systemImage: symbol) }
            .buttonStyle(AeroricChipStyle(selected: on == true))
            .disabled(on == nil)
            .accessibilityAddTraits(on == true ? .isSelected : [])
    }

    @ViewBuilder private func projectDetail(_ project: SettingsProject) -> some View {
        let sites = browsers[project.id]?.grants ?? []
        let apps = computers[project.id]?.grants ?? []
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            ForEach(sites) { site in
                grantRow("globe", site.host, BrowserText.grant(site)) {
                    try await $0.browserRevokeGrant(projectId: project.id, host: site.host, kind: site.kind)
                    browsers[project.id] = try await $0.browserSettings(projectId: project.id)
                }
            }
            ForEach(apps) { app in
                grantRow("macwindow", app.displayName, ComputerText.grant(app)) {
                    computers[project.id] = try await $0.computerRevokeGrant(projectId: project.id, bundleId: app.bundleId)
                }
            }
            if sites.isEmpty && apps.isEmpty {
                Text("还没有长期授权").foregroundStyle(AeroricColor.textTertiary)
            }
            BlockedHostsField(hosts: browsers[project.id]?.blockedHosts ?? []) { hosts in
                run { browsers[project.id] = try await $0.browserSetSettings(projectId: project.id, enabled: nil, blockedHosts: hosts) }
            }
            .id(browsers[project.id]?.blockedHosts ?? [])
        }
        .font(.system(size: AeroricType.caption))
        .padding(AeroricSpace.l)
        .background(AeroricColor.layer1, in: AeroricRadius.shape(AeroricRadius.m))
    }

    private func grantRow(_ symbol: String, _ name: String, _ scope: String,
                          revoke: @escaping (any ToolActions) async throws -> Void) -> some View {
        HStack(spacing: AeroricSpace.s) {
            Image(systemName: symbol).foregroundStyle(AeroricColor.textTertiary)
            Text(name).lineLimit(1)
            Text(scope).foregroundStyle(AeroricColor.textSecondary)
            Spacer(minLength: 0)
            Button("撤销") { run(revoke) }.buttonStyle(AeroricCapsuleButtonStyle(.ghost, compact: true))
        }
    }

    private func run(_ body: @escaping (any ToolActions) async throws -> Void) {
        guard let actions else { return }
        Task { @MainActor in
            do {
                try await body(actions)
                errorText = nil
                await loadProjects()
            } catch {
                errorText = "没改成：\(error.localizedDescription)"
            }
        }
    }

    private func load() async {
        guard let actions else {
            errorText = "未连接宿主"
            return
        }
        browserDefault = try? await actions.browserSettings(projectId: Self.everywhere).enabled
        computerDefault = try? await actions.computerSettings(projectId: Self.everywhere).enabled
        await loadProjects()
        permissions = try? await actions.computerPermissions()
        fullAccess = (try? await actions.agentFullAccess()) ?? false
    }

    static func fullAccessDetail(_ on: Bool) -> String {
        on ? "已打开：打开新 App、访问新站点、发送、删除、提交、置前都不再弹卡，直接执行并记在回执里。付款仍要你批准。"
            : "默认关闭：新 App、新站点和对外动作都先问你。"
    }

    static let fullAccessWarning = "打开后，所有项目里的 Agent 都可以直接打开任何允许范围内的 App 和网站，并且发送消息、删除、提交表单、登录、把 App 置前都不再问你，只记在回执里。Agent 被网页或文件里的文字误导时，你来不及拦。付款仍会弹卡。随时可以在这里关掉。"

    private func loadProjects() async {
        guard let actions else { return }
        for project in projects {
            browsers[project.id] = try? await actions.browserSettings(projectId: project.id)
            computers[project.id] = try? await actions.computerSettings(projectId: project.id)
        }
    }
}

private struct BlockedHostsField: View {
    let onSave: ([String]) -> Void
    @State private var text: String

    init(hosts: [String], onSave: @escaping ([String]) -> Void) {
        self.onSave = onSave
        _text = State(initialValue: hosts.joined(separator: ", "))
    }

    var body: some View {
        TextField("阻止的站点，用逗号分隔", text: $text)
            .textFieldStyle(.capsule)
            .onSubmit {
                onSave(text.split(whereSeparator: { ",， \n".contains($0) }).map(String.init))
            }
            .help("含子域名，回车保存")
            .accessibilityIdentifier("settings.tools.blocked")
    }
}

/// A project as the settings window lists it.
public struct SettingsProject: Identifiable, Equatable, Sendable {
    public let id: String
    public let name: String
    public init(id: String, name: String) { self.id = id; self.name = name }
}

/// 2026-12-08 设置 › 新会话与 Agent: the model and effort each configuration
/// starts with — the last used, or one fixed here.
struct ConfigurationDefaultsCard: View {
    let configurations: [SessionConfiguration]
    var choices: ConfigurationChoices = .shared

    /// One row per configuration, whatever harness opens it; its menus offer
    /// every harness's models.
    struct Row: Identifiable, Equatable {
        let id: String
        let title: String
        let models: [String]
        let efforts: [String]
        let sample: SessionConfiguration
    }

    static func rows(_ configurations: [SessionConfiguration]) -> [Row] {
        var order: [String] = []
        var groups: [String: [SessionConfiguration]] = [:]
        for configuration in configurations where configuration.blockedReasons.isEmpty {
            let key = ConfigurationChoices.key(configuration)
            if groups[key] == nil { order.append(key) }
            groups[key, default: []].append(configuration)
        }
        func union(_ lists: [[String]]) -> [String] {
            lists.flatMap { $0 }.reduce(into: []) { if !$0.contains($1) { $0.append($1) } }
        }
        return order.compactMap { key in
            guard let group = groups[key], let first = group.first else { return nil }
            let models = union(group.map(\.options.models)), efforts = union(group.map(\.options.efforts))
            guard !models.isEmpty || !efforts.isEmpty else { return nil }
            return Row(id: key, title: NewSessionDraft.baseTitle(first.title).isEmpty ? first.title
                : NewSessionDraft.baseTitle(first.title), models: models, efforts: efforts, sample: first)
        }
    }

    var body: some View {
        let rows = Self.rows(configurations)
        SettingsCard("每个配置的模型") {
            if rows.isEmpty {
                Text("打开过新建会话页后，这里列出你的配置")
                    .font(.system(size: AeroricType.caption)).foregroundStyle(AeroricColor.textTertiary)
            }
            ForEach(rows) { row in
                let choice = choices.choice(for: row.sample)
                SettingsRow(row.title) {
                    HStack(spacing: AeroricSpace.s) {
                        menu("模型", "cpu", row.models, fixed: choice.fixedModel, last: choice.model, name: { $0 }) {
                            choices.fix(model: $0, for: row.sample)
                        }
                        if !row.efforts.isEmpty {
                            menu("推理强度", "brain", row.efforts, fixed: choice.fixedEffort, last: choice.effort,
                                 name: ComposerPickerOptions.effortTitle) { choices.fix(effort: $0, for: row.sample) }
                        }
                    }
                }
            }
        }
        .accessibilityIdentifier("settings.agents.configurations")
    }

    private func menu(_ title: String, _ symbol: String, _ options: [String], fixed: String?, last: String?,
                      name: @escaping (String) -> String, set: @escaping (String?) -> Void) -> some View {
        CapsulePicker(title: fixed.map(name) ?? "上次用的\(last.map { " · \(name($0))" } ?? "")", systemImage: symbol) {
            Button("上次用的") { set(nil) }
            Divider()
            ForEach(options, id: \.self) { option in Button(name(option)) { set(option) } }
        }
        .help("\(title)：选配置时自动填上")
        .accessibilityLabel(title)
    }
}
