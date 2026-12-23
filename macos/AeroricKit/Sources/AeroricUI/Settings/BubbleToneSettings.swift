import SwiftUI

/// 外观 › 我的消息颜色 (2026-12-10): a row of swatches, 自定义 with a
/// colour for light and one for dark, and a preview bubble.
struct BubbleToneSettingsRow: View {
    @AppStorage(BubbleTone.storageKey) private var toneRaw = BubbleTone.sky.rawValue
    @AppStorage(BubbleTone.customLightKey) private var customLight = ""
    @AppStorage(BubbleTone.customDarkKey) private var customDark = ""
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast

    private var tone: BubbleTone { BubbleTone(rawValue: toneRaw) ?? .sky }
    private var dark: Bool { scheme == .dark }

    var body: some View {
        SettingsRow("我的消息颜色", detail: "会话里你发出的消息的底色。浅色和深色主题各用一种。") {
            VStack(alignment: .trailing, spacing: AeroricSpace.m) {
                HStack(spacing: AeroricSpace.s) {
                    ForEach(BubbleTone.allCases) { swatch($0) }
                }
                if tone == .custom { customPickers }
                if !BubbleTone.readable(current, dark: dark, look: AeroricPalette.shared.look,
                                        systemContrast: contrast == .increased) {
                    Label("这个颜色上的文字不够清楚", systemImage: "exclamationmark.circle")
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.warning)
                        .accessibilityIdentifier("settings.appearance.bubble-tone.warning")
                }
                Text("帮我排查一下这个问题")
                    .font(.system(size: AeroricType.secondary))
                    .foregroundStyle(AeroricColor.text)
                    .padding(.horizontal, AeroricSpace.l)
                    .padding(.vertical, AeroricSpace.m)
                    .messageBubbleSurface(in: AeroricRadius.shape(MessageBubble.userRadius))
                    .padding(.vertical, AeroricSpace.xs)
                    .accessibilityLabel("消息预览")
                    .accessibilityIdentifier("settings.appearance.bubble-tone.preview")
            }
        }
    }

    private var current: BubbleTone.Pair {
        BubbleTone.pair(raw: toneRaw, customLight: customLight, customDark: customDark, dark: dark)
    }

    private func swatch(_ choice: BubbleTone) -> some View {
        let selected = tone == choice
        let pair = BubbleTone.pair(raw: choice.rawValue, customLight: customLight, customDark: customDark, dark: dark)
        return Button {
            if choice == .custom { seedCustom() }
            toneRaw = choice.rawValue
        } label: {
            VStack(spacing: AeroricSpace.xs) {
                ZStack {
                    Circle().fill(BubbleTone.color(pair.start))
                    Circle().strokeBorder(AeroricColor.separator3, lineWidth: 0.5)
                    if choice == .custom {
                        Image(systemName: "paintpalette")
                            .font(.system(size: 9))
                            .foregroundStyle(AeroricColor.textSecondary)
                    }
                }
                .frame(width: 22, height: 22)
                .padding(3)
                .overlay(Circle().strokeBorder(selected ? AeroricColor.accent : .clear, lineWidth: 2))
                Text(choice.title)
                    .font(.system(size: AeroricType.caption))
                    .foregroundStyle(selected ? AeroricColor.text : AeroricColor.textSecondary)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("我的消息颜色：\(choice.title)")
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier("settings.appearance.bubble-tone.\(choice.rawValue)")
    }

    /// 自定义 starts from what is shown now.
    private func seedCustom() {
        if BubbleTone.hex(customLight) == nil {
            customLight = BubbleTone.string(BubbleTone.pair(raw: toneRaw, customLight: "", customDark: "", dark: false).start)
        }
        if BubbleTone.hex(customDark) == nil {
            customDark = BubbleTone.string(BubbleTone.pair(raw: toneRaw, customLight: "", customDark: "", dark: true).start)
        }
    }

    private var customPickers: some View {
        HStack(spacing: AeroricSpace.l) {
            picker("浅色主题", text: $customLight, fallback: BubbleTone.sky.preset(dark: false).start, id: "light")
            picker("深色主题", text: $customDark, fallback: BubbleTone.sky.preset(dark: true).start, id: "dark")
        }
    }

    private func picker(_ title: String, text: Binding<String>, fallback: UInt32, id: String) -> some View {
        let color = Binding<Color>(
            get: { BubbleTone.color(BubbleTone.hex(text.wrappedValue) ?? fallback) },
            set: { if let hex = BubbleTone.hex(of: $0) { text.wrappedValue = BubbleTone.string(hex) } })
        return ColorPicker(title, selection: color, supportsOpacity: false)
            .foregroundStyle(AeroricColor.textSecondary)
            .fixedSize()
            .accessibilityIdentifier("settings.appearance.bubble-tone.custom.\(id)")
    }
}
