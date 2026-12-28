import app.tablepro.buildlogic.configureAndroid

plugins {
    id("com.android.test")
}

android {
    configureAndroid(this)
}

kotlin {
    compilerOptions {
        allWarningsAsErrors = true
    }
}
