package dev.oxide.browser

import android.app.Application

class OxideApp : Application() {
    override fun onCreate() {
        super.onCreate()
        Native.start(this)
        setupServiceWorkers()
    }
}
