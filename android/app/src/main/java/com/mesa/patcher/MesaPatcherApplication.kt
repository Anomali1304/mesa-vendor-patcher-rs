package com.mesa.patcher

import android.app.Application
import java.io.File

/**
 * Driver packages are session data, not permanent app data.
 * Clear any package left by a previous process before the UI starts.
 */
class MesaPatcherApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        File(cacheDir, "imported-mesa-patch").deleteRecursively()
    }
}
