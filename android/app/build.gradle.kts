plugins {
    id("tablepro.android-application")
    id("tablepro.compose")
    id("tablepro.core-boundary")
    id("tablepro.hilt")
    id("tablepro.host-core-tests")
    id("androidx.baselineprofile")
    id("org.jetbrains.kotlin.plugin.serialization")
}

android {
    namespace = "app.tablepro"
    defaultConfig {
        applicationId = "app.tablepro"
        targetSdk = 37
        versionCode = 1
        versionName = "0.1.0"
        // JNA also brings libraries for phones the core is not built for, where the app would install and not start.
        ndk.abiFilters += listOf("arm64-v8a", "x86_64")
    }
    buildFeatures.buildConfig = true
    buildTypes {
        debug {
            applicationIdSuffix = ".debug"
        }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
            // Play names the Rust functions in a crash from these.
            ndk.debugSymbolLevel = "FULL"
        }
    }
    testOptions.unitTests.isIncludeAndroidResources = true
}

androidComponents {
    // What :benchmark drives: these two are the release build with a page that no release has.
    listOf("benchmarkRelease", "nonMinifiedRelease").forEach { name ->
        onVariants(selector().withName(name)) { variant ->
            variant.sources.manifests.addStaticManifestFile("src/benchmark/AndroidManifest.xml")
            variant.sources.kotlin!!.addStaticSourceDirectory("src/benchmark/kotlin")
        }
    }
}

dependencies {
    baselineProfile(project(":benchmark"))
    implementation(project(":interop"))
    implementation(project(":model"))
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material3.adaptive)
    implementation(libs.androidx.compose.material3.adaptive.layout)
    implementation(libs.androidx.compose.material3.adaptive.navigation3)
    implementation(libs.androidx.compose.material3.navigation.suite)
    implementation(libs.androidx.hilt.viewmodel.compose)
    implementation(libs.androidx.lifecycle.process)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.navigation3)
    implementation(libs.androidx.navigation3.runtime)
    implementation(libs.androidx.navigation3.ui)
    implementation(libs.androidx.profileinstaller)
    implementation(libs.coroutines.android)
    implementation(libs.serialization.core)

    androidTestImplementation(libs.androidx.compose.ui.test.junit4)
    androidTestImplementation(libs.androidx.test.core)
    androidTestImplementation(libs.androidx.test.junit)
    androidTestImplementation(libs.androidx.test.runner)
    androidTestImplementation(libs.androidx.test.uiautomator)
    debugImplementation(libs.androidx.compose.ui.test.manifest)
    testImplementation(testFixtures(project(":interop")))
    testImplementation(testFixtures(project(":model")))
    testImplementation(libs.androidx.compose.ui.test.junit4)
    testImplementation(libs.androidx.test.junit)
    testImplementation(libs.junit)
    testImplementation(libs.robolectric)
}

// ErrorWordsTest looks for the error codes in the core's sources.
tasks.withType<Test>().configureEach {
    inputs
        .files(fileTree(rootDir.resolve("../core/crates")) { include("**/*.rs") })
        .withPropertyName("coreSources")
        .withPathSensitivity(PathSensitivity.RELATIVE)
}
