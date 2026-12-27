import app.tablepro.buildlogic.CheckCoreBoundaryTask
import com.android.build.api.artifact.ScopedArtifact
import com.android.build.api.variant.AndroidComponentsExtension
import com.android.build.api.variant.ScopedArtifacts

// Generated objects never leave :interop.
pluginManager.withPlugin("com.android.base") {
    extensions.configure(AndroidComponentsExtension::class.java) {
        onVariants(selector().withBuildType("debug")) { variant ->
            val checkBoundary = tasks.register<CheckCoreBoundaryTask>("checkCoreBoundary") {
                group = "verification"
                description = "Checks that no generated core object is used outside :interop."
                generatedClasses.from(
                    variant.compileConfiguration.incoming
                        .artifactView {
                            componentFilter { it is ProjectComponentIdentifier && it.projectPath == ":ffi" }
                            attributes {
                                attribute(ArtifactTypeDefinition.ARTIFACT_TYPE_ATTRIBUTE, "android-classes-jar")
                            }
                        }.files,
                )
                report = layout.buildDirectory.file("reports/core-boundary.txt")
            }
            variant.artifacts.forScope(ScopedArtifacts.Scope.PROJECT).use(checkBoundary).toGet(
                ScopedArtifact.CLASSES,
                CheckCoreBoundaryTask::classJars,
                CheckCoreBoundaryTask::classFolders,
            )
            tasks.named("check") { dependsOn(checkBoundary) }
        }
    }
}
