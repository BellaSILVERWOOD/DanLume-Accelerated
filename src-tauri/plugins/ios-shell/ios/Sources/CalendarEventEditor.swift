import UIKit

final class CalendarEventEditor: UIViewController {
    private let request: CalendarRequest
    private let event: CalendarEvent?
    private let onSaved: (Date) -> Void
    private let onWriteError: () -> Void
    private let titleField = UITextField()
    private let dateField = CalendarFields.picker(.date, label: "日期")
    private let startField = CalendarFields.picker(.time, label: "开始时间")
    private let endField = CalendarFields.picker(.time, label: "结束时间")
    private let notes = UITextView()
    private let errorLabel = UILabel()
    private let scroll = UIScrollView()
    private let fields = UIStackView()
    private var initialValues: [String: String] = [:]
    private var saving = false

    init?(day: Date, event: CalendarEvent?, request: @escaping CalendarRequest,
          onSaved: @escaping (Date) -> Void, onWriteError: @escaping () -> Void) {
        self.request = request
        self.event = event
        self.onSaved = onSaved
        self.onWriteError = onWriteError
        super.init(nibName: nil, bundle: nil)
        title = event == nil ? "新建日程" : "编辑日程"
        dateField.date = day
        titleField.text = event?.title
        notes.text = event?.description

        // 时间选择器只编辑本地钟表时刻，与所选日期分开，避免夏令时跳变悄悄改动原值。
        let reference = CalendarFields.formatter("yyyy-MM-dd HH:mm")
        let start: String
        let end: String
        if let event = event {
            start = String(event.startTime.prefix(5))
            end = String(event.endTime.prefix(5))
        } else {
            let nextHour = min(Calendar.current.component(.hour, from: Date()) + 1, 23)
            start = String(format: "%02d:00", nextHour)
            end = nextHour == 23 ? "23:59" : String(format: "%02d:00", nextHour + 1)
        }
        guard let from = reference.date(from: "2001-01-15 " + start),
              let to = reference.date(from: "2001-01-15 " + end),
              CalendarFields.clock(from) == start, CalendarFields.clock(to) == end else { return nil }
        startField.date = from
        endField.date = to
        initialValues = values
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is unavailable") }

    private var values: [String: String] {
        [
            "title": (titleField.text ?? "").trimmingCharacters(in: .whitespacesAndNewlines),
            "description": notes.text ?? "",
            "date": CalendarFields.day(dateField.date),
            "start_time": CalendarFields.clock(startField.date),
            "end_time": CalendarFields.clock(endField.date)
        ]
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        navigationItem.leftBarButtonItem = UIBarButtonItem(
            barButtonSystemItem: .cancel, target: self, action: #selector(cancel))
        navigationItem.rightBarButtonItem = UIBarButtonItem(
            barButtonSystemItem: .save, target: self, action: #selector(save))
        scroll.keyboardDismissMode = .interactive
        scroll.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(scroll)
        fields.axis = .vertical
        fields.spacing = 18
        fields.translatesAutoresizingMaskIntoConstraints = false
        scroll.addSubview(fields)
        let frame = scroll.frameLayoutGuide
        let content = scroll.contentLayoutGuide
        let safe = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            scroll.leadingAnchor.constraint(equalTo: safe.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: safe.trailingAnchor),
            scroll.topAnchor.constraint(equalTo: safe.topAnchor),
            scroll.bottomAnchor.constraint(equalTo: safe.bottomAnchor),
            fields.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 16),
            fields.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -16),
            fields.topAnchor.constraint(equalTo: content.topAnchor, constant: 16),
            fields.bottomAnchor.constraint(equalTo: content.bottomAnchor, constant: -20),
            fields.widthAnchor.constraint(equalTo: frame.widthAnchor, constant: -32)
        ])
        titleField.borderStyle = .roundedRect
        titleField.font = .preferredFont(forTextStyle: .body)
        titleField.adjustsFontForContentSizeCategory = true
        titleField.clearButtonMode = .whileEditing
        notes.font = .preferredFont(forTextStyle: .body)
        notes.adjustsFontForContentSizeCategory = true
        notes.isScrollEnabled = false
        notes.backgroundColor = .secondarySystemBackground
        notes.heightAnchor.constraint(greaterThanOrEqualToConstant: 88).isActive = true
        addField("标题", titleField)
        addField("日期", dateField)
        addField("开始时间", startField)
        addField("结束时间", endField)
        addField("备注", notes)
        errorLabel.font = .preferredFont(forTextStyle: .body)
        errorLabel.adjustsFontForContentSizeCategory = true
        errorLabel.textColor = .systemRed
        errorLabel.numberOfLines = 0
        errorLabel.isHidden = true
        fields.addArrangedSubview(errorLabel)
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardFrame(_:)),
            name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardHidden),
            name: UIResponder.keyboardWillHideNotification, object: nil)
    }

    private func addField(_ name: String, _ control: UIView) {
        let label = UILabel()
        label.text = name
        label.font = .preferredFont(forTextStyle: .headline)
        label.adjustsFontForContentSizeCategory = true
        label.numberOfLines = 0
        label.isAccessibilityElement = false
        control.accessibilityLabel = name
        let group = UIStackView(arrangedSubviews: [label, control])
        group.axis = .vertical
        group.spacing = 6
        fields.addArrangedSubview(group)
    }

    @objc private func keyboardHidden() {
        scroll.contentInset.bottom = 0
        scroll.verticalScrollIndicatorInsets.bottom = 0
    }

    @objc private func keyboardFrame(_ note: Notification) {
        guard let window = view.window,
              let frame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect else { return }
        let local = scroll.convert(frame, from: window.screen.coordinateSpace)
        let overlap = scroll.bounds.intersection(local).height
        scroll.contentInset.bottom = overlap
        scroll.verticalScrollIndicatorInsets.bottom = overlap
        let active: UIView? = notes.isFirstResponder ? notes : (titleField.isFirstResponder ? titleField : nil)
        if let active = active {
            scroll.scrollRectToVisible(active.convert(active.bounds, to: scroll), animated: true)
        }
    }

    @objc private func cancel() {
        guard !saving else { return }
        dismiss(animated: true)
    }

    private func setSaving(_ value: Bool) {
        saving = value
        navigationController?.isModalInPresentation = value
        navigationItem.leftBarButtonItem?.isEnabled = !value
        navigationItem.rightBarButtonItem?.isEnabled = !value
        fields.isUserInteractionEnabled = !value
    }

    private func showError(_ message: String) {
        errorLabel.text = message
        errorLabel.isHidden = false
        fields.layoutIfNeeded()
        scroll.scrollRectToVisible(errorLabel.convert(errorLabel.bounds, to: scroll), animated: true)
        UIAccessibility.post(notification: .announcement, argument: message)
    }

    @objc private func save() {
        guard !saving else { return }
        let draft = values
        view.endEditing(true)
        guard let title = draft["title"], !title.isEmpty else {
            showError("请填写标题")
            return
        }
        guard let start = draft["start_time"], let end = draft["end_time"], start < end else {
            showError("结束时间要晚于开始时间")
            return
        }
        let action: String
        let args: [String: Any]
        if let event = event {
            let patch = draft.filter { initialValues[$0.key] != $0.value }
            guard !patch.isEmpty else {
                dismiss(animated: true)
                return
            }
            action = "update"
            args = ["id": event.id, "patch": patch]
        } else {
            var payload: [String: Any] = draft
            payload["remind_minutes"] = 15
            action = "add"
            args = ["payload": payload]
        }
        setSaving(true)
        errorLabel.isHidden = true
        let savedDay = dateField.date
        request(action, args) { [weak self] result in
            DispatchQueue.main.async {
                guard let self = self else { return }
                switch result {
                case .success:
                    self.onSaved(savedDay)
                    self.dismiss(animated: true)
                case .failure(let error):
                    self.setSaving(false)
                    self.onWriteError()
                    self.showError(error.localizedDescription)
                }
            }
        }
    }
}
