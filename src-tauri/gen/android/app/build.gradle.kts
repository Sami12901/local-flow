import java.util.Properties
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("rust")
}

val tauriProperties = Properties().apply {
    val propFile = file("tauri.properties")
    if (propFile.exists()) {
        propFile.inputStream().use { load(it) }
    }
}

// ---------------------------------------------------------------------------
// Signing.
//
// `cargo tauri android build --apk` produces an *unsigned* release APK, which
// Android refuses to install ("App not installed" / parse error). That is why
// the published APK could be downloaded but never installed.
//
// A real release keystore is used when one is supplied (gradle.properties,
// LOCAL_FLOW_KEYSTORE* env vars, or the standard ~/.android location).
// Otherwise the well-known debug keystore is used so the artifact is always
// installable for testers. Never commit a keystore.
// ---------------------------------------------------------------------------
val defaultReleaseKeystore = file("${System.getProperty("user.home")}/.android/localflow-release.keystore")
val explicitKeystorePath = (project.findProperty("localFlowKeystore")
    ?: System.getenv("LOCAL_FLOW_KEYSTORE")
    ?: System.getenv("KEYSTORE_PATH")) as String?
val useCustomReleaseDefault = explicitKeystorePath == null && defaultReleaseKeystore.exists()

val keystorePath = explicitKeystorePath
    ?: if (useCustomReleaseDefault) defaultReleaseKeystore.absolutePath else "${System.getProperty("user.home")}/.android/debug.keystore"
val keystoreFile = file(keystorePath)

val keystorePassword = (project.findProperty("localFlowKeystorePassword")
    ?: System.getenv("LOCAL_FLOW_KEYSTORE_PASSWORD")
    ?: System.getenv("KEYSTORE_PASSWORD")
    ?: if (useCustomReleaseDefault) "localflow_open_source" else "android") as String
val keystoreAlias = (project.findProperty("localFlowKeyAlias")
    ?: System.getenv("LOCAL_FLOW_KEY_ALIAS")
    ?: System.getenv("KEY_ALIAS")
    ?: if (useCustomReleaseDefault) "localflow" else "androiddebugkey") as String
val keystoreKeyPassword = (project.findProperty("localFlowKeyPassword")
    ?: System.getenv("LOCAL_FLOW_KEY_PASSWORD")
    ?: System.getenv("KEY_PASSWORD")
    ?: keystorePassword) as String

android {
    compileSdk = 36
    namespace = "com.localflow.app"
    defaultConfig {
        manifestPlaceholders["usesCleartextTraffic"] = "false"
        applicationId = "com.localflow.app"
        minSdk = 24
        targetSdk = 35
        versionCode = tauriProperties.getProperty("tauri.android.versionCode", "1").toInt()
        versionName = tauriProperties.getProperty("tauri.android.versionName", "1.0")
        ndk {
            // The app ships Rust code for these ABIs only.
            abiFilters += listOf("arm64-v8a", "armeabi-v7a")
        }
        externalNativeBuild {
            cmake {
                arguments += listOf("-DANDROID_STL=c++_static")
            }
        }
    }

    externalNativeBuild {
        cmake {
            path = file("src/main/cpp/CMakeLists.txt")
        }
    }

    signingConfigs {
        create("localFlow") {
            if (keystoreFile.exists()) {
                storeFile = keystoreFile
                storePassword = keystorePassword
                keyAlias = keystoreAlias
                keyPassword = keystoreKeyPassword
                enableV1Signing = true
                enableV2Signing = true
                enableV3Signing = true
            }
        }
    }

    buildTypes {
        getByName("debug") {
            manifestPlaceholders["usesCleartextTraffic"] = "true"
            isDebuggable = true
            isJniDebuggable = true
            isMinifyEnabled = false
            packaging {
                jniLibs.keepDebugSymbols.add("*/arm64-v8a/*.so")
                jniLibs.keepDebugSymbols.add("*/armeabi-v7a/*.so")
                jniLibs.keepDebugSymbols.add("*/x86/*.so")
                jniLibs.keepDebugSymbols.add("*/x86_64/*.so")
            }
        }
        getByName("release") {
            // Never ship an unsigned APK again.
            if (keystoreFile.exists()) {
                signingConfig = signingConfigs.getByName("localFlow")
            }
            isMinifyEnabled = false
            isShrinkResources = false
            proguardFiles(
                *fileTree(".") {
                    include("**/*.pro")
                    exclude("build/**")
                }.files.toTypedArray()
            )
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }
    buildFeatures {
        buildConfig = true
    }
    packaging {
        jniLibs {
            useLegacyPackaging = true
        }
        resources {
            excludes += setOf("META-INF/*.kotlin_module")
        }
    }
    splits {
        abi {
            isEnable = false
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_1_8
    }
}

rust {
    rootDirRel = "../../../"
}

dependencies {
    implementation("androidx.webkit:webkit:1.14.0")
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.activity:activity-ktx:1.10.1")
    implementation("com.google.android.material:material:1.12.0")
    implementation("androidx.lifecycle:lifecycle-process:2.10.0")
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test.ext:junit:1.1.4")
    androidTestImplementation("androidx.test.espresso:espresso-core:3.5.0")
}

apply(from = file("tauri.build.gradle.kts"))
