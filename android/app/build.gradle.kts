import com.android.build.api.variant.HostTestBuilder
import java.security.MessageDigest

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

// Release numbers come from the same manifest as the desktop builds.
val appVersion = rootProject.file("../Cargo.toml").readLines()
    .single { it.startsWith("version = ") }.substringAfter('"').substringBefore('"')
val (major, minor, patch) = appVersion.split('.').map(String::toInt)
require(major in 0..2099 && minor in 0..999 && patch in 0..999)

android {
    sourceSets.getByName("main").assets.directories.add(rootProject.file("../locales").path)
    namespace = "io.github.bluekvm"
    compileSdk = 37
    ndkVersion = "29.0.14206865"

    defaultConfig {
        applicationId = "io.github.bluekvm"
        minSdk = 28 // BluetoothHidDevice requires Android 9.
        targetSdk = 36
        versionCode = major * 1_000_000 + minor * 1_000 + patch
        versionName = appVersion
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
        externalNativeBuild { cmake { arguments += listOf("-DANDROID_STL=c++_static") } }
    }

    // Dedicated test builds only. Normal builds disable intent scripts and frame capture.
    buildTypes {
        val testInput = providers.gradleProperty("testInput").orNull == "true"
        val saveFrames = providers.gradleProperty("saveFrames").orNull == "true"
        debug {
            buildConfigField("boolean", "TEST_INPUT", testInput.toString())
            buildConfigField("boolean", "SAVE_FRAMES", saveFrames.toString())
        }
        release {
            // Keep the published app independent of existing local debug installations.
            applicationIdSuffix = ".app"
            buildConfigField("boolean", "TEST_INPUT", "false")
            buildConfigField("boolean", "SAVE_FRAMES", "false")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    // Use -PnoNative to run Kotlin tests without the NDK and video libraries.
    if (!project.hasProperty("noNative")) {
        externalNativeBuild {
            cmake {
                path = file("src/main/cpp/CMakeLists.txt")
                version = "3.31.6"
            }
        }
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
        unitTests.isIncludeAndroidResources = true
    }
}

// Listing Compose Preview tasks requires unit test resources for both debug and release.
androidComponents {
    beforeVariants(selector().withBuildType("release")) {
        it.hostTests[HostTestBuilder.UNIT_TEST_TYPE]?.enable = true
    }
}

dependencies {
    val bom = platform("androidx.compose:compose-bom:2026.09.00")
    implementation(bom)
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    testImplementation("junit:junit:4.13.2")
}

// Download native source archives into app/.deps once and verify the pinned SHA-256 digests.
val nativeDeps = listOf(
    Triple(
        "libusb-1.0.30",
        "https://github.com/libusb/libusb/releases/download/v1.0.30/libusb-1.0.30.tar.bz2",
        "fea36f34f9156400209595e300840767ab1a385ede1dc7ee893015aea9c6dbaf",
    ),
    Triple(
        "libuvc-0.0.9",
        "https://github.com/libuvc/libuvc/archive/refs/tags/v0.0.9.tar.gz",
        "825775b21b8558ac2afcbc2561ab1e5081898c9b0296673fcaa7cabb6e94078e",
    ),
    Triple(
        "libjpeg-turbo-3.2.1",
        "https://github.com/libjpeg-turbo/libjpeg-turbo/releases/download/3.2.1/libjpeg-turbo-3.2.1.tar.gz",
        "c27ad72a68da151177929aa969ae773a2da5ac2af9ce946079314fdac8cece7f",
    ),
)

val fetchNativeDeps = tasks.register("fetchNativeDeps") {
    val dir = layout.projectDirectory.dir(".deps").asFile
    outputs.upToDateWhen { nativeDeps.all { File(dir, it.first).isDirectory } }
    doLast {
        dir.mkdirs()
        for ((name, url, sha) in nativeDeps) {
            if (File(dir, name).isDirectory) continue
            val archive = File(dir, url.substringAfterLast('/').let { if (it.startsWith("v")) "$name.tar.gz" else it })
            if (!archive.exists()) {
                logger.lifecycle("Downloading $url")
                uri(url).toURL().openStream().use { input -> archive.outputStream().use { input.copyTo(it) } }
            }
            val digest = MessageDigest.getInstance("SHA-256").digest(archive.readBytes()).joinToString("") { "%02x".format(it) }
            check(digest == sha) { "$archive: SHA-256 $digest, expected $sha" }
            val tree = if (archive.name.endsWith(".bz2")) tarTree(resources.bzip2(archive)) else tarTree(resources.gzip(archive))
            copy {
                from(tree)
                into(dir)
            }
        }
    }
}

if (!project.hasProperty("noNative")) {
    tasks.named("preBuild") { dependsOn(fetchNativeDeps) }
}
tasks.matching { it.name.startsWith("configureCMake") || it.name.startsWith("buildCMake") }
    .configureEach { dependsOn(fetchNativeDeps) }
