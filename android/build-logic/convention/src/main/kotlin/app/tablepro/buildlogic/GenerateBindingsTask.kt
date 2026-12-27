package app.tablepro.buildlogic

import org.gradle.api.file.DirectoryProperty
import org.gradle.api.tasks.CacheableTask
import org.gradle.api.tasks.InputDirectory
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.PathSensitive
import org.gradle.api.tasks.PathSensitivity
import org.gradle.api.tasks.TaskAction

/** Writes the Kotlin bindings from the metadata a built core carries. */
@CacheableTask
abstract class GenerateBindingsTask : CargoTask() {
    @get:InputDirectory
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val library: DirectoryProperty

    @get:OutputDirectory
    abstract val outputDirectory: DirectoryProperty

    @TaskAction
    fun generate() {
        val output = outputDirectory.get().asFile
        output.deleteRecursively()
        cargo(
            listOf("run", "--locked", "--quiet", "--package", "tablepro-bindgen", "--bin", "uniffi-bindgen", "--") +
                listOf(
                    "generate",
                    library
                        .get()
                        .asFile
                        .resolve(System.mapLibraryName("tablepro_ffi"))
                        .path,
                ) +
                listOf("--language", "kotlin", "--no-format", "--out-dir", output.path),
        )
        check(output.walk().any { it.extension == "kt" && it.length() > 0 }) { "the generator wrote no Kotlin" }
    }
}
