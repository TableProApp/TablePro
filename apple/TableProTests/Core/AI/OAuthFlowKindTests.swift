//
//  OAuthFlowKindTests.swift
//  TableProTests
//

@testable import TablePro
import Testing

@MainActor
struct OAuthFlowKindTests {
    @Test("Each OAuth provider declares its sign-in flow kind")
    func oauthFlowKinds() {
        AIProviderRegistration.registerAll()
        let registry = AIProviderRegistry.shared
        #expect(registry.descriptor(for: AIProviderType.copilot.rawValue)?.oauthFlowKind == .deviceCode)
        #expect(registry.descriptor(for: AIProviderType.chatgptCodex.rawValue)?.oauthFlowKind == .browserRedirect)
        #expect(registry.descriptor(for: AIProviderType.claude.rawValue)?.oauthFlowKind == nil)
    }
}
