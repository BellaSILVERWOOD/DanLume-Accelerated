import UIKit

typealias CalendarRequest = (String, [String: Any], @escaping (Result<Any, Error>) -> Void) -> Void

struct CalendarEvent: Decodable {
    let id: Int64
    let title: String
    let description: String
    let date: String
    let startTime: String
    let endTime: String
    let done: Bool
    let repeatRule: String
    let repeatOf: Int64?

    enum CodingKeys: String, CodingKey {
        case id, title, description, date, done
        case startTime = "start_time", endTime = "end_time"
        case repeatRule = "repeat", repeatOf = "repeat_of"
    }

    var isRepeating: Bool { !repeatRule.isEmpty || repeatOf != nil }
}

enum CalendarFields {
    static func formatter(_ format: String) -> DateFormatter {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.calendar = Calendar(identifier: .gregorian)
        formatter.timeZone = .current
        formatter.dateFormat = format
        formatter.isLenient = false
        return formatter
    }

    static func day(_ date: Date) -> String { formatter("yyyy-MM-dd").string(from: date) }
    static func clock(_ date: Date) -> String { formatter("HH:mm").string(from: date) }

    static func picker(_ mode: UIDatePicker.Mode, label: String) -> UIDatePicker {
        let picker = UIDatePicker()
        picker.datePickerMode = mode
        picker.calendar = Calendar(identifier: .gregorian)
        picker.timeZone = .current
        if #available(iOS 14.0, *) { picker.preferredDatePickerStyle = .compact }
        picker.accessibilityLabel = label
        return picker
    }
}

final class NativeCalendarController: UITableViewController {
    private let request: CalendarRequest
    private let dayPicker = CalendarFields.picker(.date, label: "查看日期")
    private var events = [CalendarEvent]()
    private var requestNumber = 0
    private var isLoading = false
    private var readFailure: String?

    init(request: @escaping CalendarRequest) {
        self.request = request
        super.init(style: .insetGrouped)
        title = "日历"
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

    override func viewDidLoad() {
        super.viewDidLoad()
        tableView.rowHeight = UITableView.automaticDimension
        tableView.estimatedRowHeight = 60
        navigationItem.rightBarButtonItem = UIBarButtonItem(
            barButtonSystemItem: .add, target: self, action: #selector(addEvent))
        navigationItem.rightBarButtonItem?.accessibilityLabel = "新建日程"
        dayPicker.addTarget(self, action: #selector(refresh), for: .valueChanged)
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        refresh()
    }

    @objc func refresh() {
        guard isViewLoaded else { return }
        requestNumber += 1
        let number = requestNumber
        isLoading = true
        readFailure = nil
        events.removeAll()
        reloadEvents()
        request("list", ["date": CalendarFields.day(dayPicker.date)]) { [weak self] result in
            DispatchQueue.main.async {
                guard let self = self, self.requestNumber == number else { return }
                self.isLoading = false
                do {
                    guard let rows = try result.get() as? [[String: Any]] else {
                        throw NSError(domain: "DanLume.Calendar", code: 1,
                            userInfo: [NSLocalizedDescriptionKey: "日程列表格式有误，请重新读取。"])
                    }
                    let data = try JSONSerialization.data(withJSONObject: rows)
                    self.events = try JSONDecoder().decode([CalendarEvent].self, from: data)
                } catch {
                    self.readFailure = error.localizedDescription
                }
                self.reloadEvents()
            }
        }
    }

    private func reloadEvents() {
        // 更新日程时保留屏幕上的日期选择器，包括展开的系统日期面板。
        tableView.reloadSections(IndexSet(integer: 1), with: .none)
    }

    override func numberOfSections(in tableView: UITableView) -> Int { 3 }

    override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
        section == 1 ? max(1, events.count) : 1
    }

    override func tableView(_ tableView: UITableView, titleForHeaderInSection section: Int) -> String? {
        switch section {
        case 0: return "查看日期"
        case 1: return "当天日程"
        default: return nil
        }
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        if indexPath.section == 0 {
            let cell = UITableViewCell(style: .default, reuseIdentifier: nil)
            cell.selectionStyle = .none
            dayPicker.translatesAutoresizingMaskIntoConstraints = false
            cell.contentView.addSubview(dayPicker)
            let guide = cell.contentView.layoutMarginsGuide
            NSLayoutConstraint.activate([
                dayPicker.leadingAnchor.constraint(equalTo: guide.leadingAnchor),
                dayPicker.trailingAnchor.constraint(lessThanOrEqualTo: guide.trailingAnchor),
                dayPicker.topAnchor.constraint(equalTo: guide.topAnchor),
                dayPicker.bottomAnchor.constraint(equalTo: guide.bottomAnchor)
            ])
            return cell
        }
        let cell = tableView.dequeueReusableCell(withIdentifier: "entry")
            ?? UITableViewCell(style: .subtitle, reuseIdentifier: "entry")
        cell.textLabel?.font = .preferredFont(forTextStyle: .body)
        cell.detailTextLabel?.font = .preferredFont(forTextStyle: .subheadline)
        cell.textLabel?.adjustsFontForContentSizeCategory = true
        cell.detailTextLabel?.adjustsFontForContentSizeCategory = true
        cell.textLabel?.numberOfLines = 0
        cell.detailTextLabel?.numberOfLines = 0
        cell.textLabel?.textColor = .label
        cell.detailTextLabel?.textColor = .secondaryLabel
        cell.detailTextLabel?.text = nil
        cell.selectionStyle = .default
        cell.accessoryType = .disclosureIndicator
        if indexPath.section == 2 {
            cell.textLabel?.text = "完整日历"
        } else if events.isEmpty {
            cell.accessoryType = .none
            if let error = readFailure {
                cell.textLabel?.text = "重新读取日程"
                cell.detailTextLabel?.text = error
                cell.textLabel?.textColor = .link
            } else {
                cell.selectionStyle = .none
                cell.textLabel?.text = isLoading ? "正在读取日程…" : "当天没有日程"
                cell.textLabel?.textColor = .secondaryLabel
            }
        } else {
            let event = events[indexPath.row]
            cell.textLabel?.text = event.title
            var details = ["\(event.startTime)–\(event.endTime)", event.done ? "已完成" : "待完成"]
            if event.isRepeating { details.append("重复日程") }
            cell.detailTextLabel?.text = details.joined(separator: " · ")
        }
        return cell
    }

    override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        if indexPath.section == 2 {
            fullCalendar(event: nil)
        } else if indexPath.section == 1, readFailure != nil {
            refresh()
        } else if indexPath.section == 1, events.indices.contains(indexPath.row) {
            let event = events[indexPath.row]
            if event.isRepeating {
                fullCalendar(event: event)
            } else {
                showEditor(event: event)
            }
        }
    }

    private func fullCalendar(event: CalendarEvent?) {
        var args: [String: Any] = ["date": CalendarFields.day(dayPicker.date)]
        if let event = event { args["eventId"] = event.id }
        request("fullCalendar", args) { [weak self] result in
            guard case .failure(let error) = result else { return }
            DispatchQueue.main.async {
                guard let self = self, self.viewIfLoaded?.window != nil,
                      self.presentedViewController == nil else { return }
                let alert = UIAlertController(title: "未能打开完整日历",
                                              message: error.localizedDescription, preferredStyle: .alert)
                alert.addAction(UIAlertAction(title: "好", style: .default))
                self.present(alert, animated: true)
            }
        }
    }

    @objc private func addEvent() { showEditor(event: nil) }

    private func showEditor(event: CalendarEvent?) {
        guard presentedViewController == nil else { return }
        guard let editor = CalendarEventEditor(day: dayPicker.date, event: event, request: request,
            onSaved: { [weak self] date in
                guard let self = self else { return }
                self.dayPicker.setDate(date, animated: false)
                self.refresh()
            }, onWriteError: { [weak self] in self?.refresh() }) else {
            // 旧库中非标准的起止时间交给已有编辑器处理。
            fullCalendar(event: event)
            return
        }
        let form = UINavigationController(rootViewController: editor)
        form.modalPresentationStyle = .formSheet
        present(form, animated: true)
    }
}
