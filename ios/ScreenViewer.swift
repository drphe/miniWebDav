import AVFoundation
import SwiftUI
import WebKit

func screenCameraPermission() async -> Bool {
    await AVCaptureDevice.requestAccess(for: .video)
}

struct ScreenFlow: Identifiable {
    let id = UUID()
}

struct ScreenInvitation {
    let viewer: URL
    let host: URL

    init(_ code: String) throws {
        guard var parts = URLComponents(string: code),
              let scheme = parts.scheme?.lowercased(), scheme == "http" || scheme == "https",
              parts.user == nil, parts.password == nil, parts.query == nil, parts.fragment == nil,
              (1...65535).contains(parts.port ?? (scheme == "https" ? 443 : 80))
        else { throw failure("Hãy quét mã QR ở tab Màn hình phụ trên PC.") }
        let path = parts.percentEncodedPath.split(separator: "/", omittingEmptySubsequences: false)
        guard path.count == 4, path[0].isEmpty, path[1] == ".screen", path[3].isEmpty,
              path[2].utf8.count == 32, path[2].utf8.allSatisfy({
                  (65...90).contains($0) || (97...122).contains($0) || (48...57).contains($0) || $0 == 45 || $0 == 95
              }) else { throw failure("Hãy quét mã QR ở tab Màn hình phụ trên PC.") }
        parts.scheme = scheme
        guard let viewer = parts.url, let server = parts.host, !server.isEmpty else {
            throw failure("Địa chỉ PC không hợp lệ.")
        }
        self.viewer = viewer
        parts.path = "/"
        guard let host = parts.url else { throw failure("Địa chỉ PC không hợp lệ.") }
        self.host = host
    }
}

struct ScreenFlowView: View {
    let accounts: [Account]
    @Environment(\.dismiss) private var dismiss
    @State private var invitation: ScreenInvitation?
    @State private var scanning = UUID()
    @State private var error: String?

    var body: some View {
        Group {
            if let invitation {
                ScreenPlayback(link: invitation, accounts: accounts) { dismiss() }
            } else {
                NavigationStack {
                    QRScanner { code in
                        do { invitation = try ScreenInvitation(code) }
                        catch { self.error = error.localizedDescription }
                    } onError: { error = $0 }
                    .id(scanning)
                    .ignoresSafeArea(edges: .bottom)
                    .navigationTitle("Quét mã Màn hình phụ")
                    .navigationBarTitleDisplayMode(.inline)
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) { Button("Hủy") { dismiss() } }
                    }
                }
            }
        }
        .alert("Màn hình phụ", isPresented: Binding(get: { error != nil }, set: { if !$0 { error = nil } })) {
            Button("Quét lại") { scanning = UUID() }
            Button("Thoát", role: .cancel) { dismiss() }
        } message: { Text(error ?? "") }
    }
}

private struct ScreenFailure {
    let message: String
    var needsCertificate = false

    static var certificate: Self {
        Self(message: tr("Chưa xác minh được HTTPS của PC. Cài chứng chỉ để thử lại."), needsCertificate: true)
    }
}

private struct ScreenPlayback: View {
    let link: ScreenInvitation
    let accounts: [Account]
    let close: () -> Void
    @Environment(\.scenePhase) private var phase
    @Environment(\.accessibilityVoiceOverEnabled) private var voiceOver
    @State private var fill = false
    @State private var rotation: Int?
    @State private var landscape: Bool?
    @State private var menu = false
    @State private var dim = false
    @State private var touch = UUID()
    @State private var previousIdleState = false
    @State private var error: ScreenFailure?
    @State private var settingUpCertificate = false
    @State private var connectionID = UUID()
    @State private var scene: UIWindowScene?

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            ScreenWebView(link: link, accounts: accounts, fill: fill, rotation: rotation,
                          interacted: { reveal() }, geometry: { landscape in
                              guard self.landscape != landscape else { return }
                              self.landscape = landscape
                              if rotation == nil { orient(to: landscape ? .landscape : .portrait) }
                          }, attached: { connectedScene in
                              scene = connectedScene
                              if let landscape, rotation == nil { orient(to: landscape ? .landscape : .portrait) }
                          }, failed: { error = $0 })
                .id(connectionID)
                .ignoresSafeArea()
            if let error {
                VStack(spacing: 14) {
                    Image(systemName: "exclamationmark.triangle")
                    Text(error.message).multilineTextAlignment(.center)
                    if error.needsCertificate {
                        Button { settingUpCertificate = true } label: {
                            Label("Cài đặt cert", systemImage: "checkmark.shield")
                        }
                        .buttonStyle(.borderedProminent)
                    }
                    Button("Thoát", action: close).buttonStyle(.bordered)
                }
                .padding(20)
                .foregroundStyle(.white)
                .background(.black.opacity(0.85), in: RoundedRectangle(cornerRadius: 12))
                .padding(20)
            }
        }
        .overlay(alignment: .topTrailing) {
            VStack(alignment: .trailing, spacing: 8) {
                Button {
                    menu.toggle()
                    reveal()
                } label: {
                    Image(systemName: "gearshape")
                        .font(.system(size: 18, weight: .semibold))
                        .frame(width: 44, height: 44)
                        .background(.black.opacity(0.75), in: Circle())
                }
                .accessibilityLabel("Cài đặt toàn màn hình")
                .opacity(dim && !voiceOver && !menu ? 0.22 : 1)
                if menu {
                    VStack(alignment: .leading, spacing: 0) {
                        screenAction(fill ? "Vừa khung" : "Phủ kín", icon: fill ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right") {
                            fill.toggle()
                        }
                        screenAction("Xoay 90°", icon: "rotate.right") {
                            let effective = rotation ?? automaticRotation
                            rotation = (effective + 90) % 360
                        }
                        if rotation != nil {
                            screenAction("Xoay tự động", icon: "arrow.clockwise") {
                                rotation = nil
                                if let landscape { orient(to: landscape ? .landscape : .portrait) }
                            }
                        }
                        screenAction("Thoát", icon: "xmark", action: close)
                    }
                    .padding(8)
                    .background(.black.opacity(0.87), in: RoundedRectangle(cornerRadius: 10))
                }
            }
            .foregroundStyle(.white)
            .buttonStyle(.plain)
            .padding(10)
        }
        .sheet(isPresented: $settingUpCertificate) {
            ScreenCertificateSetup(host: link.host) { candidate in
                candidate.saveForQRConnections()
                settingUpCertificate = false
                error = nil
                connectionID = UUID()
            }
        }
        .statusBarHidden()
        .persistentSystemOverlays(.hidden)
        .onAppear {
            previousIdleState = UIApplication.shared.isIdleTimerDisabled
            UIApplication.shared.isIdleTimerDisabled = true
        }
        .onChange(of: phase) { phase in
            UIApplication.shared.isIdleTimerDisabled = phase == .active ? true : previousIdleState
        }
        .onDisappear {
            UIApplication.shared.isIdleTimerDisabled = previousIdleState
        }
        .task(id: touch) {
            do {
                try await Task.sleep(nanoseconds: 3_000_000_000)
                withAnimation(.easeOut(duration: 0.3)) { dim = true }
            } catch {}
        }
    }

    private var automaticRotation: Int {
        guard let landscape, let scene else { return 0 }
        return landscape == scene.interfaceOrientation.isLandscape ? 0 : 90
    }

    private func reveal() {
        withAnimation(.easeOut(duration: 0.15)) { dim = false }
        touch = UUID()
    }

    private func orient(to mask: UIInterfaceOrientationMask) {
        guard let scene else { return }
        scene.keyWindow?.rootViewController?.setNeedsUpdateOfSupportedInterfaceOrientations()
        scene.requestGeometryUpdate(.iOS(interfaceOrientations: mask))
    }

    private func screenAction(_ title: LocalizedStringKey, icon: String, action: @escaping () -> Void) -> some View {
        Button {
            menu = false
            reveal()
            action()
        } label: {
            Label(title, systemImage: icon).frame(minWidth: 138, minHeight: 42, alignment: .leading)
                .contentShape(Rectangle())
        }
    }
}

private struct ScreenCertificateSetup: View {
    let host: URL
    let install: (LocalCertificate) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var setupPort = ""
    @State private var candidate: LocalCertificate?
    @State private var error: String?
    @State private var request: UUID?
    @State private var started = false

    var body: some View {
        NavigationStack {
            Form {
                if let candidate {
                    CertificateDetails(candidate: candidate)
                    Button("Mã khớp · Cài chứng chỉ") { install(candidate) }.buttonStyle(.borderedProminent)
                } else {
                    Section("Địa chỉ PC") { Text(host.absoluteString) }
                    Section {
                        TextField("Cổng cài chứng chỉ (nếu cần)", text: $setupPort).keyboardType(.numberPad)
                        Button("Tải chứng chỉ") { request = UUID() }.disabled(request != nil)
                        if request != nil { ProgressView("Đang tải chứng chỉ…") }
                        if let error { Text(error).foregroundStyle(.red) }
                    }
                }
            }
            .tranferGlassPage()
            .navigationTitle("Chứng chỉ PC")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Hủy") { dismiss() } } }
        }
        .onAppear {
            if !started { started = true; request = UUID() }
        }
        .task(id: request) {
            guard request != nil else { return }
            error = nil
            defer { request = nil }
            do {
                let port = try LocalCertificate.setupPort(setupPort)
                let certificate = try await LocalCertificate.download(from: host, setupPort: port)
                try Task.checkCancellation()
                candidate = certificate
            } catch {
                if !Task.isCancelled { self.error = connectionMessage(error) }
            }
        }
    }
}

private final class ScreenWebContainer: WKWebView {
    var attached: ((UIWindowScene) -> Void)?
    override func didMoveToWindow() {
        super.didMoveToWindow()
        if let scene = window?.windowScene { attached?(scene) }
    }
}

private struct ScreenWebView: UIViewRepresentable {
    let link: ScreenInvitation
    let accounts: [Account]
    let fill: Bool
    let rotation: Int?
    let interacted: () -> Void
    let geometry: (Bool) -> Void
    let attached: (UIWindowScene) -> Void
    let failed: (ScreenFailure) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(view: self) }

    func makeUIView(context: Context) -> ScreenWebContainer {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.allowsInlineMediaPlayback = true
        configuration.userContentController.add(context.coordinator, name: "screenViewer")
        configuration.userContentController.addUserScript(WKUserScript(source: Self.bootstrap,
                                                        injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        let web = ScreenWebContainer(frame: .zero, configuration: configuration)
        web.navigationDelegate = context.coordinator
        web.attached = { scene in DispatchQueue.main.async { attached(scene) } }
        web.isOpaque = false
        web.backgroundColor = .black
        web.scrollView.backgroundColor = .black
        web.scrollView.contentInsetAdjustmentBehavior = .never
        web.scrollView.isScrollEnabled = false
        web.load(URLRequest(url: link.viewer, cachePolicy: .reloadIgnoringLocalCacheData))
        return web
    }

    func updateUIView(_ web: ScreenWebContainer, context: Context) {
        context.coordinator.view = self
        context.coordinator.apply(to: web)
    }

    static func dismantleUIView(_ web: ScreenWebContainer, coordinator: Coordinator) {
        web.configuration.userContentController.removeScriptMessageHandler(forName: "screenViewer")
        web.navigationDelegate = nil
        web.attached = nil
        web.stopLoading()
        web.loadHTMLString("", baseURL: nil)
    }

    final class Coordinator: NSObject, WKNavigationDelegate, WKScriptMessageHandler {
        var view: ScreenWebView
        private let trust: DAVSessionDelegate
        private var currentOptions: String?
        private var trustRejected = false

        init(view: ScreenWebView) {
            self.view = view
            let certificates = LocalCertificate.savedAnchors(for: view.link.host, accounts: view.accounts)
            trust = DAVSessionDelegate(transferHost: view.link.host, certificates: certificates)
        }

        func apply(to web: WKWebView) {
            let fit = view.fill ? "cover" : "contain"
            let turn = view.rotation.map { String($0) } ?? "undefined"
            let options = "if (typeof layout === 'function') { fit.value = '\(fit)'; manualRotation = \(turn); layout(); }"
            guard currentOptions != options else { return }
            currentOptions = options
            web.evaluateJavaScript(options) { _, _ in }
        }

        func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
            guard message.frameInfo.isMainFrame, let web = message.webView, web.url == view.link.viewer,
                  let event = message.body as? String else { return }
            switch event {
            case "ready":
                currentOptions = nil
                apply(to: web)
            case "touch": view.interacted()
            case "landscape": view.geometry(true)
            case "portrait": view.geometry(false)
            case "invalid": view.failed(ScreenFailure(message: tr("Không mở được trình xem Màn hình phụ trên PC.")))
            default: break
            }
        }

        func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction,
                     decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
            decisionHandler(navigationAction.targetFrame?.isMainFrame == true &&
                            navigationAction.request.url == view.link.viewer ? .allow : .cancel)
        }

        func webView(_ webView: WKWebView, decidePolicyFor navigationResponse: WKNavigationResponse,
                     decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void) {
            guard let status = (navigationResponse.response as? HTTPURLResponse)?.statusCode, status == 200 else {
                decisionHandler(.cancel)
                view.failed(ScreenFailure(message: tr("Phiên chia sẻ đã kết thúc hoặc mã QR đã hết hạn.")))
                return
            }
            decisionHandler(.allow)
        }

        func webView(_ webView: WKWebView, didReceive challenge: URLAuthenticationChallenge,
                     completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
            let answer = trust.challengeResponse(challenge)
            if answer.0 == .rejectProtectionSpace {
                trustRejected = true
                completionHandler(.cancelAuthenticationChallenge, nil)
                view.failed(.certificate)
            } else {
                completionHandler(answer.0, answer.1)
            }
        }

        func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
            reportNavigationError(error)
        }

        func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
            reportNavigationError(error)
        }

        private func reportNavigationError(_ error: Error) {
            guard !trustRejected else { return }
            let problem = error as NSError
            if problem.domain == NSURLErrorDomain {
                switch problem.code {
                case NSURLErrorCancelled: return
                case NSURLErrorServerCertificateUntrusted, NSURLErrorServerCertificateHasUnknownRoot,
                     NSURLErrorServerCertificateHasBadDate, NSURLErrorServerCertificateNotYetValid,
                     NSURLErrorSecureConnectionFailed:
                    view.failed(.certificate)
                    return
                default: break
                }
            }
            view.failed(ScreenFailure(message: connectionMessage(error)))
        }

        func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
            view.failed(ScreenFailure(message: tr("Đã mất kết nối Màn hình phụ.")))
        }
    }

    private static let bootstrap = """
    (() => {
        const post = event => window.webkit.messageHandlers.screenViewer.postMessage(event);
        const setup = () => {
            if (typeof setImmersive !== 'function' || typeof layout !== 'function') {
                post('invalid');
                return;
            }
            const style = document.createElement('style');
            style.textContent = '#full-controls { display: none !important } :root { background: #000 }';
            document.head.append(style);
            setImmersive(true);
            const update = () => {
                if (picture.hidden) return;
                if (picture.width > picture.height * 1.05) post('landscape');
                else if (picture.height > picture.width * 1.05) post('portrait');
            };
            new MutationObserver(update).observe(picture, {
                attributes: true, attributeFilter: ['width', 'height', 'hidden']
            });
            document.addEventListener('pointerdown', () => post('touch'), { passive: true });
            update();
            post('ready');
        };
        if (document.readyState === 'complete') setup();
        else window.addEventListener('load', setup, { once: true });
    })();
    """
}
