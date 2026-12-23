import TableProAutocomplete
import UIKit

final class QuerySuggestionBar: UIView {
    static let keyVerticalInset: CGFloat = 6

    var onSelect: ((QuerySuggestion) -> Void)?
    private(set) var suggestions: [QuerySuggestion] = []

    private let chips = UIStackView()

    override init(frame: CGRect) {
        super.init(frame: frame)
        chips.axis = .horizontal
        chips.spacing = 8

        let row = UIStackView(arrangedSubviews: [chips, Self.makeDivider()])
        row.axis = .horizontal
        row.spacing = 8
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)

        NSLayoutConstraint.activate([
            row.topAnchor.constraint(equalTo: topAnchor),
            row.leadingAnchor.constraint(equalTo: leadingAnchor),
            row.trailingAnchor.constraint(equalTo: trailingAnchor),
            row.bottomAnchor.constraint(equalTo: bottomAnchor)
        ])
        isHidden = true
    }

    required init?(coder: NSCoder) {
        fatalError("QuerySuggestionBar does not support NSCoder init")
    }

    func show(_ suggestions: [QuerySuggestion]) {
        guard suggestions != self.suggestions else { return }
        self.suggestions = suggestions
        for chip in chips.arrangedSubviews {
            chip.removeFromSuperview()
        }
        for (index, suggestion) in suggestions.enumerated() {
            chips.addArrangedSubview(makeChip(for: suggestion, isTabTarget: index == 0))
        }
        isHidden = suggestions.isEmpty
    }

    // A key takes the bar's traits, since it has none of its own until it is in the bar, and follows its own from there.
    static func makeKey(
        title: String,
        isProminent: Bool = false,
        compatibleWith traits: UITraitCollection,
        primaryAction: UIAction? = nil
    ) -> UIButton {
        let button = UIButton(
            configuration: keyConfiguration(title: title, isProminent: isProminent, compatibleWith: traits),
            primaryAction: primaryAction
        )
        button.registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (button: UIButton, _) in
            button.configuration?.titleTextAttributesTransformer = keyTitleFont(compatibleWith: button.traitCollection)
        }
        return button
    }

    static func keyFont(compatibleWith traits: UITraitCollection) -> UIFont {
        UIFontMetrics(forTextStyle: .subheadline)
            .scaledFont(for: .monospacedSystemFont(ofSize: 14, weight: .medium), compatibleWith: traits)
    }

    private static func keyTitleFont(
        compatibleWith traits: UITraitCollection
    ) -> UIConfigurationTextAttributesTransformer {
        let font = keyFont(compatibleWith: traits)
        return UIConfigurationTextAttributesTransformer { incoming in
            var attrs = incoming
            attrs.font = font
            return attrs
        }
    }

    private static func keyConfiguration(
        title: String,
        isProminent: Bool,
        compatibleWith traits: UITraitCollection
    ) -> UIButton.Configuration {
        var config: UIButton.Configuration = isProminent ? .filled() : .gray()
        config.title = title
        config.titleTextAttributesTransformer = keyTitleFont(compatibleWith: traits)
        // A title that can wrap makes UIStackView give every key in a row the width of the widest.
        config.titleLineBreakMode = .byTruncatingTail
        config.cornerStyle = .capsule
        config.contentInsets = NSDirectionalEdgeInsets(top: keyVerticalInset, leading: 12, bottom: keyVerticalInset, trailing: 12)
        return config
    }

    private func makeChip(for suggestion: QuerySuggestion, isTabTarget: Bool) -> UIButton {
        let button = Self.makeKey(
            title: suggestion.label,
            isProminent: isTabTarget,
            compatibleWith: traitCollection,
            primaryAction: UIAction { [weak self] _ in self?.onSelect?(suggestion) }
        )
        button.accessibilityLabel = suggestion.label
        button.accessibilityValue = Self.kindName(suggestion.kind)
        return button
    }

    private static func makeDivider() -> UIView {
        let container = UIView()
        let line = UIView()
        line.backgroundColor = .separator
        line.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(line)

        let width = line.widthAnchor.constraint(
            equalToConstant: HairlineThickness.points(forDisplayScale: container.traitCollection.displayScale)
        )
        container.registerForTraitChanges([UITraitDisplayScale.self]) { (view: UIView, _) in
            width.constant = HairlineThickness.points(forDisplayScale: view.traitCollection.displayScale)
        }

        NSLayoutConstraint.activate([
            width,
            line.heightAnchor.constraint(equalTo: container.heightAnchor, multiplier: 0.5),
            line.centerYAnchor.constraint(equalTo: container.centerYAnchor),
            line.leadingAnchor.constraint(equalTo: container.leadingAnchor),
            line.trailingAnchor.constraint(equalTo: container.trailingAnchor)
        ])
        return container
    }

    private static func kindName(_ kind: SQLCompletionKind) -> String {
        switch kind {
        case .keyword: String(localized: "Keyword")
        case .table: String(localized: "Table")
        case .view: String(localized: "View")
        case .column: String(localized: "Column")
        case .function: String(localized: "Function")
        case .schema: String(localized: "Schema")
        case .alias: String(localized: "Alias")
        case .operator: String(localized: "Operator")
        case .favorite: String(localized: "Favorite")
        case .joinCondition: String(localized: "Join Condition")
        }
    }
}
