import Testing

import TableProUIModels

struct SafeModePresentationTests {
    @Test("Each stored level maps to its own tile and switch, and back", arguments: SafeModePresentation.storedValues)
    func storedValuesRoundTrip(_ stored: String) {
        #expect(SafeModePresentation(storedValue: stored).storedValue == stored)
    }

    @Test("The six stored levels are six distinct choices, weakest first")
    func sixDistinctChoices() {
        let expected: [SafeModePresentation] = [
            SafeModePresentation(tile: .off),
            SafeModePresentation(tile: .askFirst),
            SafeModePresentation(tile: .askFirst, asksForEveryStatement: true),
            SafeModePresentation(tile: .askWithProof),
            SafeModePresentation(tile: .askWithProof, asksForEveryStatement: true),
            SafeModePresentation(tile: .readOnly)
        ]
        #expect(SafeModePresentation.all == expected)
        #expect(Set(SafeModePresentation.all).count == 6)
    }

    @Test("A level's one-line name adds the switch only where it is on")
    func nameCarriesTheSwitch() {
        let touchID = DeviceOwnerProof(biometry: .touchID, secret: .password)

        #expect(SafeModePresentation(storedValue: "alert").name(proof: touchID) == "Ask First")
        #expect(SafeModePresentation(storedValue: "alertFull").name(proof: touchID) == "Ask First, for every statement")
        #expect(SafeModePresentation(storedValue: "safeMode").name(proof: touchID) == "Ask with Touch ID or Password")
        #expect(SafeModePresentation(storedValue: "readOnly").name(proof: touchID) == "Read-Only")
    }

    @Test("A value no build here knows reads as Read-Only", arguments: ["someFutureLevel", "", "Alert", "off", "confirmWrites"])
    func unknownReadsAsStrictest(_ stored: String) {
        #expect(SafeModePresentation(storedValue: stored) == SafeModePresentation(tile: .readOnly))
    }

    @Test("Off and Read-Only never carry the switch", arguments: [SafeModeTile.off, .readOnly])
    func switchOnlyOnAskTiles(_ tile: SafeModeTile) {
        #expect(!SafeModePresentation(tile: tile, asksForEveryStatement: true).asksForEveryStatement)
        #expect(SafeModePresentation(tile: tile, asksForEveryStatement: true) == SafeModePresentation(tile: tile))
    }

    @Test("The proof tile names what the device's prompt asks")
    func proofTileTitles() {
        let titles: [(DeviceOwnerProof, String)] = [
            (DeviceOwnerProof(biometry: .touchID, secret: .password), "Ask with Touch ID or Password"),
            (DeviceOwnerProof(biometry: nil, secret: .password), "Ask with Password"),
            (DeviceOwnerProof(biometry: .faceID, secret: .passcode), "Ask with Face ID or Passcode"),
            (DeviceOwnerProof(biometry: .touchID, secret: .passcode), "Ask with Touch ID or Passcode"),
            (DeviceOwnerProof(biometry: .opticID, secret: .passcode), "Ask with Optic ID or Passcode"),
            (DeviceOwnerProof(biometry: nil, secret: .passcode), "Ask with Passcode")
        ]
        for (proof, title) in titles {
            #expect(SafeModeTile.askWithProof.title(proof: proof) == title)
        }
        let touchID = DeviceOwnerProof(biometry: .touchID, secret: .password)
        #expect(SafeModeTile.off.title(proof: touchID) == "Off")
        #expect(SafeModeTile.askFirst.title(proof: touchID) == "Ask First")
        #expect(SafeModeTile.readOnly.title(proof: touchID) == "Read-Only")
    }

    @Test("Every choice has its own detail line")
    func detailsAreDistinct() {
        let details = SafeModePresentation.all.map(\.detail)
        #expect(Set(details).count == details.count)
        #expect(details.allSatisfy { !$0.isEmpty })
    }

    @Test("The proof tile's symbol follows the device's biometry")
    func proofSymbols() {
        #expect(SafeModeTile.askWithProof.symbolName(proof: DeviceOwnerProof(biometry: .touchID, secret: .password)) == "touchid")
        #expect(SafeModeTile.askWithProof.symbolName(proof: DeviceOwnerProof(biometry: .faceID, secret: .passcode)) == "faceid")
        #expect(SafeModeTile.askWithProof.symbolName(proof: DeviceOwnerProof(biometry: nil, secret: .password)) == "key")
    }

    @Test("With no floor every tile and the switch are open")
    func noFloorOffersEverything() {
        let options = SafeModeOptions(allowedStoredValues: SafeModePresentation.storedValues)
        #expect(SafeModeTile.allCases.allSatisfy { options.offers($0) })
        #expect(options.offersEveryStatementSwitch(at: SafeModePresentation(tile: .askFirst)))
        #expect(!options.offersEveryStatementSwitch(at: SafeModePresentation(tile: .off)))
        #expect(!options.offersEveryStatementSwitch(at: SafeModePresentation(tile: .readOnly)))
    }

    @Test("A floor at Ask First for every statement leaves Ask First open with the switch held on")
    func floorBetweenTheTwoAskFirstLevels() {
        let options = SafeModeOptions(allowedStoredValues: ["alertFull", "safeMode", "safeModeFull", "readOnly"])
        #expect(!options.offers(.off))
        #expect(options.offers(.askFirst))
        #expect(options.choosing(.askFirst, asksForEveryStatement: false) == SafeModePresentation(tile: .askFirst, asksForEveryStatement: true))
        #expect(!options.offersEveryStatementSwitch(at: SafeModePresentation(tile: .askFirst, asksForEveryStatement: true)))
        #expect(options.offersEveryStatementSwitch(at: SafeModePresentation(tile: .askWithProof)))
        #expect(options.settingEveryStatement(false, at: SafeModePresentation(tile: .askFirst, asksForEveryStatement: true)) == nil)
    }

    @Test("A floor at the proof level for every statement closes Ask First and holds the switch on the proof tile")
    func floorAtTheStrictestAskLevel() {
        let options = SafeModeOptions(allowedStoredValues: ["safeModeFull", "readOnly"])
        #expect(!options.offers(.askFirst))
        #expect(options.choosing(.askFirst, asksForEveryStatement: true) == nil)
        #expect(options.choosing(.askWithProof, asksForEveryStatement: false) == SafeModePresentation(tile: .askWithProof, asksForEveryStatement: true))
        #expect(!options.offersEveryStatementSwitch(at: SafeModePresentation(tile: .askWithProof, asksForEveryStatement: true)))
        #expect(options.offers(.readOnly))
    }

    @Test("A Read-Only floor leaves only Read-Only")
    func readOnlyFloor() {
        let options = SafeModeOptions(allowedStoredValues: ["readOnly"])
        #expect(SafeModeTile.allCases.filter { options.offers($0) } == [.readOnly])
        #expect(options.choosing(.askWithProof, asksForEveryStatement: true) == nil)
    }

    @Test("Picking a tile keeps the switch where the floor allows it")
    func pickingKeepsTheSwitch() {
        let options = SafeModeOptions(allowedStoredValues: SafeModePresentation.storedValues)
        #expect(options.choosing(.askWithProof, asksForEveryStatement: true) == SafeModePresentation(tile: .askWithProof, asksForEveryStatement: true))
        #expect(options.choosing(.off, asksForEveryStatement: true) == SafeModePresentation(tile: .off))
        #expect(options.settingEveryStatement(true, at: SafeModePresentation(tile: .askFirst)) == SafeModePresentation(tile: .askFirst, asksForEveryStatement: true))
        #expect(options.settingEveryStatement(true, at: SafeModePresentation(tile: .off)) == nil)
    }
}
