package app.tablepro.model.browse

import org.junit.Assert.assertEquals
import org.junit.Test

class JsonLayoutTest {
    @Test
    fun `each value gets a line and nothing is changed`() {
        val laidOut = layOutJson("""{"id":12345678901234567890,"tags":["a,b","{\"c\"}"],"none":{},"id": 1.0}""")

        assertEquals(
            """
            {
              "id": 12345678901234567890,
              "tags": [
                "a,b",
                "{\"c\"}"
              ],
              "none": {},
              "id": 1.0
            }
            """.trimIndent(),
            laidOut,
        )
    }

    @Test
    fun `text on lines already comes out the same`() {
        val laidOut = layOutJson("""{"a":[1,2]}""")

        assertEquals(laidOut, layOutJson(laidOut))
    }

    @Test
    fun `a value cut in the middle still reads`() {
        assertEquals("{\n  \"a\": \"b", layOutJson("""{"a": "b"""))
    }
}
