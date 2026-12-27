import app.tablepro.buildlogic.library

val ktlintTool = configurations.dependencyScope("ktlint")
val ktlintClasspath = configurations.resolvable("ktlintClasspath") {
    extendsFrom(ktlintTool.get())
    // This project has no JVM plugin to say which of a library's variants run on a computer.
    attributes {
        attribute(Usage.USAGE_ATTRIBUTE, objects.named(Usage.JAVA_RUNTIME))
        attribute(Category.CATEGORY_ATTRIBUTE, objects.named(Category.LIBRARY))
        attribute(Bundling.BUNDLING_ATTRIBUTE, objects.named(Bundling.EXTERNAL))
        attribute(
            TargetJvmEnvironment.TARGET_JVM_ENVIRONMENT_ATTRIBUTE,
            objects.named(TargetJvmEnvironment.STANDARD_JVM),
        )
    }
}

dependencies {
    add(ktlintTool.name, library("ktlint-cli"))
    add(ktlintTool.name, library("compose-rules"))
}

val written = fileTree(layout.projectDirectory) {
    include("**/*.kt", "**/*.kts")
    exclude("**/build/**", "**/.gradle/**")
}

fun JavaExec.ktlint(vararg options: String) {
    group = "verification"
    mainClass = "io.github.ktlint.core.Main"
    classpath = files(ktlintClasspath)
    inputs.files(written).withPathSensitivity(PathSensitivity.RELATIVE)
    args(*options, "**/*.kt", "**/*.kts", "!**/build/**")
}

tasks.register<JavaExec>("ktlintCheck") {
    description = "Checks the style of every Kotlin file, the build's own included."
    ktlint()
    val report = layout.buildDirectory.file("reports/ktlint.txt")
    outputs.file(report)
    args("--reporter=plain", "--reporter=plain,output=${report.get().asFile.path}")
}

tasks.register<JavaExec>("ktlintFormat") {
    description = "Rewrites every Kotlin file in the project's style."
    ktlint("--format")
}
