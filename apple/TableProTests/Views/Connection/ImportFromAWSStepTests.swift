//
//  ImportFromAWSStepTests.swift
//  TableProTests
//

@testable import TablePro
import Testing

@MainActor
struct ImportFromAWSStepTests {
    @Test("The step names RDS and Aurora, the only databases the discovery asks AWS for")
    func leadNamesWhatIsSearched() {
        #expect(AWSDiscoveryConfigurationStep.lead.contains("RDS and Aurora"))
        #expect(!AWSDiscoveryConfigurationStep.lead.contains("Redshift"))
    }
}
