import SwiftUI
import WebKit

@main
struct KinoApp: App {
    @State private var port: UInt16 = 0

    var body: some Scene {
        WindowGroup {
            ZStack {
                Color(red: 0.043, green: 0.047, blue: 0.063).ignoresSafeArea()
                if port > 0 {
                    KinoWebView(url: URL(string: "http://127.0.0.1:\(port)")!)
                        .ignoresSafeArea()
                } else {
                    ProgressView("Starting Kino...")
                        .tint(.white)
                        .foregroundColor(.white)
                }
            }
            .onAppear {
                if port == 0 {
                    DispatchQueue.global(qos: .userInitiated).async {
                        let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first?.path ?? "."
                        let bound = docs.withCString { ptr in
                            kino_start_server(ptr)
                        }
                        DispatchQueue.main.async {
                            if bound > 0 {
                                self.port = bound
                            }
                        }
                    }
                }
            }
        }
    }
}

struct KinoWebView: UIViewRepresentable {
    let url: URL

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.allowsInlineMediaPlayback = true
        config.mediaTypesRequiringUserActionForPlayback = []
        let webView = WKWebView(frame: .zero, configuration: config)
        webView.isOpaque = false
        webView.backgroundColor = UIColor(red: 0.043, green: 0.047, blue: 0.063, alpha: 1)
        webView.scrollView.backgroundColor = webView.backgroundColor
        webView.load(URLRequest(url: url))
        return webView
    }

    func updateUIView(_ uiView: WKWebView, context: Context) {}
}
