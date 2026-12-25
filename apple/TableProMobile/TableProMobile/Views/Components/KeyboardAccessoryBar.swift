import UIKit

// The bar above the keyboard, as tall as its keys need at the text size in use. UIKit sizes an accessory by its intrinsic
// height only when its autoresizing mask leaves the height flexible.
final class KeyboardAccessoryBar: UIView {
    static let minimumHeight: CGFloat = 44

    init() {
        super.init(frame: CGRect(x: 0, y: 0, width: 0, height: Self.minimumHeight))
        autoresizingMask = [.flexibleWidth, .flexibleHeight]
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (bar: KeyboardAccessoryBar, _) in
            bar.invalidateIntrinsicContentSize()
        }
    }

    required init?(coder: NSCoder) {
        fatalError("KeyboardAccessoryBar does not support NSCoder init")
    }

    override var intrinsicContentSize: CGSize {
        CGSize(width: UIView.noIntrinsicMetric, height: Self.height(compatibleWith: traitCollection))
    }

    static func height(compatibleWith traits: UITraitCollection) -> CGFloat {
        let key = QuerySuggestionBar.keyFont(compatibleWith: traits).lineHeight + 2 * QuerySuggestionBar.keyVerticalInset
        return max(minimumHeight, key.rounded(.up) + 12)
    }

    static func doneFont() -> UIFont {
        UIFontMetrics(forTextStyle: .subheadline).scaledFont(for: .systemFont(ofSize: 15, weight: .semibold))
    }
}
