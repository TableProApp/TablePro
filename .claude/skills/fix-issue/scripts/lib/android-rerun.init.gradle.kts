// verify.sh passes this to Gradle, so that a verdict is about what ran now and not about an earlier run's output.

import org.gradle.api.tasks.testing.AbstractTestTask

allprojects {
    // Tests and lint would be skipped when their inputs look the same, and the core's sources are more than Gradle tracks.
    // Cargo then finds out by itself what is up to date.
    tasks.matching { task ->
        task is AbstractTestTask || task.name in listOf("ktlintCheck", "checkCoreBoundary") || task.name.startsWith("lint") ||
            task.name == "generateBindings" || Regex("build\\w*Core\\w*").matches(task.name)
    }.configureEach {
        outputs.upToDateWhen { false }
    }
    // A filter names a test of one module, and the others have none that match.
    tasks.withType<AbstractTestTask>().configureEach {
        filter.isFailOnNoMatchingTests = false
    }
}
