package app.tablepro.model.connections.form

import app.tablepro.ffi.DriverInfo
import app.tablepro.ffi.SshAuthTag
import app.tablepro.ffi.TlsModeTag
import app.tablepro.interop.Environment
import app.tablepro.interop.hostCore
import app.tablepro.model.connections.ConnectionColor
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class ConnectionDraftTest {
    @get:Rule
    val folder = TemporaryFolder()

    private lateinit var postgres: DriverInfo
    private lateinit var sqlite: DriverInfo

    @Before
    fun start() {
        val engines = hostCore(folder.root).engines.associateBy { it.id }
        postgres = engines.getValue("postgres")
        sqlite = engines.getValue("sqlite")
    }

    @Test
    fun `a new connection starts with what the engine suggests`() {
        val draft = ConnectionDraft.new(postgres)

        assertEquals("5432" to postgres.defaultTlsMode, draft.port to draft.tlsMode)
        assertEquals(mapOf(FormField.Host to FieldProblem.Required), draft.problems(postgres))
    }

    @Test
    fun `each problem names its field`() {
        val draft =
            ConnectionDraft
                .new(postgres)
                .copy(
                    host = "https://db.example.com",
                    port = "70000",
                    usesSsh = true,
                    sshHost = "me@bastion",
                    sshPort = "0",
                    sshLogin = SshLogin.PrivateKey,
                )

        assertEquals(
            mapOf(
                FormField.Host to FieldProblem.NotAHost,
                FormField.Port to FieldProblem.NotAPort,
                FormField.SshHost to FieldProblem.NotAHost,
                FormField.SshPort to FieldProblem.NotAPort,
                FormField.SshUsername to FieldProblem.Required,
                FormField.SshKey to FieldProblem.Required,
            ),
            draft.problems(postgres),
        )
    }

    @Test
    fun `a file engine asks for a file, and a new one for the name to give it`() {
        val draft = ConnectionDraft.new(sqlite)

        assertEquals(mapOf(FormField.File to FieldProblem.Required), draft.problems(sqlite))
        assertEquals(
            mapOf(FormField.Name to FieldProblem.Required),
            draft.copy(file = DraftDatabase.Empty).problems(sqlite),
        )
    }

    @Test
    fun `a record comes back as the draft it was made from`() {
        val draft =
            ConnectionDraft.new(postgres).copy(
                name = "Shop",
                host = "db.example.com",
                database = "shop",
                username = "app",
                tlsMode = TlsModeTag.VERIFY_FULL,
                isTlsModeChosen = true,
                caFile = DraftFile("/files/1/ca.pem", "ca.pem", isNew = false),
                usesSsh = true,
                sshHost = "bastion",
                sshPort = "2222",
                sshUsername = "tunnel",
                sshLogin = SshLogin.PrivateKey,
                sshKey = DraftFile("/files/2/id_ed25519", "id_ed25519", isNew = false),
                environment = Environment.Staging,
                color = ConnectionColor.Teal,
            )

        val record = draft.toRecord("1", "Shop", saved = null, filePath = null)

        assertEquals(draft, ConnectionDraft.from(record, postgres, Environment.Staging))
        assertEquals(SshAuthTag.PrivateKey("/files/2/id_ed25519", hasPassphrase = true), record.ssh?.auth)
    }

    @Test
    fun `an edit keeps what the form does not show, and a tunnel that is off keeps its settings`() {
        val saved =
            ConnectionDraft
                .new(postgres)
                .copy(host = "db", usesSsh = true, sshHost = "bastion", sshUsername = "me")
                .toRecord("1", "Shop", saved = null, filePath = null)
                .copy(queryTimeoutSecs = 30u, tags = listOf("work"))

        val edited =
            ConnectionDraft
                .from(saved, postgres, Environment.None)
                .copy(usesSsh = false)
                .toRecord("1", "Shop", saved, filePath = null)

        assertEquals(30u to listOf("work"), edited.queryTimeoutSecs to edited.tags)
        assertEquals("bastion" to false, edited.ssh?.host to edited.ssh?.enabled)
    }

    @Test
    fun `a certificate goes with a mode that checks it`() {
        val draft =
            ConnectionDraft.new(postgres).copy(
                host = "db",
                tlsMode = TlsModeTag.REQUIRE,
                caFile = DraftFile("/files/1/ca.pem", "ca.pem", isNew = false),
            )

        assertNull(draft.toRecord("1", "Shop", null, null).tls.caFile)
        assertTrue(draft.copy(tlsMode = TlsModeTag.VERIFY_CA).verifiesCertificate)
    }

    @Test
    fun `a name is suggested from what was filled in`() {
        assertEquals(
            "shop@db.example.com",
            ConnectionDraft("postgres", host = "db.example.com", database = "shop").suggestedName,
        )
        assertEquals("db.example.com", ConnectionDraft("postgres", host = "db.example.com").suggestedName)
        assertEquals(
            "notes",
            ConnectionDraft("sqlite", file = DraftDatabase.Saved("/files/1/notes.sqlite")).suggestedName,
        )
    }
}
