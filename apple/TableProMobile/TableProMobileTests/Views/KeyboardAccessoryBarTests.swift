import SwiftUI
@testable import TableProMobile
import Testing
import UIKit

@MainActor
struct KeyboardAccessoryBarTests {
    private let standard = UITraitCollection(preferredContentSizeCategory: .large)
    private let largest = UITraitCollection(preferredContentSizeCategory: .accessibilityExtraExtraExtraLarge)

    @Test("The bar keeps 44 points at the default text size and grows to hold its keys at the largest")
    func heightFollowsTheTextSize() {
        #expect(KeyboardAccessoryBar.height(compatibleWith: standard) == KeyboardAccessoryBar.minimumHeight)

        let keyHeight = QuerySuggestionBar.keyFont(compatibleWith: largest).lineHeight
            + 2 * QuerySuggestionBar.keyVerticalInset
        #expect(KeyboardAccessoryBar.height(compatibleWith: largest) > KeyboardAccessoryBar.minimumHeight)
        #expect(KeyboardAccessoryBar.height(compatibleWith: largest) >= keyHeight)
    }

    @Test("The bar the editor shows leaves its height to its content, or UIKit pins it at its first one")
    func editorBarSizesItself() {
        let bar = SQLHighlightTextView(text: .constant("")).makeCoordinator().makeAccessoryToolbar()

        #expect(bar is KeyboardAccessoryBar)
        #expect(bar.autoresizingMask.contains(.flexibleHeight))
        #expect(bar.intrinsicContentSize.height >= KeyboardAccessoryBar.minimumHeight)
    }

    @Test("SQL keys and suggestions are drawn larger at a larger text size")
    func keysFollowTheTextSize() {
        let small = QuerySuggestionBar.makeKey(title: "SELECT", compatibleWith: standard)
        let large = QuerySuggestionBar.makeKey(title: "SELECT", compatibleWith: largest)

        #expect(large.intrinsicContentSize.width > small.intrinsicContentSize.width)
        #expect(large.intrinsicContentSize.height > small.intrinsicContentSize.height)
    }
}
