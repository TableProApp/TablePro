package app.tablepro.buildlogic

import com.android.build.api.dsl.CommonExtension
import org.gradle.api.JavaVersion
import org.gradle.api.Project
import org.gradle.api.artifacts.MinimalExternalModuleDependency
import org.gradle.api.artifacts.VersionCatalog
import org.gradle.api.artifacts.VersionCatalogsExtension
import org.gradle.api.provider.Provider
import org.gradle.kotlin.dsl.getByType

internal val Project.catalog: VersionCatalog
    get() = extensions.getByType<VersionCatalogsExtension>().named("libs")

internal fun Project.library(alias: String): Provider<MinimalExternalModuleDependency> =
    catalog.findLibrary(alias).get()

internal fun Project.configureAndroid(android: CommonExtension) {
    android.compileSdk {
        version = release(37) { minorApiLevel = 1 }
    }
    android.ndkVersion = catalog.findVersion("ndk").get().requiredVersion
    android.defaultConfig.minSdk = 28
    android.defaultConfig.testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    android.compileOptions.sourceCompatibility = JavaVersion.VERSION_21
    android.compileOptions.targetCompatibility = JavaVersion.VERSION_21
    android.lint.warningsAsErrors = true
    // Dependabot reports new versions. As a lint error, a release made elsewhere would turn this build red.
    android.lint.disable += setOf("AndroidGradlePluginVersion", "GradleDependency", "NewerVersionAvailable")
}
