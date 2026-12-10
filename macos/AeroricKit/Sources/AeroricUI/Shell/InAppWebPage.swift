import AppKit
import SwiftUI
import WebKit

/// 2026-12-10 (user): a web page named in a session, opened in a tab of
/// the app. A plain reader: back, forward, reload, the address, and 在浏览器中
/// 打开. Its own non-persistent website data, so nothing it loads keeps
/// cookies past the tab or sees the person's browser sign-ins; no script
/// bridge into the app. Links inside it stay in it; a page asking for a new
/// window opens in the same tab.
struct InAppWebPage: View {
    let url: URL
    @State private var page = WebPageState()

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: AeroricSpace.s) {
                NativeIconButton(systemImage: "chevron.left", label: "后退", identifier: "web.back") { page.view?.goBack() }
                    .disabled(!page.canGoBack)
                NativeIconButton(systemImage: "chevron.right", label: "前进", identifier: "web.forward") {
                    page.view?.goForward()
                }
                .disabled(!page.canGoForward)
                NativeIconButton(systemImage: page.loading ? "xmark" : "arrow.clockwise",
                                 label: page.loading ? "停止" : "重新载入", identifier: "web.reload") {
                    if page.loading { page.view?.stopLoading() } else { page.view?.reload() }
                }
                HStack(spacing: AeroricSpace.s) {
                    Image(systemName: page.secure ? "lock.fill" : "globe")
                        .font(.system(size: 10))
                        .foregroundStyle(AeroricColor.textTertiary)
                    Text(page.title.isEmpty ? (page.address ?? url).absoluteString : page.title)
                        .font(.system(size: AeroricType.secondary))
                        .foregroundStyle(AeroricColor.textSecondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .help((page.address ?? url).absoluteString)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, AeroricSpace.m)
                .frame(height: 26)
                .background(AeroricColor.layer2, in: Capsule(style: .continuous))
                Button {
                    NSWorkspace.shared.open(page.address ?? url)
                } label: {
                    Label("在浏览器中打开", systemImage: "safari")
                }
                .buttonStyle(AeroricCapsuleButtonStyle(.tinted, compact: true))
                .fixedSize()
                .accessibilityIdentifier("web.open-in-browser")
            }
            .padding(.horizontal, AeroricSpace.l)
            .padding(.vertical, AeroricSpace.s)
            .overlay(alignment: .bottom) {
                if page.loading {
                    ProgressView(value: page.progress)
                        .progressViewStyle(.linear)
                        .tint(AeroricColor.accent)
                        .frame(height: 2)
                }
            }
            Divider()
            WebPageView(url: url, page: page)
        }
        .accessibilityIdentifier("web.page")
    }
}

/// What the toolbar reads from the web view.
@MainActor @Observable
final class WebPageState {
    @ObservationIgnored weak var view: WKWebView?
    var canGoBack = false
    var canGoForward = false
    var loading = false
    var progress = 0.0
    var title = ""
    var address: URL?
    var secure: Bool { address?.scheme == "https" }
    @ObservationIgnored var observations: [NSKeyValueObservation] = []
}

private struct WebPageView: NSViewRepresentable {
    let url: URL
    let page: WebPageState

    func makeNSView(context: Context) -> WKWebView {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        let view = WKWebView(frame: .zero, configuration: configuration)
        view.navigationDelegate = context.coordinator
        view.uiDelegate = context.coordinator
        view.allowsBackForwardNavigationGestures = true
        view.setAccessibilityIdentifier("web.view")
        page.view = view
        let update: @Sendable (WKWebView) -> Void = { [weak page] web in
            Task { @MainActor in
                guard let page else { return }
                page.canGoBack = web.canGoBack
                page.canGoForward = web.canGoForward
                page.loading = web.isLoading
                page.progress = web.estimatedProgress
                page.title = web.title ?? ""
                page.address = web.url
            }
        }
        page.observations = [
            view.observe(\.canGoBack) { web, _ in update(web) },
            view.observe(\.canGoForward) { web, _ in update(web) },
            view.observe(\.isLoading) { web, _ in update(web) },
            view.observe(\.estimatedProgress) { web, _ in update(web) },
            view.observe(\.title) { web, _ in update(web) },
            view.observe(\.url) { web, _ in update(web) },
        ]
        view.load(URLRequest(url: url))
        return view
    }

    func updateNSView(_ view: WKWebView, context: Context) {}

    func makeCoordinator() -> Coordinator { Coordinator() }

    final class Coordinator: NSObject, WKNavigationDelegate, WKUIDelegate {
        /// Only web addresses load here; anything else (mailto:, an app's
        /// own scheme) goes to the system.
        func webView(_ webView: WKWebView,
                     decidePolicyFor navigationAction: WKNavigationAction) async -> WKNavigationActionPolicy {
            guard let url = navigationAction.request.url else { return .cancel }
            switch url.scheme?.lowercased() {
            case "http", "https", "about", "blob", "data":
                return .allow
            default:
                if url.scheme?.lowercased() == "mailto" { NSWorkspace.shared.open(url) }
                return .cancel
            }
        }

        /// A link asking for a new window opens in this tab.
        func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                     for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
            if navigationAction.targetFrame == nil { webView.load(navigationAction.request) }
            return nil
        }
    }
}
