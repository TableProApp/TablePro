import app.tablepro.buildlogic.configureAndroid

plugins {
    id("com.android.application")
}

android {
    configureAndroid(this)
}

kotlin {
    compilerOptions {
        allWarningsAsErrors = true
    }
}
