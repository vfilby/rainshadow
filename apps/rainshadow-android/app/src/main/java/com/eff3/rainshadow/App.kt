package com.eff3.rainshadow

import android.app.Application
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import com.eff3.rainshadow.core.AppModel
import com.eff3.rainshadow.core.Platform

class App : Application() {
    override fun onCreate() {
        super.onCreate()
        Platform.init(this)
        AppModel.boot()
        // The whole app leaving the foreground (home, another app, screen off) locks it; a
        // rotation or a dialog doesn't. ProcessLifecycleOwner waits out activity restarts.
        ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) = AppModel.onForeground()
            override fun onStop(owner: LifecycleOwner) = AppModel.onBackground()
        })
    }
}
