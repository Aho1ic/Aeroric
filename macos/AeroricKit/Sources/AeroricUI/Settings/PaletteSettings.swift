import SwiftUI

/// 外观 › 主题, 2026-12-22: 对比度, a preset for each theme, and what the
/// two look like. Chosen here, drawn by `AeroricPalette`.
struct PaletteSettingsRows: View {
    @AppStorage(AeroricPalette.contrastKey) private var contrastRaw = PaletteContrast.standard.rawValue
    @AppStorage(AeroricPalette.lightKey) private var lightRaw = PalettePreset.standard.rawValue
    @AppStorage(AeroricPalette.darkKey) private var darkRaw = PalettePreset.standard.rawValue

    var body: some View {
        SettingsRow("对比度", detail: Self.contrastDetail) {
            CapsuleSlider(selection: $contrastRaw, groupTitle: "对比度", identifier: "settings.appearance.contrast",
                          segments: PaletteContrast.allCases.map { .init(value: $0.rawValue, title: $0.title) })
            .fixedSize()
        }
        presetRow("浅色配色", $lightRaw, id: "light")
        presetRow("深色配色", $darkRaw, id: "dark")
        SettingsRow("预览") { PalettePreview() }
            // As for the theme: after the pill's slide, which the redraw of
            // every window would cut short.
            .onChange(of: [contrastRaw, lightRaw, darkRaw]) { _, _ in
                Task { @MainActor in
                    try? await Task.sleep(for: .milliseconds(320))
                    AeroricPalette.shared.reload()
                }
            }
    }

    static let contrastDetail = "高对比度：文字和状态色更清楚，侧栏和卡片不透明。系统“增强对比度”开启时总是高对比度。"

    private func presetRow(_ title: String, _ selection: Binding<String>, id: String) -> some View {
        SettingsRow(title, detail: "\(title.prefix(2))主题的页面底色、文字和强调色。") {
            CapsuleSlider(selection: selection, groupTitle: title, identifier: "settings.appearance.palette.\(id)",
                          segments: PalettePreset.allCases.map { .init(value: $0.rawValue, title: $0.title) })
            .fixedSize()
        }
    }
}

/// A small page in each theme's colours, whichever theme the app is in.
struct PalettePreview: View {
    @Environment(\.colorSchemeContrast) private var contrast

    var body: some View {
        let look = AeroricPalette.shared.look
        HStack(spacing: AeroricSpace.l) {
            ForEach([false, true], id: \.self) { dark in
                VStack(spacing: AeroricSpace.xs) {
                    PalettePreviewCard(look: look, dark: dark, systemContrast: contrast == .increased)
                    Text(dark ? "深色" : "浅色")
                        .font(.system(size: AeroricType.caption))
                        .foregroundStyle(AeroricColor.textTertiary)
                }
            }
        }
        .padding(.vertical, AeroricSpace.xs)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("浅色和深色配色的预览")
        .accessibilityIdentifier("settings.appearance.palette.preview")
    }
}

private struct PalettePreviewCard: View {
    let look: PaletteLook
    let dark: Bool
    let systemContrast: Bool

    private func ink(_ role: AeroricRole) -> Color {
        Color(nsColor: AeroricPalette.swatch(role, look, dark: dark, systemContrast: systemContrast).nsColor)
    }

    var body: some View {
        let shape = AeroricRadius.shape(AeroricRadius.m)
        VStack(alignment: .leading, spacing: AeroricSpace.s) {
            HStack(spacing: AeroricSpace.s) {
                Text("修好登录超时").foregroundStyle(ink(.text))
                    .font(.system(size: AeroricType.secondary, weight: .medium))
                Spacer(minLength: 0)
                Text("3 分钟前").foregroundStyle(ink(.textTertiary))
            }
            Text("改了 2 个文件，测试通过").foregroundStyle(ink(.textSecondary))
            VStack(alignment: .leading, spacing: 0) {
                line("- timeout = 5", ink(.danger), 0.08)
                line("+ timeout = 30", ink(.teal), 0.12)
            }
            .background(ink(.layer1))
            .clipShape(AeroricRadius.shape(AeroricRadius.s))
            HStack(spacing: AeroricSpace.s) {
                Text("查看改动").foregroundStyle(ink(.accent))
                Spacer(minLength: 0)
                Text("提交").foregroundStyle(ink(.onPrimary))
                    .padding(.horizontal, AeroricSpace.m)
                    .frame(height: 20)
                    .background(ink(.primary), in: Capsule(style: .continuous))
            }
        }
        .font(.system(size: AeroricType.caption))
        .lineLimit(1)
        .padding(AeroricSpace.l)
        .frame(width: 196)
        .background(ink(.canvas), in: shape)
        .overlay(shape.strokeBorder(ink(.separator2), lineWidth: 1))
    }

    /// As a changed line in a session (`DiffText`): the ink over a tint of itself.
    private func line(_ text: String, _ ink: Color, _ tint: Double) -> some View {
        Text(text)
            .font(AeroricType.mono(AeroricType.caption))
            .foregroundStyle(ink)
            .padding(.horizontal, AeroricSpace.s)
            .frame(maxWidth: .infinity, minHeight: 20, maxHeight: 20, alignment: .leading)
            .background(ink.opacity(tint))
    }
}
