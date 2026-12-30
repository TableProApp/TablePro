plugins {
    id("tablepro.android-test")
    id("androidx.baselineprofile")
}

android {
    namespace = "app.tablepro.benchmark"
    targetProjectPath = ":app"
}

dependencies {
    implementation(libs.androidx.benchmark.macro)
    implementation(libs.androidx.test.junit)
    implementation(libs.androidx.test.runner)
    implementation(libs.androidx.test.uiautomator)
}
