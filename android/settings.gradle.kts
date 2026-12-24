pluginManagement {
    repositories {
        google()
        // Googles Spiegel von Maven Central; das Original sperrt Bauserver zeitweise aus (429).
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode = RepositoriesMode.FAIL_ON_PROJECT_REPOS
    repositories {
        google()
        // Googles Spiegel von Maven Central; das Original sperrt Bauserver zeitweise aus (429).
        maven("https://maven-central.storage-download.googleapis.com/maven2/")
        mavenCentral()
    }
}
rootProject.name = "Oxide"
include(":app")
