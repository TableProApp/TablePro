import Testing

@testable import TableProMySQLCore

struct MySQLRoutineCallTests {
    private typealias Parameter = MySQLRoutineCall.Parameter

    private func procedure(_ parameters: [Parameter], name: String = "place_order") -> MySQLRoutineCall {
        MySQLRoutineCall(schema: "shop", name: name, isFunction: false, parameters: parameters)
    }

    @Test("A procedure with only inputs is one CALL")
    func inputsOnly() {
        let call = procedure([
            Parameter(name: "customer", mode: "IN", typeName: "int"),
            Parameter(name: "note", mode: "IN", typeName: "varchar(50)")
        ])
        #expect(call.statement(markers: ["customer", "note"]) == "CALL `shop`.`place_order`(:customer, :note);")
        #expect(procedure([]).statement(markers: []) == "CALL `shop`.`place_order`();")
    }

    @Test("Outputs go through user variables that a last SELECT reads back")
    func outputs() {
        let call = procedure([
            Parameter(name: "customer", mode: "IN", typeName: "int"),
            Parameter(name: "total", mode: "OUT", typeName: "decimal(10,2)"),
            Parameter(name: "status", mode: "INOUT", typeName: "varchar(20)")
        ])
        #expect(call.statement(markers: ["customer", nil, "status"]) == """
            SET @status = :status;
            CALL `shop`.`place_order`(:customer, @total, @status);
            SELECT @total AS `total`, @status AS `status`;
            """)
    }

    @Test("A function is a SELECT named after it, and its parameters are inputs without a mode")
    func function() {
        let call = MySQLRoutineCall(
            schema: nil, name: "tax", isFunction: true,
            parameters: [Parameter(name: "amount", mode: nil, typeName: "decimal(10,2)")]
        )
        #expect(call.statement(markers: ["amount"]) == "SELECT `tax`(:amount) AS `tax`;")
    }

    @Test("A bit and a spatial value are converted, because both arrive as text")
    func convertedTypes() {
        let call = procedure([
            Parameter(name: "flags", mode: "IN", typeName: "bit(4)"),
            Parameter(name: "spot", mode: "INOUT", typeName: "point")
        ])
        #expect(call.statement(markers: ["flags", "spot"]) == """
            SET @spot = ST_GeomFromText(:spot);
            CALL `shop`.`place_order`(CAST(:flags AS UNSIGNED), @spot);
            SELECT @spot AS `spot`;
            """)
    }

    @Test("Names that hold quotes and semicolons stay names")
    func hostileNames() {
        let call = procedure([Parameter(name: "a`; DROP", mode: "OUT", typeName: "int")], name: "p`; DROP TABLE t; -- ")
        #expect(call.statement(markers: [nil]) == """
            CALL `shop`.`p``; DROP TABLE t; -- `(@`a``; DROP`);
            SELECT @`a``; DROP` AS `a``; DROP`;
            """)
    }

    @Test("The parameter read names the one routine, with its quotes escaped")
    func parameterRead() {
        let query = MySQLObjectQueries.routineParameters(schema: "shop", routine: "it's", exactSchema: false)
        #expect(query.contains("SPECIFIC_NAME = 'it\\'s'") || query.contains("SPECIFIC_NAME = 'it''s'"))
        #expect(query.contains("SPECIFIC_SCHEMA = 'shop'"))
    }
}
