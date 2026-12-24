package dev.oxide.browser

import android.app.Application

class OxideApp : Application() {
    override fun onCreate() {
        super.onCreate()
        CrashLog.install(this)
        Native.start(this)
        setupServiceWorkers()
    }
}
