package app.tablepro.buildlogic

import org.gradle.api.DefaultTask
import org.gradle.api.GradleException
import org.gradle.api.file.ConfigurableFileCollection
import org.gradle.api.file.Directory
import org.gradle.api.file.RegularFile
import org.gradle.api.file.RegularFileProperty
import org.gradle.api.provider.ListProperty
import org.gradle.api.tasks.CacheableTask
import org.gradle.api.tasks.Classpath
import org.gradle.api.tasks.OutputFile
import org.gradle.api.tasks.TaskAction
import org.objectweb.asm.ClassReader
import org.objectweb.asm.ClassWriter
import org.objectweb.asm.commons.ClassRemapper
import org.objectweb.asm.commons.Remapper
import java.io.File
import java.util.zip.ZipFile

/**
 * Fails when a class of this module names a generated type that must stay in `:interop`: an object, since a closed one
 * passed to the core is undefined behaviour, or a record that prints the secrets it holds.
 */
@CacheableTask
abstract class CheckCoreBoundaryTask : DefaultTask() {
    @get:Classpath
    abstract val classFolders: ListProperty<Directory>

    @get:Classpath
    abstract val classJars: ListProperty<RegularFile>

    @get:Classpath
    abstract val generatedClasses: ConfigurableFileCollection

    @get:OutputFile
    abstract val report: RegularFileProperty

    @TaskAction
    fun check() {
        val kept =
            generatedClasses.files
                .flatMap(::classesIn)
                .filter(::mustStay)
                .mapTo(HashSet()) { it.className } +
                HOLD_SECRETS
        check(kept.size > HOLD_SECRETS.size) { "found no generated objects, so nothing was checked" }

        val leaks =
            (classFolders.get().map { it.asFile } + classJars.get().map { it.asFile })
                .flatMap(::classesIn)
                .flatMap { reader ->
                    namesIn(reader).filter { it.substringBefore('$') in kept }.map { "${reader.className} uses $it" }
                }.map { it.replace('/', '.') }
        report.get().asFile.writeText(leaks.joinToString("\n"))
        if (leaks.isNotEmpty()) {
            throw GradleException(
                "Only :interop may use these. Give it a class of its own there:\n" + leaks.joinToString("\n"),
            )
        }
    }

    // Each object comes with an interface of its methods.
    private fun mustStay(reader: ClassReader) =
        DISPOSABLE in reader.interfaces || reader.className.endsWith("Interface")

    private fun namesIn(reader: ClassReader): Set<String> {
        val names = sortedSetOf<String>()
        val collector =
            object : Remapper(org.objectweb.asm.Opcodes.ASM9) {
                override fun map(internalName: String): String {
                    names += internalName
                    return internalName
                }
            }
        reader.accept(ClassRemapper(ClassWriter(0), collector), 0)
        return names
    }

    private fun classesIn(root: File): List<ClassReader> =
        when {
            root.isDirectory -> {
                root
                    .walk()
                    .filter { it.extension == "class" }
                    .map { ClassReader(it.readBytes()) }
                    .toList()
            }

            root.isFile -> {
                ZipFile(root).use { zip ->
                    zip
                        .entries()
                        .asSequence()
                        .filter { it.name.endsWith(".class") }
                        .map { ClassReader(zip.getInputStream(it).readBytes()) }
                        .toList()
                }
            }

            else -> {
                emptyList()
            }
        }

    private companion object {
        const val DISPOSABLE = "app/tablepro/ffi/Disposable"
        val HOLD_SECRETS =
            setOf("AppSshKey", "ConnectionSecrets", "FileOpenRequest", "PromptAnswer").map { "app/tablepro/ffi/$it" }
    }
}
