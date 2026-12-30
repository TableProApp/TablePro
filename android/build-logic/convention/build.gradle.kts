plugins {
    `kotlin-dsl`
}

dependencies {
    implementation(libs.asm.commons)
    implementation(libs.gradlePlugin.android)
    implementation(libs.gradlePlugin.baselineProfile)
    implementation(libs.gradlePlugin.compose)
    implementation(libs.gradlePlugin.hilt)
    implementation(libs.gradlePlugin.kotlin)
    implementation(libs.gradlePlugin.ksp)
    implementation(libs.gradlePlugin.serialization)
}
