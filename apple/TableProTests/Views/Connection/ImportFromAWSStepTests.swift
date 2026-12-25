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

    @Test("A search every region refused is a failure with AWS's words, not an empty result")
    func everyRegionFailing() {
        let offline = "The Internet connection appears to be offline."
        let failures = [(region: "us-east-1", message: offline), (region: "eu-west-1", message: offline)]

        #expect(ImportFromAWSSheet.searchFailure(regions: ["us-east-1", "eu-west-1"], failures: failures) == offline)
        #expect(ImportFromAWSSheet.searchFailure(regions: ["us-east-1", "eu-west-1", "us-west-2"], failures: failures) == nil)
        #expect(ImportFromAWSSheet.searchFailure(regions: ["us-east-1"], failures: []) == nil)
    }
}
