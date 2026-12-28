import app.tablepro.buildlogic.HostCoreArguments
import app.tablepro.buildlogic.library

// JVM tests that call the real core, built for this computer. JNA finds it through `jna.library.path`.

val hostCoreScope = configurations.dependencyScope("hostCore")
val hostCoreFiles = configurations.resolvable("hostCoreFiles") {
    extendsFrom(hostCoreScope.get())
}

dependencies {
    add(hostCoreScope.name, project(mapOf("path" to ":ffi", "configuration" to "hostCore")))
    // The archive an app links has JNA's phone libraries only.
    add("testImplementation", library("jna"))
}

tasks.withType<Test>().configureEach {
    // Robolectric's Android asks the JDK for its cleaner, which the bindings use to free an object nobody closed.
    jvmArgs("--add-exports=java.base/jdk.internal.ref=ALL-UNNAMED")
    jvmArgumentProviders.add(objects.newInstance<HostCoreArguments>().apply { library.from(hostCoreFiles) })
}
