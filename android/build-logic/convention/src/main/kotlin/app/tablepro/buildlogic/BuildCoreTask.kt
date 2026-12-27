package app.tablepro.buildlogic

import org.gradle.api.file.DirectoryProperty
import org.gradle.api.file.FileSystemOperations
import org.gradle.api.provider.ListProperty
import org.gradle.api.provider.Property
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.TaskAction
import org.gradle.work.DisableCachingByDefault
import java.io.File
import javax.inject.Inject

/** Builds `tablepro-ffi`. A subclass says for which system. */
@DisableCachingByDefault(because = "the libraries are large, and Cargo already keeps what it built")
abstract class BuildCoreTask : CargoTask() {
    @get:Input
    abstract val engines: ListProperty<String>

    /** A profile of the workspace's `Cargo.toml`. */
    @get:Input
    abstract val profile: Property<String>

    @get:OutputDirectory
    abstract val outputDirectory: DirectoryProperty

    @get:Inject
    abstract val files: FileSystemOperations

    protected fun build(
        target: String?,
        libraryName: String,
        folder: String,
        environment: Map<String, String>,
        linkArguments: List<String>,
    ) {
        val arguments =
            buildList {
                addAll(listOf("rustc", "--locked", "--package", "tablepro-ffi", "--lib", "--crate-type", "cdylib"))
                addAll(listOf("--no-default-features", "--features", engines.get().joinToString(",")))
                addAll(listOf("--profile", profile.get()))
                if (target != null) addAll(listOf("--target", target))
                add("--")
                linkArguments.forEach { addAll(listOf("-C", "link-arg=$it")) }
            }
        cargo(arguments, environment)

        val profileFolder = if (profile.get() == "dev") "debug" else profile.get()
        val built = listOfNotNull(target, profileFolder, libraryName).fold(targetDirectory, File::resolve)
        files.sync {
            from(built)
            into(outputDirectory.dir(folder))
        }
    }
}

/** The core for this computer, which writes the bindings and runs under the JVM tests. */
@DisableCachingByDefault(because = "the libraries are large, and Cargo already keeps what it built")
abstract class BuildHostCoreTask : BuildCoreTask() {
    @TaskAction
    fun build() =
        build(
            target = null,
            libraryName = System.mapLibraryName("tablepro_ffi"),
            folder = ".",
            environment = emptyMap(),
            linkArguments = emptyList(),
        )
}
