import Foundation
import Tauri
import UIKit
import WebKit

private struct StartArgs: Decodable {
    let route: String
    let channel: Channel
}

private struct SelectArgs: Decodable { let route: String }
private struct SportsArgs: Decodable { let script: String }

private struct ReplyArgs: Decodable {
    let id: String
    let json: String
    let error: String?
}

func shellError(_ message: String) -> NSError {
    NSError(domain: "com.danlume.ios-shell", code: 1, userInfo: [NSLocalizedDescriptionKey: message])
}

final class ShellPlugin: Plugin {
    private var sports: SportsQueryController?

    // Only the Rust host calls this selector, supplying the bundled read-only result parser.
    @objc func querySports(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(SportsArgs.self)
        DispatchQueue.main.async {
            guard let owner = self.manager.viewController, owner.view.window != nil,
                  owner.presentedViewController == nil, self.sports == nil else {
                invoke.reject("请关闭当前窗口后再打开体育查询")
                return
            }
            let query = SportsQueryController(session: self.webView?.configuration, inspect: args.script) { [weak self] result in
                self?.sports = nil
                invoke.resolve(result)
            }
            self.sports = query
            let controller = UINavigationController(rootViewController: query)
            controller.modalPresentationStyle = .fullScreen
            controller.isToolbarHidden = false
            owner.present(controller, animated: true)
        }
    }

    private weak var webView: WKWebView?
    private var navigation: ShellNavigation?
    private var pageLoad: NSKeyValueObservation?
    private var channel: Channel?
    private var callbacks: [String: (Result<Any, Error>) -> Void] = [:]

    override func load(webview: WKWebView) {
        DispatchQueue.main.async {
            // Tauri can notify plugins again when another webview is created.
            if self.webView == nil { self.webView = webview }
        }
    }

    @objc func start(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(StartArgs.self)
        DispatchQueue.main.async {
            guard let web = self.webView, let parent = self.manager.viewController,
                  web.window != nil, web.isDescendant(of: parent.view),
                  ShellNavigation.accepts(args.route) else {
                invoke.reject("原生导航暂时无法连接主窗口")
                return
            }
            self.detach()
            self.channel = args.channel
            let shell = ShellNavigation(web: web) { [weak self] action, values, completion in
                guard let plugin = self else {
                    completion(.failure(shellError("导航已关闭")))
                    return
                }
                plugin.request(action, values, completion)
            }
            self.navigation = shell
            shell.attach(to: parent, route: args.route)
            // 主文档重新加载会使先前的 JS channel 失效。账号检查重新放行后再建立连接。
            self.pageLoad = web.observe(\.isLoading, options: [.new]) { [weak self, weak shell] _, change in
                guard change.newValue == true else { return }
                DispatchQueue.main.async {
                    guard let self = self, let shell = shell, self.navigation === shell else { return }
                    self.detach()
                }
            }
            invoke.resolve()
        }
    }

    @objc func select(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(SelectArgs.self)
        DispatchQueue.main.async {
            guard let shell = self.navigation, ShellNavigation.accepts(args.route) else {
                invoke.reject("找不到这个原生导航入口")
                return
            }
            shell.select(args.route, notify: false)
            invoke.resolve()
        }
    }

    @objc func stop(_ invoke: Invoke) {
        DispatchQueue.main.async {
            self.detach()
            invoke.resolve()
        }
    }

    @objc func reply(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(ReplyArgs.self)
        DispatchQueue.main.async {
            if let finish = self.callbacks.removeValue(forKey: args.id) {
                if let error = args.error {
                    finish(.failure(shellError(error)))
                } else {
                    do {
                        let value = try JSONSerialization.jsonObject(with: Data(args.json.utf8), options: [.fragmentsAllowed])
                        finish(.success(value))
                    } catch { finish(.failure(error)) }
                }
            }
            invoke.resolve()
        }
    }

    private func request(_ action: String, _ args: [String: Any], _ finish: @escaping (Result<Any, Error>) -> Void) {
        guard let channel = channel else {
            finish(.failure(shellError("原生导航已关闭")))
            return
        }
        let id = UUID().uuidString
        callbacks[id] = finish
        let message: JsonObject = ["id": id, "action": action, "args": args]
        channel.send(message)
    }

    private func detach() {
        sports?.cancel()
        pageLoad?.invalidate()
        pageLoad = nil
        channel = nil
        navigation?.detach()
        navigation = nil
        let unfinished = Array(callbacks.values)
        callbacks.removeAll()
        for finish in unfinished { finish(.failure(shellError("原生导航已关闭"))) }
    }
}

@_cdecl("init_plugin_ios_shell")
public func initPluginIosShell() -> Plugin { ShellPlugin() }
