//
//  ChatApprovalEnvironment.swift
//  TablePro
//

import SwiftUI

internal extension EnvironmentValues {
    @Entry var chatPrimaryPendingToolUseId: String?

    @Entry var chatApprovalConnectionName: String?

    @Entry var chatApprovalSessionId: UUID?

    // Set by the transcript, the one view that sees both a call and the result answering it.
    @Entry var chatToolCalls = ChatToolCallIndex()
}
