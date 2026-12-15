package com.eff3.rainshadow

import android.os.Bundle
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.platform.InterceptPlatformTextInput
import androidx.compose.ui.platform.PlatformTextInputMethodRequest
import androidx.fragment.app.FragmentActivity
import com.eff3.rainshadow.core.AppModel
import com.eff3.rainshadow.ui.Root

/**
 * The one activity. A FragmentActivity because BiometricPrompt needs one. No intent filter
 * but the launcher: rainshadow:// links can't be pushed in from other apps.
 */
class MainActivity : FragmentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT),
        )
        super.onCreate(savedInstanceState)
        applySecureFlag(AppModel.blockScreenshots)
        setContent {
            LaunchedEffect(AppModel.blockScreenshots) { applySecureFlag(AppModel.blockScreenshots) }
            NoLearningKeyboard { Root(this) }
        }
    }

    /**
     * FLAG_SECURE (off unless turned on in Settings): no screenshots or screen recordings of
     * rainshadow, and the app switcher shows a blank card instead of messages. Off by default
     * because it keeps people from screenshotting an error to ask for help, while anyone with
     * a second camera gets around it.
     */
    private fun applySecureFlag(on: Boolean) {
        if (on) window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        else window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
    }
}

/**
 * Every text field asks the keyboard not to learn from what's typed (incognito mode in
 * Gboard and most others). Android can't refuse third-party keyboards the way iOS does;
 * this is what an app can do. Passcode fields are password fields on top of it.
 */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
private fun NoLearningKeyboard(content: @Composable () -> Unit) {
    InterceptPlatformTextInput(
        interceptor = { request, next ->
            next.startInputMethod(object : PlatformTextInputMethodRequest {
                override fun createInputConnection(outAttributes: EditorInfo): InputConnection {
                    val ic = request.createInputConnection(outAttributes)
                    outAttributes.imeOptions = outAttributes.imeOptions or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
                    return ic
                }
            })
        },
        content = content,
    )
}
