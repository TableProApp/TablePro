//
//  AccessibilityAnnouncement.swift
//  TablePro
//

import AppKit
import SwiftUI

/// `AccessibilityNotification.Announcement` is macOS 14. The fallback posts the same
/// `announcementRequested` notification AppKit has taken since 10.7, so VoiceOver hears
/// the identical string either way.
internal enum AccessibilityAnnouncement {
    // `isQuiet` waits for what VoiceOver is saying and gives way to anything after it.
    internal static func post(_ message: String, isQuiet: Bool = false) {
        if #available(macOS 14.0, *) {
            var announcement = AttributedString(message)
            if isQuiet { announcement.accessibilitySpeechAnnouncementPriority = .low }
            AccessibilityNotification.Announcement(announcement).post()
            return
        }
        NSAccessibility.post(
            element: NSApp as Any,
            notification: .announcementRequested,
            userInfo: [
                .announcement: message,
                .priority: (isQuiet ? NSAccessibilityPriorityLevel.low : .high).rawValue,
            ]
        )
    }
}
