import AeroricProtocol
import AppKit
import SwiftUI

// The panel at the side of a tab: all there is to know of the one picked.

/// Its head stays put; what is under it scrolls.
struct ExtensionPanel<Tile: View, Actions: View, Content: View>: View {
    let title: String
    var subtitle: String?
    let onClose: () -> Void
    @ViewBuilder let tile: () -> Tile
    /// Under the name: what can be done with it.
    @ViewBuilder let actions: () -> Actions
    @ViewBuilder let content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: AeroricSpace.l) {
                HStack(alignment: .top) {
                    tile()
                    Spacer()
                    NativeIconButton(systemImage: "xmark", label: "收起详情", identifier: "extensions.detail.close", action: onClose)
                }
                VStack(alignment: .leading, spacing: AeroricSpace.xs) {
                    Text(Written.line(title, most: 120))
                        .font(.system(size: AeroricType.title, weight: .semibold))
                        .foregroundStyle(AeroricColor.text)
                        .lineLimit(3)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                        .accessibilityAddTraits(.isHeader)
                    if let subtitle, !subtitle.isEmpty {
                        Text(subtitle)
                            .font(.system(size: AeroricType.caption))
                            .foregroundStyle(AeroricColor.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                actions()
            }
            .padding(AeroricSpace.xl)
            HairlineDivider()
            ScrollView {
                VStack(alignment: .leading, spacing: AeroricSpace.xxl, content: content)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(AeroricSpace.xl)
            }
            .scrollIndicators(.hidden)
            .scrollBounceBehavior(.basedOnSize)
        }
    }
}

/// One thing the panel says, under its name.
struct PanelBlock<Content: View>: View {
    let title: String
    @ViewBuilder let content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.m) {
            Text(title)
                .font(.system(size: AeroricType.caption, weight: .semibold))
                .foregroundStyle(AeroricColor.textTertiary)
                .accessibilityAddTraits(.isHeader)
            content()
        }
    }
}

/// Words that may be long.
struct PanelText: View {
    let text: String
    var quiet = false
    init(_ text: String, quiet: Bool = false) { self.text = text; self.quiet = quiet }

    var body: some View {
        Text(text)
            .font(.system(size: AeroricType.secondary))
            .lineSpacing(2)
            .foregroundStyle(quiet ? AeroricColor.textSecondary : AeroricColor.text)
            .fixedSize(horizontal: false, vertical: true)
            .textSelection(.enabled)
    }
}

/// A command or a URL as it is written, with a way to copy it. A long one is
/// folded, and says so.
struct PanelCode: View {
    let text: String
    var identifier = "extensions.detail.copy"
    @State private var open = false
    @State private var copied = false

    /// About how many lines it takes in the panel.
    static func lines(_ text: String) -> Int {
        text.split(separator: "\n", omittingEmptySubsequences: false).reduce(0) { $0 + max(1, ($1.count + 37) / 38) }
    }

    /// Whether this is all of it: the host masks keys, and cuts what is too long.
    static func whole(_ text: String) -> Bool { !text.contains("••") && !text.hasSuffix("…") }

    var body: some View {
        let long = Self.lines(text) > 9
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            Text(Written.code(text))
                .font(AeroricType.mono(AeroricType.caption))
                .foregroundStyle(AeroricColor.text)
                .lineSpacing(2)
                .lineLimit(long && !open ? 8 : nil)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.leading, AeroricSpace.l)
                .padding(.trailing, Self.whole(text) ? 34 : AeroricSpace.l)
                .padding(.vertical, AeroricSpace.m + 1)
                .background(AeroricColor.textSecondary.opacity(0.09), in: AeroricRadius.shape(AeroricRadius.m))
                .overlay(alignment: .topTrailing) { if Self.whole(text) { copyButton } }
            if long {
                Button(open ? "收起" : "展开全部") { open.toggle() }
                    .buttonStyle(.plain)
                    .font(.system(size: AeroricType.caption, weight: .medium))
                    .foregroundStyle(AeroricColor.textSecondary)
                    .padding(.leading, AeroricSpace.xs)
            }
        }
    }

    private var copyButton: some View {
        Button {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
            copied = true
            Task {
                try? await Task.sleep(for: .seconds(1.4))
                copied = false
            }
        } label: {
            Image(systemName: copied ? "checkmark" : "square.on.square")
                .font(.system(size: AeroricType.caption))
                .foregroundStyle(copied ? AeroricColor.success : AeroricColor.textTertiary)
                .frame(width: 28, height: 28)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(2)
        .help("拷贝")
        .accessibilityLabel(copied ? "已拷贝" : "拷贝")
        .accessibilityIdentifier(identifier)
    }
}

/// The Agents, those of one answer on one line: who gets it, and for the
/// others why not.
struct PanelAgents: View {
    let marks: [AgentMark]

    struct Row: Equatable {
        var titles: [String]
        var ready: Bool
        /// Why not; for those that get it, what to know all the same.
        var why: [String]
        var help: String
    }

    static func rows(_ marks: [AgentMark]) -> [Row] {
        var rows: [Row] = []
        for mark in marks {
            let same = Set(mark.reasons.map(\.why)).count == 1
            let reasons = mark.reasons.map { reason in
                // "已写进…；但是…": where it went is for the tooltip.
                mark.ready ? (place: reason.place, why: reason.why.split(separator: "；").dropFirst().joined(separator: "；"))
                    : (place: reason.place, why: reason.why)
            }
            let why = reasons.filter { !$0.why.isEmpty }.map { same ? $0.why : "\($0.place)：\($0.why)" }
            let shown = same ? Array(why.prefix(1)) : why
            if let index = rows.firstIndex(where: { $0.ready == mark.ready && $0.why == shown }) {
                rows[index].titles.append(mark.title)
                rows[index].help += "\n" + mark.help
            } else {
                rows.append(Row(titles: [mark.title], ready: mark.ready, why: shown, help: mark.help))
            }
        }
        return rows.filter(\.ready) + rows.filter { !$0.ready }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: AeroricSpace.l) {
            ForEach(Self.rows(marks), id: \.titles) { row in
                HStack(alignment: .top, spacing: AeroricSpace.m) {
                    Image(systemName: row.ready ? "checkmark" : "minus")
                        .font(.system(size: 10, weight: .bold))
                        .foregroundStyle(row.ready ? AeroricColor.success : AeroricColor.textTertiary)
                        .frame(width: 14, height: 16)
                        .accessibilityLabel(row.ready ? "能用" : "用不上")
                    VStack(alignment: .leading, spacing: AeroricSpace.xs) {
                        FlowLayout(spacing: AeroricSpace.l) {
                            ForEach(row.titles, id: \.self) { title in
                                HStack(spacing: AeroricSpace.s) {
                                    HarnessLogo(harness: AgentLogos.harness(title), agent: AgentLogos.harness(title), size: 13)
                                    Text(title)
                                }
                                .frame(height: 16)
                            }
                        }
                        .font(.system(size: AeroricType.secondary, weight: .medium))
                        .foregroundStyle(row.ready ? AeroricColor.text : AeroricColor.textSecondary)
                        .opacity(row.ready ? 1 : 0.75)
                        ForEach(row.why, id: \.self) { why in
                            Text(why)
                                .font(.system(size: AeroricType.caption))
                                .foregroundStyle(AeroricColor.textSecondary)
                                .fixedSize(horizontal: false, vertical: true)
                                .textSelection(.enabled)
                        }
                    }
                }
                .help(row.help)
                .accessibilityElement(children: .combine)
            }
        }
    }
}

/// A place on this Mac, and a way there.
struct PanelPath: View {
    let path: String
    let identifier: String

    var body: some View {
        HStack(spacing: AeroricSpace.m) {
            Text(homePath(path))
                .font(.system(size: AeroricType.caption))
                .foregroundStyle(AeroricColor.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
            Spacer(minLength: 0)
            RevealButton(path: path, identifier: identifier)
        }
    }
}
