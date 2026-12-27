plugins {
    id("tablepro.android-library")
    id("tablepro.host-core-tests")
}

android {
    namespace = "app.tablepro.interop"
    testFixtures.enable = true
    // android.util.Log answers nothing in a JVM test.
    testOptions.unitTests.isReturnDefaultValues = true
}

dependencies {
    api(project(":ffi"))
    api(libs.coroutines.core)

    testImplementation(testFixtures(project(":interop")))
    testImplementation(libs.coroutines.test)
    testImplementation(libs.junit)
    testImplementation(libs.turbine)

    androidTestImplementation(libs.androidx.test.core)
    androidTestImplementation(libs.androidx.test.junit)
    androidTestImplementation(libs.androidx.test.runner)
    androidTestImplementation(libs.coroutines.test)
}
