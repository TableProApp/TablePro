//
//  TextViewController+StyleViews.swift
//  TableProEditorKit
//
//  Created by Khan Winter on 7/3/24.
//

import AppKit
import TableProTextEngine

extension TextViewController {
    package func generateParagraphStyle() -> NSMutableParagraphStyle {
        // swiftlint:disable:next force_cast
        let paragraph = NSParagraphStyle.default.mutableCopy() as! NSMutableParagraphStyle
        paragraph.tabStops.removeAll()
        paragraph.defaultTabInterval = CGFloat(tabWidth) * font.charWidth
        return paragraph
    }

    // Style the text view.
    package func styleTextView() {
        textView.postsFrameChangedNotifications = true
        if wrapLines {
            textView.translatesAutoresizingMaskIntoConstraints = false
        } else {
            textView.translatesAutoresizingMaskIntoConstraints = true
            textView.autoresizingMask = [.height]
            textView.updateFrameIfNeeded()
        }
    }

    // Style the scroll view.
    package func styleScrollView() {
        scrollView.translatesAutoresizingMaskIntoConstraints = false
        scrollView.drawsBackground = false
        scrollView.contentView.postsFrameChangedNotifications = true
        scrollView.hasVerticalScroller = true
        scrollView.hasHorizontalScroller = !wrapLines
        scrollView.scrollerStyle = .overlay
    }

    // NSScrollView lays its floating subviews out below the find bar it holds, and the text as well, so the gutter
    // takes the bar's height off once or it sits that far below the text.
    var gutterOriginY: CGFloat {
        let findBarHeight = scrollView.isFindBarVisible ? scrollView.findBarView?.frame.height ?? 0 : 0
        return textView.frame.origin.y - scrollView.contentInsets.top - findBarHeight
    }

    // Updates all relevant content insets, the scroll view and the gutter position.
    package func updateContentInsets() {
        updateFloatingSubviewInsets()

        scrollView.contentView.postsBoundsChangedNotifications = true
        if let contentInsets = configuration.layout.contentInsets {
            scrollView.automaticallyAdjustsContentInsets = false
            scrollView.contentInsets = contentInsets
        } else {
            scrollView.automaticallyAdjustsContentInsets = true
        }

        // `additionalTextInsets` only effects text content.
        let additionalTextInsets = configuration.layout.additionalTextInsets
        scrollView.contentInsets.top += additionalTextInsets?.top ?? 0
        scrollView.contentInsets.bottom += additionalTextInsets?.bottom ?? 0

        gutterView.frame.origin.y = gutterOriginY

        // Update scrollview tiling
        scrollView.reflectScrolledClipView(scrollView.contentView)

        // The host's insets change the width the text has to fill, and a change on the trailing side alone reaches the
        // text view through no other route.
        textView.updateFrameIfNeeded()
    }

    // Reserves the gutter's width on the scroll view. See ``floatingSubviewInsets``.
    //
    // The reservation changes the width the text has to fill, which the text view does not hear about on its own when
    // only the trailing side moves, so its frame is brought up to date here.
    func updateFloatingSubviewInsets() {
        // Allow this method to be called before ``loadView()``
        guard scrollView != nil, textView != nil, gutterView != nil else { return }
        let insets = floatingSubviewInsets
        guard scrollView.floatingSubviewInsets != insets else { return }
        scrollView.floatingSubviewInsets = insets
        textView.updateFrameIfNeeded()
    }
}
