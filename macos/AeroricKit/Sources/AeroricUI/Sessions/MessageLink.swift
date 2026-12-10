import Foundation
import SwiftUI

/// 2026-12-10 (user): files and web pages named in a session open inside
/// the app on a click — a file in the project's file tab, a page in a web
/// tab. Pure rules here; the window decides where they open
/// (`OpenMessageLink`).
public enum MessageLink {
    public enum Target: Equatable, Sendable {
        case web(URL)
        /// As written: project-relative or absolute, maybe with `:line`.
        case file(String)
    }

    /// The scheme inline code that names a file is linked with.
    static let fileScheme = "aeroric-file"

    /// What a clicked link points at; nil leaves it to the system
    /// (`mailto:`) or to nothing (an anchor, another scheme).
    public static func target(_ url: URL) -> Target? {
        switch url.scheme?.lowercased() {
        case "http", "https":
            return .web(url)
        case "file":
            return .file(url.path)
        case fileScheme:
            let raw = String(url.absoluteString.dropFirst(fileScheme.count + 1))
            return (raw.removingPercentEncoding ?? raw).isEmpty ? nil : .file(raw.removingPercentEncoding ?? raw)
        case nil:
            let text = url.relativeString.removingPercentEncoding ?? url.relativeString
            guard !text.isEmpty, !text.hasPrefix("#") else { return nil }
            return .file(text)
        default:
            return nil
        }
    }

    /// The link for inline code that names a file.
    static func fileURL(_ path: String) -> URL? {
        let encoded = path.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed) ?? path
        return URL(string: "\(fileScheme):\(encoded)")
    }

    /// Extensions a bare `name.ext` in inline code must have to count as a
    /// file (`store.save` is code, `Package.swift` is a file).
    static let fileExtensions: Set<String> = [
        "swift", "rs", "py", "md", "markdown", "json", "jsonl", "yaml", "yml", "toml", "ts", "tsx", "js", "jsx",
        "mjs", "cjs", "go", "java", "kt", "kts", "c", "h", "cc", "cpp", "hpp", "m", "mm", "sh", "zsh", "bash",
        "txt", "html", "htm", "css", "scss", "sql", "png", "jpg", "jpeg", "gif", "svg", "webp", "pdf", "lock",
        "xml", "plist", "ipynb", "cfg", "ini", "env", "csv", "tsv", "log", "proto", "gradle", "rb", "php", "vue",
        "dart", "lua", "r", "pbxproj", "xcconfig", "entitlements", "strings", "dockerfile", "conf", "pt", "onnx",
    ]

    /// Whether inline code names a file: no spaces or scheme; a path with
    /// a `/` whose last part has an extension, or a bare name with a known
    /// one; an optional `:line` or `:line:column` after it.
    public static func looksLikePath(_ code: String) -> Bool {
        let text = code.trimmingCharacters(in: .whitespaces)
        guard (2...300).contains(text.count), !text.contains(where: \.isWhitespace),
              !text.contains("://"), !text.hasPrefix("-"), !text.contains("("), !text.contains("=") else { return false }
        let path = withoutLine(text)
        let last = (path as NSString).lastPathComponent
        let ext = (last as NSString).pathExtension.lowercased()
        guard !ext.isEmpty, ext.first?.isLetter == true, ext.count <= 12,
              (last as NSString).deletingPathExtension.isEmpty == false else { return false }
        return path.contains("/") || fileExtensions.contains(ext)
    }

    /// `a/b.swift:12:3` → `a/b.swift`.
    public static func withoutLine(_ path: String) -> String {
        var parts = path.split(separator: ":", omittingEmptySubsequences: false).map(String.init)
        while parts.count > 1, let tail = parts.last, !tail.isEmpty, tail.allSatisfy(\.isNumber) { parts.removeLast() }
        return parts.joined(separator: ":")
    }

    /// The file-tab path for `path` in a project at `projectPath` with its
    /// linked folders: a relative path as it is (less `./`), an absolute one
    /// inside the project made relative, one inside a linked folder as that
    /// folder's tree path; nil for anything else.
    public static func treePath(_ path: String, projectPath: String, linked: [String]) -> String? {
        var file = withoutLine(path)
        if file.hasPrefix("~/") { file = NSHomeDirectory() + String(file.dropFirst(1)) }
        guard file.hasPrefix("/") else {
            while file.hasPrefix("./") { file.removeFirst(2) }
            return file.isEmpty || file.hasPrefix("../") ? nil : file
        }
        let root = projectPath.hasSuffix("/") ? String(projectPath.dropLast()) : projectPath
        if file.hasPrefix(root + "/") { return String(file.dropFirst(root.count + 1)) }
        for folder in linked {
            let base = folder.hasSuffix("/") ? String(folder.dropLast()) : folder
            if file.hasPrefix(base + "/") {
                return LinkedFolderPath.node(folder: base, relative: String(file.dropFirst(base.count + 1)))
            }
        }
        return nil
    }
}

/// Where the window opens a clicked link; true when it did.
public struct OpenMessageLink: @unchecked Sendable {
    public let open: @MainActor (MessageLink.Target) -> Bool
    public init(_ open: @escaping @MainActor (MessageLink.Target) -> Bool) { self.open = open }
}

private struct OpenMessageLinkKey: EnvironmentKey {
    static let defaultValue: OpenMessageLink? = nil
}

public extension EnvironmentValues {
    var openMessageLink: OpenMessageLink? {
        get { self[OpenMessageLinkKey.self] }
        set { self[OpenMessageLinkKey.self] = newValue }
    }
}
