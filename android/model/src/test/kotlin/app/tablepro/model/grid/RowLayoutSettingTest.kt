package app.tablepro.model.grid

import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class RowLayoutSettingTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val file by lazy { File(folder.root, "settings.preferences_pb") }

    @Test
    fun `a choice outlives the process`() =
        runBlocking<Unit> {
            inOneProcess { setting ->
                assertNull(setting.chosen.first())
                setting.choose(RowLayout.Grid)
            }

            inOneProcess { assertEquals(RowLayout.Grid, it.chosen.first()) }
        }

    @Test
    fun `a settings file that cannot be read counts as no choice`() =
        runBlocking<Unit> {
            file.mkdirs()

            inOneProcess { assertNull(it.chosen.first()) }
        }

    private suspend fun inOneProcess(use: suspend (RowLayoutSetting) -> Unit) {
        val process = Job()
        use(
            RowLayoutSetting(
                PreferenceDataStoreFactory.create(scope = CoroutineScope(Dispatchers.IO + process)) { file },
            ),
        )
        process.cancelAndJoin()
    }
}
