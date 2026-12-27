package app.tablepro.common

import androidx.compose.material3.Text
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.ffi.NetworkAddress
import app.tablepro.ffi.TlsFailureTag
import app.tablepro.interop.TableProException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

@RunWith(AndroidJUnit4::class)
class ErrorWordsTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun `the core still has every code this app has words for`() {
        val sources = File("../../core/crates").walk().filter { it.extension == "rs" }.toList()
        assertTrue("no sources in ${File("../../core/crates").canonicalPath}", sources.isNotEmpty())

        val text = sources.joinToString("\n") { it.readText() }

        assertEquals(emptyList<String>(), ERROR_WORDS.keys.filter { "\"$it\"" !in text })
    }

    @Test
    fun `the cause has the first word, and what it was a part of the next`() {
        show(failure("transport.ssh", "ssh.authentication_rejected"))

        compose
            .onNodeWithText("The SSH server refused the login. Check the SSH user and the password or key.")
            .assertIsDisplayed()
    }

    @Test
    fun `a cause without words says what it was a part of, and shows its code`() {
        show(failure("transport.ssh", "ssh.something_new"))

        compose
            .onNodeWithText("The SSH tunnel couldn’t be opened.\n\nError code: ssh.something_new")
            .assertIsDisplayed()
    }

    @Test
    fun `an unknown error shows its code`() {
        show(failure("driver.something_new"))

        compose
            .onNodeWithText("Something went wrong.\n\nError code: driver.something_new")
            .assertIsDisplayed()
    }

    @Test
    fun `a certificate says what is wrong with it`() {
        show(TableProException(failure("driver.tls").info.copy(tlsFailure = TlsFailureTag.EXPIRED)))

        compose.onNodeWithText("expired", substring = true).assertIsDisplayed()
    }

    @Test
    fun `an IPv6 address has brackets`() {
        assertEquals("[fd00::1]:5432", NetworkAddress("fd00::1", 5432u).text)
        assertEquals("192.168.1.20:5432", NetworkAddress("192.168.1.20", 5432u).text)
    }

    private fun show(error: TableProException) = compose.setContent { Text(errorDetails(error)) }
}

internal fun failure(vararg codes: String): TableProException {
    val info = TableProException.cancelled().info
    return TableProException(info.copy(code = codes.last(), codes = codes.toList()))
}
