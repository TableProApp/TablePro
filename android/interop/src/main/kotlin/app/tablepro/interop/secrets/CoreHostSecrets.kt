package app.tablepro.interop.secrets

import app.tablepro.ffi.HostSecretException
import app.tablepro.ffi.HostSecrets
import app.tablepro.ffi.ProfileKindTag
import app.tablepro.ffi.SecretDeletionTag
import app.tablepro.ffi.SecretItemTag
import app.tablepro.ffi.SecretKindTag
import java.io.IOException
import java.security.GeneralSecurityException

/** Keeps the core's secrets in [file]. Android shows them to nobody, so their labels go nowhere. */
internal class CoreHostSecrets(
    private val file: SecretFile,
) : HostSecrets {
    override fun load(
        connectionId: String,
        kind: SecretKindTag,
    ): String? = guarded { file.read(name(connectionId, kind)) }

    override fun store(
        connectionId: String,
        kind: SecretKindTag,
        secret: String,
        label: String,
    ): Unit = guarded { file.write(name(connectionId, kind), secret) }

    override fun relabel(
        connectionId: String,
        kind: SecretKindTag,
        label: String,
    ): Unit = Unit

    override fun delete(
        connectionId: String,
        kind: SecretKindTag,
    ): Unit = guarded { file.delete { it == name(connectionId, kind) } }

    override fun deleteConnection(connectionId: String): Unit =
        guarded { file.delete { it.startsWith("connection/$connectionId/") } }

    override fun deleteProfile(
        profileId: String,
        kind: ProfileKindTag,
    ): SecretDeletionTag {
        val owner =
            when (kind) {
                ProfileKindTag.SSH -> "ssh-profile/$profileId/"
                ProfileKindTag.CREDENTIAL -> "credential-profile/$profileId/"
            }
        guarded { file.delete { it.startsWith(owner) } }
        return SecretDeletionTag.DELETED
    }

    override fun loadItem(item: SecretItemTag): String? = guarded { file.read(name(item)) }

    override fun storeItem(
        item: SecretItemTag,
        secret: String,
    ): Unit = guarded { file.write(name(item), secret) }

    override fun deleteItem(item: SecretItemTag): Unit = guarded { file.delete { it == name(item) } }

    // The names are in the file, so they never change.
    private fun name(
        connectionId: String,
        kind: SecretKindTag,
    ): String {
        val secret =
            when (kind) {
                SecretKindTag.DATABASE_PASSWORD -> "database-password"
                SecretKindTag.SSH_PASSWORD -> "ssh-password"
                SecretKindTag.SSH_PASSPHRASE -> "ssh-passphrase"
            }
        return "connection/$connectionId/$secret"
    }

    private fun name(item: SecretItemTag): String =
        when (item) {
            SecretItemTag.McpToken -> "item/mcp-token"
            SecretItemTag.AnthropicKey -> "item/anthropic-key"
            SecretItemTag.OpenAiKey -> "item/openai-key"
            SecretItemTag.OpenAiCompatibleKey -> "item/openai-compatible-key"
            SecretItemTag.AccountRefreshToken -> "item/account-refresh-token"
            is SecretItemTag.AccountRefreshTokenFor -> "item/account-refresh-token/${item.signInKey}"
        }

    // The core tells "could not be read" from "none stored" and asks the person, so neither is ever a null.
    private inline fun <T> guarded(work: () -> T): T =
        try {
            work()
        } catch (error: GeneralSecurityException) {
            throw HostSecretException.Unavailable(error.toString())
        } catch (error: DamagedFileException) {
            throw HostSecretException.Unavailable(error.toString())
        } catch (error: IOException) {
            throw HostSecretException.Failed(error.toString())
        }
}
