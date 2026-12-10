import AeroricProtocol
import SwiftUI

/// 2026-12-10: the pieces the merged 任务 page is built from — every one a
/// capsule or a large-radius card.
enum WorkLook {
    /// A lane's ground: one step below the page in light, above it in dark.
    /// 2026-12-10: in light it is the sidebar's grey (and the sliders'
    /// track), so the page has one grey, not four (F2F4F6 lanes, F9FAFB
    /// fields, F1F3F5 quotes, and see-through white cards over grey).
    static let laneFill = AeroricColor.dynamic(light: .rgb(0xF5F6F8), dark: .rgb(0x1C1C1E))
    /// A card on that ground: always solid.
    static let cardFill = AeroricColor.dynamic(light: .rgb(0xFFFFFF), dark: .rgb(0x262628))
    /// A finished card: white in light; in dark a step down from a card.
    static let doneCardFill = AeroricColor.dynamic(light: .rgb(0xFFFFFF), dark: .rgb(0x222224))
    /// A not-yet-handed-out card, drawn dashed: white in light, a little
    /// lower again in dark.
    static let queuedCardFill = AeroricColor.dynamic(light: .rgb(0xFFFFFF), dark: .rgb(0x202022))
    /// The header's fields and pickers: the same grey as the lanes in
    /// light, a raised layer in dark.
    static let fieldFill = AeroricColor.dynamic(light: .rgb(0xF5F6F8), dark: .rgb(0x232324))
    static let laneRadius: CGFloat = 22
    static let cardRadius: CGFloat = 18
    static let laneMinWidth: CGFloat = 260
    static let laneMaxWidth: CGFloat = 380

    static func color(_ tone: WorkBoard.Tone) -> Color {
        switch tone {
        case .warning: AeroricColor.warning
        case .danger: AeroricColor.danger
        case .accent: AeroricColor.accent
        case .violet: AeroricColor.violet
        case .success: AeroricColor.success
        case .running: AeroricColor.running
        case .muted: AeroricColor.textTertiary
        }
    }

    static func laneColor(_ lane: WorkLane) -> Color {
        switch lane {
        case .needsYou: AeroricColor.warning
        case .active: AeroricColor.running
        case .queued: AeroricColor.textTertiary
        case .done: AeroricColor.success
        }
    }

    static func time(_ ms: UInt64) -> String? {
        ms > 0 ? RelativeTime.short(Date(timeIntervalSince1970: Double(ms) / 1000)) : nil
    }
}

/// "等你回答" with its symbol, in a tinted capsule.
struct WorkStatusChip: View {
    let status: WorkBoard.Status

    var body: some View {
        let tint = WorkLook.color(status.tone)
        Label(status.text, systemImage: status.systemImage)
            .labelStyle(.titleAndIcon)
            .font(.system(size: AeroricType.caption, weight: .medium))
            .foregroundStyle(tint)
            .lineLimit(1)
            .padding(.horizontal, AeroricSpace.m)
            .frame(height: 20)
            .background(tint.opacity(0.13), in: Capsule(style: .continuous))
            .fixedSize()
    }
}

/// The round status mark at the head of a list row.
struct WorkStatusBubble: View {
    let status: WorkBoard.Status
    var dashed = false

    var body: some View {
        let tint = WorkLook.color(status.tone)
        Image(systemName: status.systemImage)
            .font(.system(size: 13, weight: .medium))
            .foregroundStyle(tint)
            .frame(width: 30, height: 30)
            .background {
                if dashed {
                    Circle().strokeBorder(AeroricColor.separator4, style: StrokeStyle(lineWidth: 1.2, dash: [3, 3]))
                } else {
                    Circle().fill(tint.opacity(0.13))
                }
            }
            .accessibilityHidden(true)
    }
}

/// A small fact capsule: a project (with its colour dot), an Agent, a check.
struct WorkChip: View {
    var text: String
    var dot: Color?
    var systemImage: String?
    /// Harness and Agent, for the logo.
    var harness: (String?, String?)?
    var tint: Color?

    var body: some View {
        HStack(spacing: AeroricSpace.xs) {
            if let dot { Circle().fill(dot).frame(width: 6, height: 6) }
            if let harness { HarnessLogo(harness: harness.0, agent: harness.1, size: 11) }
            if let systemImage { Image(systemName: systemImage).imageScale(.small) }
            Text(text).lineLimit(1).truncationMode(.middle)
        }
        .font(.system(size: AeroricType.caption))
        .foregroundStyle(tint ?? AeroricColor.textSecondary)
        .padding(.horizontal, AeroricSpace.m)
        .frame(height: 20)
        .background((tint ?? AeroricColor.textSecondary).opacity(tint == nil ? 0.09 : 0.13),
                    in: Capsule(style: .continuous))
    }
}

/// One of a row's actions, always a capsule.
struct WorkActionButton: View {
    let action: WorkBoard.Action
    let perform: () -> Void

    private var kind: AeroricCapsuleButtonStyle.Kind {
        switch action.style {
        case .primary: .primary
        // Review 1210c: every action shows its capsule, not only on hover.
        case .outline, .ghost: .tinted
        case .destructive: .destructive
        }
    }

    var body: some View {
        Button(action: perform) {
            if action.iconOnly, let image = action.systemImage {
                Image(systemName: image).imageScale(.small)
            } else if let image = action.systemImage {
                Label(action.title, systemImage: image).labelStyle(.titleAndIcon)
            } else {
                Text(action.title)
            }
        }
        .buttonStyle(AeroricCapsuleButtonStyle(kind, compact: true))
        .fixedSize()
        .help(action.title)
        .accessibilityLabel(action.title)
        .accessibilityIdentifier(action.identifier)
    }
}

/// A session is working on it: a short capsule sliding along a track.
struct WorkRunningBar: View {
    @State private var moving = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        GeometryReader { geometry in
            let width = geometry.size.width
            ZStack(alignment: .leading) {
                Capsule(style: .continuous).fill(AeroricColor.running.opacity(0.14))
                Capsule(style: .continuous)
                    .fill(AeroricColor.running)
                    .frame(width: width * 0.32)
                    .offset(x: reduceMotion ? 0 : (moving ? width : -width * 0.32))
            }
            .clipShape(Capsule(style: .continuous))
        }
        .frame(height: 4)
        .onAppear {
            guard !reduceMotion else { return }
            withAnimation(.easeInOut(duration: 1.5).repeatForever(autoreverses: false)) { moving = true }
        }
        .accessibilityLabel("运行中")
    }
}

/// A lane's name with its colour dot and count.
struct WorkLaneHeader: View {
    let lane: WorkLane
    let count: Int
    var onAdd: (() -> Void)?
    /// 已完成's "全部 394" / "收起", up where it is seen.
    var toggleTitle: String?
    var onToggle: (() -> Void)?

    var body: some View {
        HStack(spacing: AeroricSpace.s) {
            Circle().fill(WorkLook.laneColor(lane)).frame(width: 7, height: 7)
            Text(lane.title)
                .font(.system(size: AeroricType.body, weight: .semibold))
                .foregroundStyle(AeroricColor.text)
            Text("\(count)")
                .font(.system(size: AeroricType.caption, weight: .medium))
                .foregroundStyle(AeroricColor.textSecondary)
                .padding(.horizontal, AeroricSpace.s)
                .frame(minWidth: 20, minHeight: 18)
                .background(AeroricColor.textSecondary.opacity(0.1), in: Capsule(style: .continuous))
            Spacer(minLength: 0)
            if let toggleTitle, let onToggle {
                Button(toggleTitle, action: onToggle)
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                    .fixedSize()
                    .accessibilityIdentifier("tasks.done.toggle")
            }
            if let onAdd {
                Button(action: onAdd) { Image(systemName: "plus").imageScale(.small) }
                    .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                    .help("新建待办")
                    .accessibilityLabel("新建待办")
                    .accessibilityIdentifier("todo.new.lane")
            }
        }
        .monospacedDigit()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tasks.lane.\(lane.rawValue).header")
    }
}
