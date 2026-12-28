// The Android app. The Rust core (crates/rainshadow-ffi) is built by scripts/build-rust.sh
// before every build (`buildRust` below):
//   -PrustAbis=arm64-v8a      only some ABIs (faster while developing; default: all three)
//   -PskipRust=true           use whatever is in src/main/jniLibs already (CI builds it first)
//   -PunsignedRelease=true    leave the release APK unsigned (CI signs it with the release key)
plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

val repoRoot = rootProject.file("../..")

fun git(vararg args: String): String? = runCatching {
    providers.exec {
        workingDir = repoRoot
        commandLine("git", *args)
        isIgnoreExitValue = true
    }.standardOutput.asText.get().trim().ifEmpty { null }
}.getOrNull()

// The repo's version (scripts/version.sh: MAJOR.MINOR from VERSION, PATCH = commits since it
// changed), the same X.Y.Z as the GitHub release and the other apps built from this commit.
// The version code is the commit count, so every build on main installs over the last.
val appVersion: String = runCatching {
    providers.exec {
        commandLine(File(repoRoot, "scripts/version.sh").absolutePath)
        isIgnoreExitValue = true
    }.standardOutput.asText.get().trim()
}.getOrNull()?.takeIf { Regex("""\d+\.\d+\.\d+""").matches(it) } ?: "0.0.0"
val appBuild: Int = git("rev-list", "--count", "HEAD")?.toIntOrNull() ?: 1

// The push relay this build talks to (SPEC §8.9), like the iOS app's RS_PUSH_RELAY_* build
// settings: the relay's base URL, the ID and X-Wing public key of the key caps are sealed
// to, and the relay's VAPID public key (what UnifiedPush distributors are told). From
// Gradle properties (-PrsPushRelayUrl=…) or the environment (CI: repository variables).
// Nothing here is secret. Unset: a build without notifications ("Not in this build").
fun pushVar(prop: String, env: String): String =
    (findProperty(prop) as String?)?.trim().takeUnless { it.isNullOrEmpty() } ?: System.getenv(env)?.trim().orEmpty()
val pushRelayUrl = pushVar("rsPushRelayUrl", "RS_PUSH_RELAY_URL")
val pushRelayKeyId = pushVar("rsPushRelayKeyId", "RS_PUSH_RELAY_KEY_ID").ifEmpty { "0" }
val pushRelayKey = pushVar("rsPushRelayKey", "RS_PUSH_RELAY_KEY")
val pushVapidKey = pushVar("rsPushVapidKey", "RS_PUSH_VAPID_KEY")

android {
    namespace = "com.eff3.rainshadow"
    compileSdk = 36

    defaultConfig {
        applicationId = "com.eff3.rainshadow"
        // Android 7.0. The floor is about security, not features: from API 24 a Keystore key
        // can be invalidated when someone enrols a new fingerprint (biometric unlock depends
        // on it), and storage is file-based encrypted. Keep scripts/build-rust.sh's API in sync.
        minSdk = 24
        targetSdk = 36
        versionCode = appBuild
        versionName = appVersion
        ndk {
            // Phones and tablets (arm64, older 32-bit arm), x86_64 for emulators and Chromebooks.
            abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64")
        }
        buildConfigField("String", "PUSH_RELAY_URL", "\"$pushRelayUrl\"")
        buildConfigField("int", "PUSH_RELAY_KEY_ID", pushRelayKeyId)
        buildConfigField("String", "PUSH_RELAY_KEY", "\"$pushRelayKey\"")
        buildConfigField("String", "PUSH_VAPID_KEY", "\"$pushVapidKey\"")
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            // Locally, the release build is signed with the debug key so it installs. CI builds
            // it unsigned and signs it with the release key itself; the key never reaches Gradle.
            if (findProperty("unsignedRelease") != "true") signingConfig = signingConfigs.getByName("debug")
        }
        debug {
            applicationIdSuffix = ".debug"
            versionNameSuffix = "-debug"
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    packaging {
        // The core is stripped by build-rust.sh already.
        jniLibs.keepDebugSymbols += "**/librainshadow_ffi.so"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
        // java.time on Android 7.x.
        isCoreLibraryDesugaringEnabled = true
    }

    lint {
        // The app's strings are inline (as in the iOS app), not resources.
        disable += listOf("SetTextI18n")
    }
}

kotlin {
    jvmToolchain(17)
}

val buildRust by tasks.registering(Exec::class) {
    description = "Builds crates/rainshadow-ffi for the app's ABIs (scripts/build-rust.sh)."
    val abis = (findProperty("rustAbis") as String?)?.split(",")?.map { it.trim() }?.filter { it.isNotEmpty() }.orEmpty()
    commandLine(listOf(rootProject.file("scripts/build-rust.sh").absolutePath) + abis)
    onlyIf { findProperty("skipRust") != "true" }
}
tasks.named("preBuild") { dependsOn(buildRust) }

dependencies {
    coreLibraryDesugaring("com.android.tools:desugar_jdk_libs:2.1.5")
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.kotlinx.serialization.json)
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.process)
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.foundation)
    implementation(libs.compose.material3)
    implementation(libs.compose.material.icons.extended)
    implementation(libs.androidx.biometric)
    implementation(libs.androidx.fragment)
    implementation(libs.androidx.camera.camera2)
    implementation(libs.androidx.camera.lifecycle)
    implementation(libs.androidx.camera.view)
    implementation(libs.zxing.core)
    implementation(libs.androidx.exifinterface)
    implementation(libs.unifiedpush.connector)
    testImplementation(libs.junit)
}
