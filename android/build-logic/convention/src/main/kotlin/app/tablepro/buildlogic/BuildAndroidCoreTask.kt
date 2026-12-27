package app.tablepro.buildlogic

import org.gradle.api.file.DirectoryProperty
import org.gradle.api.provider.Property
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.Internal
import org.gradle.api.tasks.TaskAction
import org.gradle.work.DisableCachingByDefault

/** The core for one kind of phone, in the folder the packager reads it from. */
@DisableCachingByDefault(because = "the libraries are large, and Cargo already keeps what it built")
abstract class BuildAndroidCoreTask : BuildCoreTask() {
    @get:Input
    abstract val abi: Property<Abi>

    @get:Input
    abstract val minSdk: Property<Int>

    @get:Input
    abstract val ndkVersion: Property<String>

    @get:Internal
    abstract val ndk: DirectoryProperty

    @TaskAction
    fun build() {
        val abi = abi.get()
        val tools = toolFolder()
        val suffix = if (isWindows) ".cmd" else ""
        val clang = tools.resolve("${abi.target}${minSdk.get()}-clang$suffix").path
        val variable = abi.target.replace('-', '_')
        build(
            target = abi.target,
            libraryName = "libtablepro_ffi.so",
            folder = abi.folder,
            environment =
                mapOf(
                    "ANDROID_NDK_HOME" to ndk.get().asFile.path,
                    "AR_$variable" to tools.resolve(if (isWindows) "llvm-ar.exe" else "llvm-ar").path,
                    "CC_$variable" to clang,
                    "CXX_$variable" to tools.resolve("${abi.target}${minSdk.get()}-clang++$suffix").path,
                    "CARGO_TARGET_${variable.uppercase()}_LINKER" to clang,
                ),
            // The Play Console matches a crash to its symbols by this ID, and rustc asks the linker for none.
            linkArguments = listOf("-Wl,--build-id=sha1"),
        )
    }

    private fun toolFolder() =
        ndk.get().asFile.resolve("toolchains/llvm/prebuilt").let { prebuilt ->
            // The NDK ships one host folder, whose name says x86_64 on an Apple silicon Mac too.
            checkNotNull(prebuilt.listFiles()?.singleOrNull { it.isDirectory }) { "no toolchain in $prebuilt" }
                .resolve("bin")
        }

    private val isWindows get() = System.getProperty("os.name").startsWith("Windows")
}

enum class Abi(
    val folder: String,
    val target: String,
) {
    ARM64("arm64-v8a", "aarch64-linux-android"),
    X86_64("x86_64", "x86_64-linux-android"),
}
