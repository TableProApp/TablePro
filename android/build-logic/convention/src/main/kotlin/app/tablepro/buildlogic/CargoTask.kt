package app.tablepro.buildlogic

import org.gradle.api.DefaultTask
import org.gradle.api.file.ConfigurableFileCollection
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.tasks.InputFiles
import org.gradle.api.tasks.Internal
import org.gradle.api.tasks.PathSensitive
import org.gradle.api.tasks.PathSensitivity
import org.gradle.process.ExecOperations
import java.io.File
import javax.inject.Inject

/** Runs Cargo at the top of the repository. Gradle skips the call when [sources] are unchanged. */
abstract class CargoTask : DefaultTask() {
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val sources: ConfigurableFileCollection

    @get:Internal
    abstract val workspace: DirectoryProperty

    @get:Inject
    abstract val exec: ExecOperations

    // Of its own, so a build does not wait for the lock of an editor that checks the workspace.
    @get:Internal
    protected val targetDirectory: File get() = workspace.get().asFile.resolve("target/android")

    protected fun cargo(
        arguments: List<String>,
        environment: Map<String, String> = emptyMap(),
    ) {
        exec.exec {
            workingDir = workspace.get().asFile
            executable = cargoExecutable()
            args(arguments)
            environment(environment + ("CARGO_TARGET_DIR" to targetDirectory.path))
        }
    }

    // Android Studio started from the Dock or a launcher does not have the shell's PATH.
    private fun cargoExecutable(): String {
        val home = System.getenv("CARGO_HOME")?.let(::File) ?: File(System.getProperty("user.home"), ".cargo")
        return listOf("cargo", "cargo.exe").map { home.resolve("bin/$it") }.firstOrNull(File::canExecute)?.path
            ?: "cargo"
    }
}
