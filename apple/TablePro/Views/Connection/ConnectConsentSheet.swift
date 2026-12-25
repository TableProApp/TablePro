//
//  ConnectConsentSheet.swift
//  TablePro
//

import AppKit
import SwiftUI

// Hosted by AlertHelper.runConnectConsent. It answers for text someone else may have written, so no button takes
// Return, and Escape cancels.
internal struct ConnectConsentSheet: View {
    internal static let width: CGFloat = 540
    internal static let keys = DialogFooterKeys(primaryTakesReturn: false)
    // Taller lists scroll, so the buttons stay on a short screen.
    private static let maximumListHeight: CGFloat = 440
    private static let iconWidth: CGFloat = 24
    private static let codeWidth = width - 100

    let title: String
    let lead: String
    let items: [ConnectConsentItem]
    let onDecide: (Bool) -> Void

    init(request: ConnectConsentRequest, onDecide: @escaping (Bool) -> Void) {
        title = ConnectConsentPrompt.title(for: request)
        lead = ConnectConsentPrompt.lead(for: request)
        items = ConnectConsentPrompt.items(for: request)
        self.onDecide = onDecide
    }

    var body: some View {
        DialogScaffold(title, lead: lead, fillsHeight: false) {
            CappedHeightLayout(maximum: Self.maximumListHeight) {
                ViewThatFits(in: .vertical) {
                    list
                    ScrollView {
                        list
                            .padding(.trailing, 12)
                            .background(AlwaysVisibleScroller())
                    }
                }
            }
        } actions: {
            Button(String(localized: "Cancel"), role: .cancel) { onDecide(false) }
                .keyboardShortcut(for: Self.keys.cancel)
                .secondaryActionStyle()
                .accessibilityIdentifier("connect-consent-cancel")
            Button(String(localized: "Allow and Connect")) { onDecide(true) }
                .keyboardShortcut(for: Self.keys.primary)
                .primaryActionStyle()
                .accessibilityIdentifier("connect-consent-allow")
        }
        .frame(width: Self.width)
    }

    private var list: some View {
        VStack(alignment: .leading, spacing: 16) {
            ForEach(items) { item in
                row(item)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func row(_ item: ConnectConsentItem) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: item.kind.symbolName)
                .foregroundStyle(.secondary)
                .frame(width: Self.iconWidth)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 6) {
                Text(verbatim: item.title)
                    .font(.headline)
                    .accessibilityAddTraits(.isHeader)
                Text(verbatim: item.message)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                ForEach(Array(item.code.enumerated()), id: \.offset) { _, section in
                    if let caption = section.caption {
                        Text(verbatim: caption)
                            .font(.subheadline.weight(.semibold))
                    }
                    ConsentCodeBox(code: section, label: section.caption ?? item.title)
                        .frame(height: AlertHelper.revealedTextHeight(section.code, width: Self.codeWidth, visibleLines: 6))
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("connect-consent-item-\(item.kind)")
    }
}

// AppKit's scroll view, since SwiftUI's hides its scroller until someone scrolls, and code below the fold must show.
private struct ConsentCodeBox: NSViewRepresentable {
    let code: ConsentCode
    let label: String

    func makeNSView(context: Context) -> NSScrollView {
        let box = AlertHelper.textScrollView(RevealedText(code.code).plainText, width: ConnectConsentSheet.width, height: 80)
        (box.documentView as? NSTextView)?.setAccessibilityLabel(label)
        return box
    }

    func updateNSView(_ box: NSScrollView, context: Context) {}
}

// An overlay scroller fades out, and an item below the fold is part of what the button allows.
private struct AlwaysVisibleScroller: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { ScrollerStyler() }

    func updateNSView(_ view: NSView, context: Context) {}

    private final class ScrollerStyler: NSView {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            enclosingScrollView?.scrollerStyle = .legacy
        }
    }
}

// Offers its one child no more than `maximum` height, so ViewThatFits scrolls a list that would outgrow the screen.
private struct CappedHeightLayout: Layout {
    let maximum: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        subviews.first?.sizeThatFits(capped(proposal)) ?? .zero
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: capped(ProposedViewSize(bounds.size)))
    }

    private func capped(_ proposal: ProposedViewSize) -> ProposedViewSize {
        ProposedViewSize(width: proposal.width, height: min(proposal.height ?? maximum, maximum))
    }
}
