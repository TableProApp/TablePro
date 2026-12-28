plugins {
    id("tablepro.android-library")
    id("tablepro.core-boundary")
    id("tablepro.hilt")
    id("tablepro.host-core-tests")
}

android {
    namespace = "app.tablepro.model"
    testFixtures.enable = true
}

dependencies {
    api(project(":interop"))
    api(libs.androidx.datastore.preferences)
    implementation(libs.androidx.lifecycle.viewmodel)

    testFixturesApi(testFixtures(project(":interop")))
    testFixturesImplementation(libs.androidx.lifecycle.viewmodel)
    testFixturesImplementation(libs.junit)

    testImplementation(testFixtures(project(":interop")))
    testImplementation(libs.coroutines.test)
    testImplementation(libs.junit)
    testImplementation(libs.turbine)
}
