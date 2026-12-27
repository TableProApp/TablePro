import app.tablepro.buildlogic.configureAndroid

plugins {
    id("com.android.library")
}

android {
    configureAndroid(this)
}

kotlin {
    explicitApi()
    compilerOptions {
        allWarningsAsErrors = true
    }
}
