import UIKit
import WebKit

/// An independent browser for the official sports portal, without Tauri IPC or a script message handler.
final class SportsQueryController: UIViewController, WKNavigationDelegate, WKUIDelegate {
    static let entry = URL(string: "https://fdtyjw.fudan.edu.cn/sportscore/")!
    private let web: WKWebView
    private let inspect: String
    private var completion: (([String: Any]) -> Void)?
    private var timer: Timer?
    private var reading = false
    private var revision = 0
    private lazy var back = UIBarButtonItem(title: "后退", style: .plain, target: self, action: #selector(goBack))
    private lazy var forward = UIBarButtonItem(title: "前进", style: .plain, target: self, action: #selector(goForward))

    init(session: WKWebViewConfiguration?, inspect: String, completion: @escaping ([String: Any]) -> Void) {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = session?.websiteDataStore ?? WKWebsiteDataStore.default()
        if let session = session { config.processPool = session.processPool }
        web = WKWebView(frame: .zero, configuration: config)
        self.inspect = inspect
        self.completion = completion
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:)") }

    override func loadView() { view = web }

    override func viewDidLoad() {
        super.viewDidLoad()
        title = "刷锻次数"
        navigationItem.leftBarButtonItem = UIBarButtonItem(barButtonSystemItem: .close, target: self, action: #selector(cancel))
        navigationItem.rightBarButtonItem = UIBarButtonItem(title: "读取次数", style: .plain, target: self, action: #selector(readNow))
        toolbarItems = [back, forward, UIBarButtonItem(barButtonSystemItem: .flexibleSpace, target: nil, action: nil),
                        UIBarButtonItem(barButtonSystemItem: .refresh, target: self, action: #selector(reload))]
        web.navigationDelegate = self
        web.uiDelegate = self
        web.allowsBackForwardNavigationGestures = true
        web.load(URLRequest(url: Self.entry))
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard timer == nil else { return }
        timer = Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { [weak self] _ in
            guard UIApplication.shared.applicationState == .active else { return }
            self?.read(userRequested: false)
        }
    }

    @objc private func goBack() { web.goBack() }
    @objc private func goForward() { web.goForward() }
    @objc private func reload() { web.reload() }
    @objc private func readNow() { read(userRequested: true) }
    @objc func cancel() { finish(["state": "cancelled"]) }

    private func finish(_ result: [String: Any]) {
        guard let done = completion else { return }
        completion = nil
        timer?.invalidate()
        timer = nil
        web.stopLoading()
        web.navigationDelegate = nil
        web.uiDelegate = nil
        dismiss(animated: true)
        done(result)
    }

    private func mayInspect(_ url: URL?) -> Bool {
        guard let url = url, url.scheme == "https", url.port == nil || url.port == 443 else { return false }
        return (url.host == "fdtyjw.fudan.edu.cn" && (url.path == "/sportscore" || url.path.hasPrefix("/sportscore/"))) ||
            (url.host == "tac.fudan.edu.cn" && url.path == "/thirds/tjb.act")
    }

    private func read(userRequested: Bool) {
        guard completion != nil, !reading, !web.isLoading else { return }
        guard mayInspect(web.url) else {
            if userRequested { navigationItem.prompt = "请先在官网完成身份认证" }
            return
        }
        let started = revision
        reading = true
        web.evaluateJavaScript(inspect) { [weak self] value, _ in
            guard let self = self else { return }
            self.reading = false
            guard self.completion != nil, started == self.revision else { return }
            if let result = value as? [String: Any], let state = result["state"] as? String,
               state == "result" || state == "retired" {
                self.finish(result)
            } else if userRequested {
                self.navigationItem.prompt = "请在官网打开个人课外活动考勤结果"
            }
        }
    }

    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        revision += 1
        navigationItem.prompt = nil
        back.isEnabled = web.canGoBack
        forward.isEnabled = web.canGoForward
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        back.isEnabled = web.canGoBack
        forward.isEnabled = web.canGoForward
        read(userRequested: false)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        if (error as NSError).code != NSURLErrorCancelled {
            navigationItem.prompt = "网页加载失败，可刷新或返回重试"
        }
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        if (error as NSError).code != NSURLErrorCancelled {
            navigationItem.prompt = "网页读取失败，可刷新或返回重试"
        }
    }

    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                 for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        if navigationAction.targetFrame == nil, navigationAction.request.url?.scheme == "https" {
            web.load(navigationAction.request)
        }
        return nil
    }

    func webView(_ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String,
                 initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping () -> Void) {
        guard view.window != nil, presentedViewController == nil else { completionHandler(); return }
        let alert = UIAlertController(title: frame.request.url?.host, message: message, preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "确定", style: .default) { _ in completionHandler() })
        present(alert, animated: true)
    }
}
