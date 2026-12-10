import AeroricProtocol
import SwiftUI

/// The accessibility id the old pages gave the same thing.
private func identifier(_ item: WorkItem) -> String {
    switch item {
    case let .attention(row, _): "attention.row.\(row.id)"
    case let .dream(row): "attention.\(row.id)"
    case let .wiki(row): "attention.\(row.id)"
    case let .todo(todo, _): "todo.row.\(todo.id)"
    case let .task(task): "task.row.\(task.id)"
    }
}

/// Chips that wrap onto a second line instead of running off the card.
struct WorkFlow: Layout {
    var spacing: CGFloat = AeroricSpace.xs

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? .infinity
        var x: CGFloat = 0
        var y: CGFloat = 0
        var row: CGFloat = 0
        var widest: CGFloat = 0
        for view in subviews {
            let size = view.sizeThatFits(.unspecified)
            let w = min(size.width, width)
            if x > 0, x + w > width {
                y += row + spacing
                x = 0
                row = 0
            }
            x += w + spacing
            row = max(row, size.height)
            widest = max(widest, x - spacing)
        }
        return CGSize(width: proposal.width ?? widest, height: y + row)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX
        var y = bounds.minY
        var row: CGFloat = 0
        for view in subviews {
            let size = view.sizeThatFits(.unspecified)
            let w = min(size.width, bounds.width)
            if x > bounds.minX, x + w > bounds.maxX {
                y += row + spacing
                x = bounds.minX
                row = 0
            }
            view.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(width: w, height: size.height))
            x += w + spacing
            row = max(row, size.height)
        }
    }
}

/// One card on the board: a status capsule, the title, what it waits on,
/// the facts as chips, and at most two capsule buttons.
struct WorkCard: View {
    let item: WorkItem
    let lane: WorkLane
    let look: WorkLook.Item
    let selected: Bool
    let perform: (WorkBoard.Action) -> Void
    let onOpen: () -> Void
    @State private var hovered = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: WorkLook.cardRadius, style: .continuous)
        Group {
            if lane == .done { compact } else { full }
        }
        .padding(AeroricSpace.l)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background {
            shape.fill(selected ? AeroricColor.selection
                : look.dashed ? WorkLook.queuedCardFill
                : lane == .done ? WorkLook.doneCardFill : WorkLook.cardFill)
        }
        .overlay {
            if look.dashed {
                shape.strokeBorder(hovered ? AeroricColor.separator4 : AeroricColor.separator3,
                                   style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
            } else {
                shape.strokeBorder(hovered ? AeroricColor.separator3 : AeroricColor.separator1, lineWidth: 1)
            }
        }
        .shadow(color: AeroricColor.shadow.opacity(look.dashed || lane == .done ? 0 : hovered ? 0.7 : 0.3),
                radius: hovered ? 8 : 3, y: hovered ? 3 : 1)
        .contentShape(shape)
        .onTapGesture(perform: onOpen)
        .onHover { hovered = $0 }
        .animation(.easeOut(duration: 0.14), value: hovered)
        .help(item.title)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(item.title)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
        .accessibilityAction { onOpen() }
        .accessibilityIdentifier(identifier(item))
    }

    private var full: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.m) {
            // An open todo needs no "待交办" in its own lane; a session that
            // never started says "未开始" (review 1210d).
            if showsTopRow {
                HStack(spacing: AeroricSpace.s) {
                    WorkStatusChip(status: look.status)
                    Spacer(minLength: 0)
                    if look.starred { pin }
                    if let time = look.time { timeText(time) }
                }
            }
            Text(item.title)
                .font(.system(size: AeroricType.body, weight: .medium))
                .foregroundStyle(AeroricColor.text)
                .lineLimit(3)
                .multilineTextAlignment(.leading)
                .fixedSize(horizontal: false, vertical: true)
            if let quote = look.quote, !quote.isEmpty {
                Text(quote)
                    .font(.system(size: AeroricType.secondary))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .lineLimit(3)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, AeroricSpace.m)
                    .padding(.vertical, AeroricSpace.s)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(WorkLook.laneFill, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            } else if let notes = look.notes {
                Text(notes)
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textTertiary)
                    .lineLimit(2)
            }
            WorkFlow {
                if let check = look.check {
                    WorkChip(text: check, systemImage: look.checkTone == .success ? "checkmark" : "checklist",
                             tint: WorkLook.color(look.checkTone))
                }
                if let project = look.project { WorkChip(text: project, dot: look.projectDot) }
                if let agent = look.agent, !agent.isEmpty { WorkChip(text: agent, harness: look.harness) }
                if let meta = look.meta { WorkChip(text: meta) }
                if carriesTodo { WorkChip(text: "待办", systemImage: "checklist") }
            }
            if let fixes = look.fixes {
                Text(fixes)
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.warning)
            }
            if look.running { WorkRunningBar().padding(.vertical, 2) }
            if !look.actions.visible.isEmpty || !showsTopRow {
                HStack(spacing: AeroricSpace.xs) {
                    // Review 1210e: the time once — here only when the top row is not shown.
                    if !showsTopRow, let time = look.time { timeText(time) }
                    Spacer(minLength: 0)
                    ForEach(look.actions.visible) { action in
                        WorkActionButton(action: action) { perform(action) }
                    }
                }
            }
        }
    }

    /// The status capsule and time on top: not for an open todo in its own
    /// lane (待交办 says it), but for a session there that never started.
    private var showsTopRow: Bool { lane != .queued || look.todo?.state != "open" }

    /// A session's attention card that stands for a todo too.
    private var carriesTodo: Bool {
        if case .attention(_, todo: .some) = item { return true }
        return false
    }

    private var compact: some View {
        HStack(alignment: .top, spacing: AeroricSpace.m) {
            Image(systemName: look.status.systemImage)
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(WorkLook.color(look.status.tone))
                .frame(width: 16)
            VStack(alignment: .leading, spacing: 3) {
                Text(item.title)
                    .font(.system(size: AeroricType.secondary))
                    .foregroundStyle(look.cancelled ? AeroricColor.textSecondary : AeroricColor.text)
                    .strikethrough(look.cancelled)
                    .lineLimit(2)
                Text([look.project, look.time].compactMap { $0 }.joined(separator: " · "))
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .lineLimit(1)
            }
            Spacer(minLength: 0)
        }
    }

    private var pin: some View {
        Image(systemName: "pin.fill")
            .font(.system(size: 9))
            .foregroundStyle(AeroricColor.textTertiary)
            .accessibilityLabel("已置顶")
    }

    private func timeText(_ time: String) -> some View {
        Text(time)
            .font(.system(size: AeroricType.caption))
            .foregroundStyle(AeroricColor.textTertiary)
    }
}

/// One row of the list: a full capsule — status mark, title and its facts,
/// the status capsule, at most two capsule buttons. A todo's row opens below
/// into a rounded panel with its notes, its check and the rest of its actions.
struct WorkRow: View {
    let item: WorkItem
    let look: WorkLook.Item
    let expanded: Bool
    let selected: Bool
    let showOutput: Bool
    let perform: (WorkBoard.Action) -> Void
    let onOpen: () -> Void
    let onToggle: () -> Void
    let onToggleOutput: () -> Void
    @State private var hovered = false

    private var expandable: Bool { look.todo != nil }

    /// Review 1210d: a session that never started shows "未开始"; an open
    /// todo in 待交办 and a done row in 已完成 need no capsule repeating the
    /// section's name.
    private var showsStatus: Bool {
        if look.todo?.state == "open" { return false }
        return !(look.status.tone == .success && look.status.text == WorkLane.done.title)
    }

    private var meta: String {
        var parts: [String?] = [look.quote, look.project, look.agent, look.meta, look.check, look.fixes]
        if look.quote == nil, look.notes != nil, look.todo?.state == "open" || look.todo?.isProposed == true {
            parts.insert(look.notes, at: 1)
        }
        return parts.compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            capsule
            if expanded, let todo = look.todo { detail(todo) }
        }
    }

    private var capsule: some View {
        let shape = Capsule(style: .continuous)
        return HStack(spacing: AeroricSpace.m) {
            WorkStatusBubble(status: look.status)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: AeroricSpace.xs) {
                    Text(item.title)
                        .font(.system(size: AeroricType.body, weight: .medium))
                        .foregroundStyle(look.cancelled ? AeroricColor.textSecondary : AeroricColor.text)
                        .strikethrough(look.cancelled)
                        .lineLimit(1)
                    if look.starred {
                        Image(systemName: "pin.fill")
                            .font(.system(size: 9))
                            .foregroundStyle(AeroricColor.textTertiary)
                            .accessibilityLabel("已置顶")
                    }
                }
                if !meta.isEmpty {
                    Text(meta)
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textTertiary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
            }
            Spacer(minLength: AeroricSpace.m)
            if look.running { WorkRunningBar().frame(width: 44) }
            if showsStatus { WorkStatusChip(status: look.status) }
            ForEach(look.actions.visible) { action in
                WorkActionButton(action: action) { perform(action) }
            }
            if expandable {
                Button(action: onToggle) {
                    Image(systemName: "chevron.down")
                        .font(.system(size: 10, weight: .semibold))
                        .rotationEffect(.degrees(expanded ? 180 : 0))
                }
                .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                .help(expanded ? "收起" : "展开")
                .accessibilityLabel(expanded ? "收起" : "展开")
                .accessibilityIdentifier("tasks.expand.\(item.id)")
            }
            // Review 1210c: the time keeps one column at the far end.
            Text(look.time ?? "")
                .font(.system(size: AeroricType.caption))
                .foregroundStyle(AeroricColor.textTertiary)
                .lineLimit(1)
                .frame(width: 52, alignment: .trailing)
        }
        .padding(.leading, 7)
        .padding(.trailing, AeroricSpace.m)
        .frame(minHeight: 46)
        .background(WorkLook.cardFill, in: shape)
        .background(selected ? AeroricColor.selection : hovered ? AeroricColor.hover : .clear, in: shape)
        .overlay {
            if look.dashed {
                shape.strokeBorder(AeroricColor.separator3, style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
            } else {
                shape.strokeBorder(AeroricColor.separator1, lineWidth: 1)
            }
        }
        .contentShape(shape)
        .onTapGesture(perform: onOpen)
        .onHover { hovered = $0 }
        .help(item.title)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(item.title)
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
        .accessibilityAction { onOpen() }
        .accessibilityIdentifier(identifier(item))
    }

    private func detail(_ todo: LiveTodo) -> some View {
        VStack(alignment: .leading, spacing: AeroricSpace.m) {
            if let notes = look.notes {
                Text(notes)
                    .font(.system(size: AeroricType.secondary))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let detail = todo.progressDetail, TodoText.needsRedo(todo) {
                Text(detail)
                    .font(.system(size: AeroricType.secondary))
                    .foregroundStyle(AeroricColor.warning)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let check = look.check, let run = todo.lastCheck {
                HStack(spacing: AeroricSpace.s) {
                    WorkChip(text: check, systemImage: "checklist", tint: WorkLook.color(look.checkTone))
                        .help(todo.check)
                        .accessibilityIdentifier("todo.checkStatus.\(todo.id)")
                    if let fixes = look.fixes {
                        Text(fixes)
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(AeroricColor.textTertiary)
                    }
                    if run.state != "running", !run.output.isEmpty {
                        Button(showOutput ? "收起输出" : "看输出", action: onToggleOutput)
                            .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                            .fixedSize()
                            .accessibilityIdentifier("todo.output.\(todo.id)")
                    }
                }
                if showOutput, run.state != "running" {
                    ScrollView {
                        Text(run.output)
                            .font(.system(size: AeroricType.caption, design: .monospaced))
                            .foregroundStyle(AeroricColor.textSecondary)
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .scrollIndicators(.hidden)
                    .frame(maxHeight: 160)
                    .padding(AeroricSpace.m)
                    .background(WorkLook.cardFill, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                    .accessibilityIdentifier("todo.outputText.\(todo.id)")
                }
            }
            if !look.actions.more.isEmpty {
                WorkFlow(spacing: AeroricSpace.s) {
                    ForEach(look.actions.more) { action in
                        WorkActionButton(action: action) { perform(action) }
                    }
                }
            }
        }
        .padding(.horizontal, AeroricSpace.l)
        .padding(.vertical, AeroricSpace.m)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(WorkLook.laneFill, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: 20, style: .continuous)
                .strokeBorder(AeroricColor.separator1, lineWidth: 1)
        }
        .padding(.leading, 44)
        .padding(.bottom, AeroricSpace.xs)
        .transition(.opacity.combined(with: .move(edge: .top)))
        .accessibilityIdentifier("todo.detail.\(todo.id)")
    }
}
