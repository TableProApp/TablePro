import Testing

@testable import TableProMSSQLCore

struct MSSQLRoutineCallTests {
    private typealias Parameter = MSSQLRoutineCall.Parameter

    private func call(
        _ form: MSSQLRoutineCall.Form,
        _ parameters: [Parameter],
        name: String = "place_order"
    ) -> MSSQLRoutineCall {
        MSSQLRoutineCall(schema: "dbo", name: name, form: form, parameters: parameters)
    }

    private func input(_ name: String, _ type: String, base: String? = nil) -> Parameter {
        Parameter(name: name, isOutput: false, typeName: type, baseTypeName: base ?? type)
    }

    @Test("Inputs are named, and one without a marker is left out for its default")
    func inputs() {
        let procedure = call(.procedure, [input("@customer", "int"), input("@note", "nvarchar(50)", base: "nvarchar")])
        #expect(procedure.statement(markers: ["customer", "note"]) == """
            DECLARE @return_code int
            EXEC @return_code = [dbo].[place_order] @customer = :customer, @note = :note
            SELECT @return_code AS [Return Code]
            """)
        #expect(procedure.statement(markers: [nil, "note"]).contains("[place_order] @note = :note\n"))
        #expect(call(.procedure, []).statement(markers: []).contains("EXEC @return_code = [dbo].[place_order]\n"))
    }

    @Test("Outputs are declared, passed as OUTPUT and read back beside the return code")
    func outputs() {
        let procedure = call(.procedure, [
            input("@customer", "int"),
            Parameter(name: "@total", isOutput: true, typeName: "decimal(10,2)", baseTypeName: "decimal"),
            Parameter(name: "@email", isOutput: true, typeName: "[dbo].[Email]", baseTypeName: "varchar")
        ])
        #expect(procedure.statement(markers: ["customer", "total", nil]) == """
            DECLARE @total decimal(10,2) = :total, @email [dbo].[Email], @return_code int
            EXEC @return_code = [dbo].[place_order] @customer = :customer, @total = @total OUTPUT, @email = @email OUTPUT
            SELECT @total AS [total], @email AS [email], @return_code AS [Return Code]
            """)
    }

    @Test("The batch holds no semicolon, so a script never splits it")
    func noSemicolon() {
        let procedure = call(.procedure, [
            Parameter(name: "@total", isOutput: true, typeName: "int", baseTypeName: "int")
        ])
        #expect(!procedure.statement(markers: ["total"]).contains(";"))
    }

    @Test("A type nvarchar can't become goes through CONVERT in a variable", arguments: [
        ("varbinary(16)", "varbinary", "varbinary(16) = CONVERT(varbinary(16), :v, 1)"),
        ("image", "image", "varbinary(max) = CONVERT(varbinary(max), :v, 1)"),
        ("timestamp", "timestamp", "binary(8) = CONVERT(binary(8), :v, 1)"),
        ("sql_variant", "sql_variant", "sql_variant = CONVERT(nvarchar(4000), :v)")
    ])
    func convertedTypes(type: String, base: String, declaration: String) {
        let batch = call(.procedure, [input("@v", type, base: base)]).statement(markers: ["v"])
        #expect(batch.hasPrefix("DECLARE @v \(declaration), @return_code int\n"))
        #expect(batch.contains("@v = @v\n"))
    }

    @Test("A parameter named like the return code's variable keeps its name", arguments: ["@return_code", "@Return_Code"])
    func returnCodeClash(name: String) {
        let batch = call(.procedure, [input(name, "int")]).statement(markers: ["code"])
        #expect(batch.contains("EXEC @return_code_ = [dbo].[place_order] \(name) = :code"))
    }

    @Test("A function takes DEFAULT in place of a value left out")
    func functions() {
        let parameters = [input("@a", "int"), input("@b", "varbinary(4)", base: "varbinary")]
        #expect(call(.scalarFunction, parameters, name: "tax").statement(markers: ["a", "b"])
            == "SELECT [dbo].[tax](:a, CONVERT(varbinary(4), :b, 1)) AS [tax]")
        #expect(call(.tableFunction, parameters, name: "lines").statement(markers: ["a", nil])
            == "SELECT * FROM [dbo].[lines](:a, DEFAULT)")
    }

    @Test("Names that hold brackets and semicolons stay names")
    func hostileNames() {
        let batch = call(.scalarFunction, [], name: "f]; DROP TABLE t; --").statement(markers: [])
        #expect(batch == "SELECT [dbo].[f]]; DROP TABLE t; --]() AS [f]]; DROP TABLE t; --]")
    }

    @Test("The object type picks the call, and an aggregate has none")
    func forms() {
        #expect(MSSQLRoutineCall.Form(objectType: "P ") == .procedure)
        #expect(MSSQLRoutineCall.Form(objectType: "FS") == .scalarFunction)
        #expect(MSSQLRoutineCall.Form(objectType: "if") == .tableFunction)
        #expect(MSSQLRoutineCall.Form(objectType: "AF") == nil)
    }
}
