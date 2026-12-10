import SwiftUI

/// 2026-12-08: Aeroric's own two-tone icons, on a 24-unit grid: a soft filled
/// shape behind, rounded strokes in front, each with its own colour.
public enum AeroricGlyph: String, CaseIterable, Sendable {
    case info, progress, changes, files, git
    case command, edit, web, desktop, plug, crew, thought, tool
    case context, output, memory

    public var tint: Color {
        switch self {
        case .info, .web, .context: AeroricHue.sky
        case .progress, .plug, .memory: AeroricHue.jade
        case .changes, .edit, .output: AeroricHue.amber
        case .files, .thought: AeroricHue.iris
        case .git, .desktop: AeroricHue.coral
        case .command: AeroricHue.indigo
        case .crew: AeroricHue.rose
        case .tool: AeroricHue.slate
        }
    }

    /// The soft shape behind.
    func back(_ path: inout Path) {
        switch self {
        case .info, .web, .context: path.addEllipse(in: .init(x: 5, y: 5, width: 16, height: 16))
        case .progress: path.addRoundedRect(in: .init(x: 8, y: 4, width: 13, height: 17), cornerSize: .init(width: 4, height: 4))
        case .changes: path.addRoundedRect(in: .init(x: 7, y: 7, width: 14, height: 14), cornerSize: .init(width: 5, height: 5))
        case .files: path.addRoundedRect(in: .init(x: 5, y: 9, width: 16, height: 12), cornerSize: .init(width: 4, height: 4))
        case .git: path.addEllipse(in: .init(x: 9, y: 3, width: 12, height: 12))
        case .command, .desktop: path.addRoundedRect(in: .init(x: 5, y: 7, width: 17, height: 13), cornerSize: .init(width: 4, height: 4))
        case .edit: path.addRoundedRect(in: .init(x: 5, y: 10, width: 14, height: 11), cornerSize: .init(width: 4, height: 4))
        case .plug: path.addRoundedRect(in: .init(x: 8, y: 8, width: 11, height: 11), cornerSize: .init(width: 4, height: 4))
        case .crew: path.addEllipse(in: .init(x: 10, y: 8, width: 12, height: 13))
        case .thought: path.addEllipse(in: .init(x: 6, y: 4, width: 15, height: 14))
        case .tool: path.addEllipse(in: .init(x: 8, y: 8, width: 12, height: 12))
        case .output: path.addRoundedRect(in: .init(x: 7, y: 5, width: 14, height: 16), cornerSize: .init(width: 4, height: 4))
        case .memory: path.addRoundedRect(in: .init(x: 8, y: 5, width: 12, height: 16), cornerSize: .init(width: 6, height: 6))
        }
    }

    /// The strokes in front.
    func front(_ path: inout Path) {
        func line(_ points: CGFloat...) {
            path.move(to: .init(x: points[0], y: points[1]))
            for i in stride(from: 2, to: points.count, by: 2) { path.addLine(to: .init(x: points[i], y: points[i + 1])) }
        }
        func round(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ r: CGFloat) {
            path.addRoundedRect(in: .init(x: x, y: y, width: w, height: h), cornerSize: .init(width: r, height: r))
        }
        func circle(_ x: CGFloat, _ y: CGFloat, _ r: CGFloat) {
            path.addEllipse(in: .init(x: x - r, y: y - r, width: r * 2, height: r * 2))
        }
        func curve(_ x: CGFloat, _ y: CGFloat, _ cx: CGFloat, _ cy: CGFloat, _ dx: CGFloat, _ dy: CGFloat, _ ex: CGFloat, _ ey: CGFloat) {
            path.move(to: .init(x: x, y: y))
            path.addCurve(to: .init(x: ex, y: ey), control1: .init(x: cx, y: cy), control2: .init(x: dx, y: dy))
        }
        switch self {
        case .info: circle(11, 11, 8); line(11, 10.5, 11, 15); line(11, 7.2, 11, 7.3)
        case .progress: line(4, 6.5, 5.5, 8, 8, 5); line(11.5, 6.5, 18, 6.5); line(4, 13, 5.5, 14.5, 8, 11.5); line(11.5, 13, 18, 13); line(11.5, 19, 16, 19); line(5.8, 19, 5.9, 19)
        case .changes: round(3, 3, 15, 15, 4.5); line(7.5, 8, 13.5, 8); line(10.5, 5.2, 10.5, 10.8); line(7.5, 14, 13.5, 14)
        case .files: path.move(to: .init(x: 3, y: 16)); path.addLine(to: .init(x: 3, y: 7)); path.addQuadCurve(to: .init(x: 5.5, y: 4.5), control: .init(x: 3, y: 4.5)); path.addLine(to: .init(x: 8.5, y: 4.5)); path.addLine(to: .init(x: 11, y: 7)); path.addLine(to: .init(x: 16.5, y: 7)); path.addQuadCurve(to: .init(x: 19, y: 9.5), control: .init(x: 19, y: 7)); path.addLine(to: .init(x: 19, y: 15.5)); path.addQuadCurve(to: .init(x: 16.5, y: 18), control: .init(x: 19, y: 18)); path.addLine(to: .init(x: 5.5, y: 18)); path.addQuadCurve(to: .init(x: 3, y: 15.5), control: .init(x: 3, y: 18))
        case .git: circle(6.5, 5.5, 2.5); circle(6.5, 18.5, 2.5); circle(16.5, 8.5, 2.5); line(6.5, 8, 6.5, 16); curve(16.5, 11, 16.5, 14.5, 12, 13.5, 6.5, 15)
        case .command: round(2.5, 4, 17, 14, 4); line(6.5, 8.5, 9.5, 11, 6.5, 13.5); line(11.5, 14, 15, 14)
        case .edit: line(4, 20, 5, 15.5, 15.5, 5, 19, 8.5, 8.5, 19, 4, 20); line(13, 7.5, 16.5, 11)
        case .web: circle(11, 11, 8); line(3, 11, 19, 11); curve(11, 3, 5.5, 8, 5.5, 14, 11, 19); curve(11, 3, 16.5, 8, 16.5, 14, 11, 19)
        case .desktop: round(2.5, 4, 17, 11.5, 3.5); line(7.5, 19.5, 14.5, 19.5); line(11, 15.5, 11, 19.5)
        case .plug: line(8, 3, 8, 7); line(14, 3, 14, 7); path.move(to: .init(x: 5, y: 7)); path.addLine(to: .init(x: 17, y: 7)); path.addLine(to: .init(x: 17, y: 10)); path.addCurve(to: .init(x: 5, y: 10), control1: .init(x: 17, y: 18), control2: .init(x: 5, y: 18)); path.closeSubpath(); line(11, 16, 11, 21)
        case .crew: circle(8, 7.5, 3.5); curve(2.5, 19, 2.5, 11.5, 13.5, 11.5, 13.5, 19); curve(14.5, 4.5, 19, 5, 19, 10, 14.8, 10.6); curve(17, 13.5, 19.5, 14.5, 20.5, 16.5, 20.5, 19)
        case .thought: path.move(to: .init(x: 8, y: 16)); path.addCurve(to: .init(x: 7, y: 5), control1: .init(x: 1.5, y: 15), control2: .init(x: 1.5, y: 5.5)); path.addCurve(to: .init(x: 16, y: 6), control1: .init(x: 9, y: 1.5), control2: .init(x: 15, y: 2)); path.addCurve(to: .init(x: 15, y: 16), control1: .init(x: 21, y: 7), control2: .init(x: 20.5, y: 15.5)); path.closeSubpath(); circle(7, 19.5, 1.1)
        case .tool: line(4, 20, 11.5, 12.5); path.move(to: .init(x: 19.5, y: 7.5)); path.addCurve(to: .init(x: 11, y: 8), control1: .init(x: 19, y: 14), control2: .init(x: 10, y: 14)); path.addCurve(to: .init(x: 16.5, y: 4), control1: .init(x: 11, y: 5), control2: .init(x: 14, y: 3)); path.addLine(to: .init(x: 14.8, y: 7)); path.addLine(to: .init(x: 16.5, y: 9)); path.closeSubpath()
        case .context: path.addArc(center: .init(x: 11, y: 12), radius: 8, startAngle: .degrees(150), endAngle: .degrees(30), clockwise: false); line(11, 12.5, 14.5, 8.5)
        case .output: round(4, 3, 13, 16, 4); line(10.5, 7, 10.5, 14); line(7.5, 11.2, 10.5, 14.2, 13.5, 11.2)
        case .memory: path.move(to: .init(x: 5.5, y: 3.5)); path.addLine(to: .init(x: 15.5, y: 3.5)); path.addLine(to: .init(x: 15.5, y: 19)); path.addLine(to: .init(x: 10.5, y: 15.5)); path.addLine(to: .init(x: 5.5, y: 19)); path.closeSubpath()
        }
    }
}

/// Bright colours with a meaning of their own in the conversation: which kind
/// of step a row is, whose session it is. Status keeps `AeroricColor`'s.
public enum AeroricHue {
    public static let sky = AeroricColor.dynamic(light: .rgb(0x1C7FE0), dark: .rgb(0x62B8FF))
    public static let jade = AeroricColor.dynamic(light: .rgb(0x0B8F6C), dark: .rgb(0x4ADFB0))
    public static let iris = AeroricColor.dynamic(light: .rgb(0x7A58EA), dark: .rgb(0xB39DFF))
    public static let indigo = AeroricColor.dynamic(light: .rgb(0x4B5BE0), dark: .rgb(0x93A2FF))
    public static let amber = AeroricColor.dynamic(light: .rgb(0xB86A00), dark: .rgb(0xFFC14D))
    public static let coral = AeroricColor.dynamic(light: .rgb(0xD9502E), dark: .rgb(0xFF9A7A))
    public static let rose = AeroricColor.dynamic(light: .rgb(0xCF3F7C), dark: .rgb(0xFF8FB8))
    public static let slate = AeroricColor.dynamic(light: .rgb(0x5B6B82), dark: .rgb(0x9DB0C8))
}

public struct GlyphIcon: View {
    let glyph: AeroricGlyph
    let size: CGFloat
    var color: Color?

    public init(_ glyph: AeroricGlyph, size: CGFloat = 16, color: Color? = nil) {
        self.glyph = glyph
        self.size = size
        self.color = color
    }

    public var body: some View {
        let tint = color ?? glyph.tint
        let unit = size / 24
        let scale = CGAffineTransform(scaleX: unit, y: unit)
        ZStack {
            Path { glyph.back(&$0) }.applying(scale).fill(tint.opacity(0.28))
            Path { glyph.front(&$0) }.applying(scale)
                .stroke(tint, style: StrokeStyle(lineWidth: max(1.1, 1.9 * unit), lineCap: .round, lineJoin: .round))
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

public extension AeroricHue {
    /// A steady colour for an SF Symbol that has no glyph of its own yet.
    static func of(_ symbol: String) -> Color {
        switch symbol {
        case "cpu", "hammer": return iris
        case "lock.shield", "lock", "flask": return jade
        case "brain", "person.2": return rose
        case "folder": return amber
        case "safari", "gauge.with.dots.needle.33percent": return sky
        default:
            let all = [sky, jade, iris, amber, coral, rose, indigo]
            return all[symbol.unicodeScalars.reduce(0) { $0 &+ Int($1.value) } % all.count]
        }
    }
}

/// A glyph on its tinted tile, for rows and card headers.
public struct GlyphTile: View {
    let glyph: AeroricGlyph
    let size: CGFloat
    public init(_ glyph: AeroricGlyph, size: CGFloat = 22) { self.glyph = glyph; self.size = size }
    public var body: some View {
        GlyphIcon(glyph, size: size * 0.66)
            .frame(width: size, height: size)
            .background(glyph.tint.opacity(0.13), in: RoundedRectangle(cornerRadius: size * 0.32, style: .continuous))
    }
}
