import app.tablepro.buildlogic.catalog
import app.tablepro.buildlogic.library

plugins {
    id("com.google.devtools.ksp")
    id("com.google.dagger.hilt.android")
}

dependencies {
    add("implementation", library("hilt-android"))
    add("ksp", library("hilt-compiler"))

    // Hilt reads Kotlin's class files, and its own reader (2.3.21 in Hilt 2.61) refuses those of a newer compiler.
    val kotlinVersion = catalog.findVersion("kotlin").get().requiredVersion
    components.withModule("com.google.dagger:dagger-compiler") {
        allVariants {
            withDependencies {
                filter { it.name == "kotlin-metadata-jvm" }.forEach { it.version { require(kotlinVersion) } }
            }
        }
    }
}
