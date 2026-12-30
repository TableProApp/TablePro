// Maven Central limits how much one address downloads, and GitHub's runners share theirs. Google's copy is asked first.
// gradle/verification-metadata.xml checks what either one sends.
val mirror = "https://maven-central.storage-download.googleapis.com/maven2/"

fun RepositoryHandler.askMirrorFirst() {
    val central = indexOfFirst { it.name == ArtifactRepositoryContainer.DEFAULT_MAVEN_CENTRAL_REPO_NAME }
    if (central == -1) return
    val copy = maven(mirror) { name = "MavenCentralMirror" }
    remove(copy)
    add(central, copy)
}

settingsEvaluated {
    pluginManagement.repositories {
        askMirrorFirst()
        // A build that names none gets the plugin portal, which sends most requests on to Maven Central.
        if (isEmpty()) {
            maven(mirror)
            gradlePluginPortal()
        }
    }
    @Suppress("UnstableApiUsage")
    dependencyResolutionManagement.repositories.askMirrorFirst()
}

// Robolectric downloads the Android it runs on by itself.
allprojects {
    tasks.withType<Test>().configureEach { systemProperty("robolectric.dependency.repo.url", mirror) }
}
