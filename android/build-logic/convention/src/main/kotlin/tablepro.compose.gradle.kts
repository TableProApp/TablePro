import app.tablepro.buildlogic.library

plugins {
    id("org.jetbrains.kotlin.plugin.compose")
}

dependencies {
    listOf("implementation", "testImplementation", "androidTestImplementation").forEach {
        add(it, platform(library("androidx-compose-bom")))
    }
}
