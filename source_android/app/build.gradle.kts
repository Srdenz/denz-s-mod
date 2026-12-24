plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "com.realcam.fh6"
    compileSdk = 34

    defaultConfig {
        applicationId = "com.realcam.fh6"
        minSdk = 24
        targetSdk = 34
        versionCode = 63
        versionName = "10.25"
    }

    signingConfigs {
        create("release") {
            storeFile = file("../denz_mod_release.jks")
            storePassword = "denzmod2026"
            keyAlias = "denzmod"
            keyPassword = "denzmod2026"
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName("release")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("com.google.ar:core:1.45.0")
    implementation("com.google.zxing:core:3.5.3")
    implementation("androidx.camera:camera-camera2:1.4.1")
    implementation("androidx.camera:camera-lifecycle:1.4.1")
    implementation("androidx.camera:camera-view:1.4.1")
}
