import TableProDamengCore
import Testing

struct DamengReadBudgetTests {
    @Test("A later statement of a script gets what the earlier ones left")
    func laterStatementGetsTheRest() {
        var budget = DamengReadBudget(byteLimit: 1_000)
        #expect(budget.bridgeByteLimit == 1_000)
        budget.spend(400)
        #expect(budget.bridgeByteLimit == 600)
    }

    @Test("A spent budget still limits the next statement", arguments: [1_000, 5_000])
    func spentBudgetIsNotNoLimit(bytes: Int) {
        var budget = DamengReadBudget(byteLimit: 1_000)
        budget.spend(bytes)
        #expect(budget.bridgeByteLimit == 1)
    }

    @Test("A read without a limit stays without one")
    func noLimitStaysNone() {
        var budget = DamengReadBudget(byteLimit: nil)
        budget.spend(5_000)
        #expect(budget.bridgeByteLimit == 0)
    }
}
