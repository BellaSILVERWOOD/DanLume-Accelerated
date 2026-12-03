import UIKit
import WebKit

private struct Destination {
    let key: String
    let title: String
    let symbol: String
}

// UITabBarController 自动把超出可见数量的页面放进系统「更多」列表。
private let destinations = [
    Destination(key: "dashboard", title: "首页", symbol: "house"),
    Destination(key: "calendar", title: "日历", symbol: "calendar"),
    Destination(key: "homework", title: "作业", symbol: "book"),
    Destination(key: "ai", title: "梅子", symbol: "bubble.left.and.bubble.right"),
    Destination(key: "settings", title: "设置", symbol: "gear"),
    Destination(key: "mail", title: "邮箱", symbol: "envelope"),
    Destination(key: "notices", title: "通知", symbol: "bell"),
    Destination(key: "memos", title: "备忘", symbol: "pencil"),
    Destination(key: "docs", title: "文档", symbol: "doc"),
    Destination(key: "lit", title: "文献库", symbol: "books.vertical"),
    Destination(key: "latex", title: "公式", symbol: "function"),
    Destination(key: "student", title: "学生工作", symbol: "person.2"),
    Destination(key: "focus", title: "专注", symbol: "timer")
]

private final class WebPage: UIViewController {
    let route: String
    var onAppear: ((WebPage) -> Void)?
    let content = UIView()

    init(route: String, title: String) {
        self.route = route
        super.init(nibName: nil, bundle: nil)
        self.title = title
    }

    required init?(coder: NSCoder) { fatalError("init(coder:)") }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        content.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(content)
        NSLayoutConstraint.activate([
            content.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            content.bottomAnchor.constraint(equalTo: view.safeAreaLayoutGuide.bottomAnchor),
            content.leadingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.leadingAnchor),
            content.trailingAnchor.constraint(equalTo: view.safeAreaLayoutGuide.trailingAnchor)
        ])
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        onAppear?(self)
    }
}

private final class Sidebar: UITableViewController {
    var picked: ((String) -> Void)?

    override func viewDidLoad() {
        super.viewDidLoad()
        title = "DanLume"
        clearsSelectionOnViewWillAppear = false
    }

    override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
        destinations.count
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = tableView.dequeueReusableCell(withIdentifier: "page")
            ?? UITableViewCell(style: .default, reuseIdentifier: "page")
        let item = destinations[indexPath.row]
        cell.textLabel?.text = item.title
        cell.textLabel?.font = .preferredFont(forTextStyle: .body)
        cell.textLabel?.adjustsFontForContentSizeCategory = true
        cell.imageView?.image = UIImage(systemName: item.symbol)
        return cell
    }

    override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        picked?(destinations[indexPath.row].key)
    }
}

final class ShellNavigation: UIViewController, UINavigationControllerDelegate, UITabBarControllerDelegate {
    private let web: WKWebView
    private let send: CalendarRequest
    private weak var originalParent: UIView?
    private let position: Int
    private let originalMask: UIView.AutoresizingMask
    private let originalTranslation: Bool
    private var host: UIViewController?
    private var tabs: UITabBarController?
    private var split: UISplitViewController?
    private var sidebar: Sidebar?
    private var roots: [String: UIViewController] = [:]
    private var route = "dashboard"
    private var changingLayout = false
    private var active = false
    private var wide: Bool?
    private var routingGeneration = 0

    private lazy var calendar: NativeCalendarController = NativeCalendarController { [weak self] action, args, finish in
        guard let self = self, self.active else {
            finish(.failure(shellError("日历已关闭")))
            return
        }
        let generation = self.routingGeneration
        self.send(action, args) { [weak self] result in
            if case .success = result, action == "fullCalendar",
               let shell = self, shell.active, shell.route == "calendar", generation == shell.routingGeneration {
                shell.select("fullCalendar", notify: false)
            }
            finish(result)
        }
    }
    private lazy var calendarStack: UINavigationController = UINavigationController(rootViewController: calendar)
    private lazy var fullPage: WebPage = makePage("fullCalendar", title: "完整日历")

    init(web: WKWebView, request: @escaping CalendarRequest) {
        self.web = web
        send = request
        originalParent = web.superview
        position = web.superview?.subviews.firstIndex(of: web) ?? 0
        originalMask = web.autoresizingMask
        originalTranslation = web.translatesAutoresizingMaskIntoConstraints
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:)") }

    static func accepts(_ key: String) -> Bool {
        key == "fullCalendar" || destinations.contains(where: { $0.key == key })
    }

    func attach(to parent: UIViewController, route initial: String) {
        active = true
        route = initial
        parent.addChild(self)
        view.backgroundColor = .systemBackground
        view.frame = parent.view.bounds
        view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        parent.view.addSubview(view)
        didMove(toParent: parent)
        rebuildIfNeeded()
    }

    func detach() {
        active = false
        willMove(toParent: nil)
        restoreWeb()
        view.removeFromSuperview()
        removeFromParent()
    }

    private func restoreWeb() {
        if let source = originalParent {
            if web.superview !== source {
                web.removeFromSuperview()
                source.insertSubview(web, at: min(position, source.subviews.count))
            }
            web.translatesAutoresizingMaskIntoConstraints = originalTranslation
            web.autoresizingMask = originalMask
            web.frame = source.bounds
        }
    }

    override func traitCollectionDidChange(_ previousTraitCollection: UITraitCollection?) {
        super.traitCollectionDidChange(previousTraitCollection)
        if active && isViewLoaded && view.superview != nil { rebuildIfNeeded() }
    }

    private func rebuildIfNeeded() {
        let regular = traitCollection.userInterfaceIdiom == .pad && traitCollection.horizontalSizeClass == .regular
        guard wide != regular else { return }
        wide = regular
        changingLayout = true
        let requested = route
        // 保留同一个日历导航栈。包含未保存内容的编辑器属于这条栈。
        if let host = host {
            host.willMove(toParent: nil)
            host.view.removeFromSuperview()
            tabs?.setViewControllers([], animated: false)
            if let split = split { split.viewControllers = [UIViewController(), UIViewController()] }
            host.removeFromParent()
        }
        tabs = nil
        split = nil
        sidebar = nil
        roots.removeAll()
        calendarStack.delegate = self
        for destination in destinations {
            let root: UIViewController
            if destination.key == "calendar" {
                root = calendarStack
            } else {
                let page = makePage(destination.key, title: destination.title)
                root = regular ? UINavigationController(rootViewController: page) : page
            }
            root.title = destination.title
            root.tabBarItem = UITabBarItem(title: destination.title, image: UIImage(systemName: destination.symbol), tag: 0)
            roots[destination.key] = root
        }
        let container: UIViewController
        let key = requested == "fullCalendar" ? "calendar" : requested
        if regular {
            let list = Sidebar(style: .insetGrouped)
            list.picked = { [weak self] key in self?.select(key, notify: true) }
            let controller = UISplitViewController()
            controller.preferredDisplayMode = .allVisible
            controller.viewControllers = [UINavigationController(rootViewController: list), roots[key]!]
            sidebar = list
            split = controller
            container = controller
        } else {
            let controller = UITabBarController()
            controller.delegate = self
            controller.setViewControllers(destinations.compactMap { roots[$0.key] }, animated: false)
            controller.customizableViewControllers = []
            controller.selectedViewController = roots[key]
            tabs = controller
            container = controller
        }
        host = container
        addChild(container)
        container.view.frame = view.bounds
        container.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(container.view)
        container.didMove(toParent: self)
        changingLayout = false
        select(requested, notify: false)
    }

    private func makePage(_ key: String, title: String) -> WebPage {
        let page = WebPage(route: key, title: title)
        page.onAppear = { [weak self] page in
            guard let self = self, self.active, !self.changingLayout else { return }
            self.mountWeb(in: page)
            // 系统「更多」可以在自己的导航栈内选中页面，未必触发标签栏代理。
            if self.route != page.route { self.changed(to: page.route, notify: true) }
        }
        return page
    }

    private func mountWeb(in page: WebPage) {
        page.loadViewIfNeeded()
        if web.superview !== page.content {
            web.removeFromSuperview()
            web.translatesAutoresizingMaskIntoConstraints = true
            web.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            page.content.addSubview(web)
        }
        web.frame = page.content.bounds
    }

    private func changed(to key: String, notify: Bool) {
        guard active else { return }
        let leavingFullPage = route == "fullCalendar" && key != "fullCalendar"
        if route != key { routingGeneration += 1 }
        route = key
        // 日历用 Vue 通道读写。即使其他标签的控制器离屏，WebView 仍留在窗口的原位置。
        if key == "calendar" { restoreWeb() }
        if leavingFullPage && calendarStack.topViewController === fullPage {
            calendarStack.popToRootViewController(animated: false)
        }
        if notify {
            let generation = routingGeneration
            send("navigate", ["route": key]) { [weak self] result in
                guard case let .failure(error) = result, let self = self,
                      self.active, self.routingGeneration == generation else { return }
                let alert = UIAlertController(title: "页面打开失败", message: error.localizedDescription, preferredStyle: .alert)
                alert.addAction(UIAlertAction(title: "好", style: .default))
                self.present(alert, animated: true)
            }
        }
    }

    func select(_ key: String, notify: Bool) {
        guard active, !changingLayout, Self.accepts(key) else { return }
        let rootKey = key == "fullCalendar" ? "calendar" : key
        guard let destination = roots[rootKey] else { return }
        changingLayout = true
        if key == "fullCalendar", calendarStack.topViewController !== fullPage {
            calendarStack.pushViewController(fullPage, animated: false)
        } else if key == "calendar", calendarStack.topViewController === fullPage {
            calendarStack.popToRootViewController(animated: false)
        }
        if let tabs = tabs, tabs.selectedViewController !== destination {
            tabs.selectedViewController = destination
        }
        if let split = split, let primary = split.viewControllers.first,
           split.viewControllers.last !== destination {
            split.viewControllers = [primary, destination]
        }
        if let list = sidebar, let row = destinations.firstIndex(where: { $0.key == rootKey }) {
            list.tableView.selectRow(at: IndexPath(row: row, section: 0), animated: false, scrollPosition: .none)
        }
        if key == "fullCalendar" {
            mountWeb(in: fullPage)
        } else if let page = (destination as? UINavigationController)?.topViewController as? WebPage, rootKey != "calendar" {
            mountWeb(in: page)
        } else if let page = destination as? WebPage {
            mountWeb(in: page)
        }
        changingLayout = false
        changed(to: key, notify: notify)
    }

    func tabBarController(_ tabBarController: UITabBarController, didSelect viewController: UIViewController) {
        guard !changingLayout, active, viewController === calendarStack else { return }
        let key = calendarStack.topViewController === fullPage ? "fullCalendar" : "calendar"
        if key != route { changed(to: key, notify: key == "calendar") }
    }

    func navigationController(_ navigationController: UINavigationController, didShow viewController: UIViewController, animated: Bool) {
        guard active, !changingLayout, navigationController === calendarStack,
              viewController === calendar, route == "fullCalendar" else { return }
        changed(to: "calendar", notify: true)
    }
}
