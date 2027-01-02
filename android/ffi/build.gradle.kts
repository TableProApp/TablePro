import app.tablepro.buildlogic.Abi
import app.tablepro.buildlogic.BuildAndroidCoreTask
import app.tablepro.buildlogic.BuildCoreTask
import app.tablepro.buildlogic.BuildHostCoreTask
import app.tablepro.buildlogic.CargoTask
import app.tablepro.buildlogic.GenerateBindingsTask
import org.jetbrains.kotlin.gradle.dsl.ExplicitApiMode

plugins {
    id("tablepro.android-library")
}

android {
    namespace = "app.tablepro.ffi"
    defaultConfig.consumerProguardFiles("consumer-rules.pro")
}

// The generator writes no visibility and no promise about warnings.
kotlin {
    explicitApi = ExplicitApiMode.Disabled
    compilerOptions.allWarningsAsErrors = false
}

dependencies {
    api(variantOf(libs.jna) { artifactType("aar") })
    implementation(libs.androidx.annotation)
    implementation(libs.coroutines.core)
}

val repository = isolated.rootProject.projectDirectory.dir("..")

tasks.withType<CargoTask>().configureEach {
    workspace = repository
    sources.from(
        repository.files("Cargo.toml", "Cargo.lock", "rust-toolchain.toml"),
        fileTree(repository.dir("core/crates")) {
            exclude("*/tests/**", "*/benches/**", "*/examples/**", "drivers/*/tests/**")
        },
    )
}

tasks.withType<BuildCoreTask>().configureEach {
    // scripts/ci/check-shipped-fakes.sh names the same features.
    engines = listOf("mongodb", "mysql", "postgres", "redis", "sqlite")
}

val buildHostCore = tasks.register<BuildHostCoreTask>("buildHostCore") {
    profile = "dev"
    // A phone's core opens encrypted files. On a Mac the driver leaves that out unless it is asked for.
    engines.add("tablepro-driver-sqlite/sqlcipher")
    outputDirectory = layout.buildDirectory.dir("core/host")
}

val generateBindings = tasks.register<GenerateBindingsTask>("generateBindings") {
    library = buildHostCore.flatMap { it.outputDirectory }
}

// Other modules' JVM tests load the core built for this computer (tablepro.host-core-tests).
configurations.consumable("hostCore") {
    outgoing.artifact(buildHostCore.flatMap { it.outputDirectory })
}

// Both by default. `-Ptablepro.abis=arm64-v8a` skips the other while working on one emulator.
val abis = providers
    .gradleProperty("tablepro.abis")
    .map { wanted -> wanted.split(',').map { folder -> Abi.values().first { it.folder == folder } } }
    .getOrElse(Abi.values().toList())

androidComponents {
    onVariants { variant ->
        variant.sources.kotlin!!.addGeneratedSourceDirectory(generateBindings, GenerateBindingsTask::outputDirectory)
        abis.forEach { abi ->
            val name = "build${variant.name.replaceFirstChar(Char::uppercase)}Core${abi.name}"
            val buildCore = tasks.register<BuildAndroidCoreTask>(name) {
                this.abi = abi
                profile = if (variant.buildType == "release") "android" else "dev"
                minSdk = variant.minSdk.apiLevel
                ndkVersion = libs.versions.ndk
                ndk = sdkComponents.ndkDirectory
            }
            variant.sources.jniLibs!!.addGeneratedSourceDirectory(buildCore, BuildAndroidCoreTask::outputDirectory)
        }
    }
}
