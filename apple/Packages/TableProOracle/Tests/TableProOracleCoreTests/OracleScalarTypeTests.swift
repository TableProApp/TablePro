import TableProOracleCore
import Testing

struct OracleScalarTypeTests {
    @Test("A scalar type counts with its modifiers and in any case")
    func scalarTypes() {
        #expect(OracleScalarType.contains("NUMBER(10)"))
        #expect(OracleScalarType.contains("timestamp(6) with time zone"))
        #expect(OracleScalarType.contains("VARCHAR2(40 CHAR)"))
    }

    @Test("A LOB, LONG, XMLTYPE or object type does not count")
    func nonScalarTypes() {
        for typeName in ["CLOB", "NCLOB", "BLOB", "LONG", "XMLTYPE", "SYS.XMLTYPE", "VECTOR", "JSON", "HR.ADDRESS_T"] {
            #expect(!OracleScalarType.contains(typeName), "\(typeName)")
        }
    }
}
