package com.eff3.rainshadow.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Fingerprint
import androidx.compose.material.icons.outlined.Inbox
import androidx.compose.material.icons.outlined.Key
import androidx.compose.material.icons.outlined.Shield
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.currentStateAsState
import com.eff3.rainshadow.core.AppModel
import com.eff3.rainshadow.core.Core
import com.eff3.rainshadow.core.CoreError
import kotlinx.coroutines.launch

/** Routes on the core's phase (setup / locked / running / error). */
@Composable
fun Root(activity: FragmentActivity) {
    val phase = AppModel.phase
    RainshadowTheme(forceDark = phase != "running") {
        when (phase) {
            null -> Sky()
            "setup" -> SetupScreen(activity)
            "locked" -> if (AppModel.encrypted) LockScreen(activity) else OpenPlainScreen()
            "running" -> {
                HomeScreen(activity)
                BiometricOfferDialog(activity)
            }
            else -> StartupErrorScreen()
        }
    }
}

/** A data dir without a passcode and the core not running (a fresh process, or after "Lock
 *  now"): open it straight away; nothing to ask. */
@Composable
private fun OpenPlainScreen() {
    LaunchedEffect(AppModel.lockGen) { if (!AppModel.busy) AppModel.openPlain() }
    Sky {
        Column(
            Modifier.fillMaxSize().safeDrawingPadding().padding(32.dp),
            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center,
        ) {
            Mark(96.dp)
            AppModel.authError?.let {
                Spacer(Modifier.height(16.dp))
                Text(it, color = Moon.copy(alpha = 0.8f), textAlign = TextAlign.Center)
                Spacer(Modifier.height(16.dp))
                Box(Modifier.widthIn(max = 360.dp)) {
                    PrimaryButton("Try again", onClick = { AppModel.openPlain() }, busy = AppModel.busy)
                }
            }
        }
    }
}

/** Once, after a passcode unlock on a device that can do it: switch to biometrics. */
@Composable
private fun BiometricOfferDialog(activity: FragmentActivity) {
    if (!AppModel.biometricOffer) return
    val scope = rememberCoroutineScope()
    AlertDialog(
        onDismissRequest = { AppModel.markBiometricAsked() },
        title = { Text("Unlock with your fingerprint or face?") },
        text = { Text("Skip typing the passcode when you come back to rainshadow. The passcode keeps working, and Settings has the switch.") },
        confirmButton = {
            TextButton(onClick = {
                AppModel.markBiometricAsked()
                scope.launch {
                    try {
                        AppModel.setBiometric(true, activity)
                    } catch (e: CoreError) {
                        if (e.kind != "cancelled") AppModel.toast = e.message
                    } catch (e: Exception) {
                        AppModel.toast = e.message
                    }
                }
            }) { Text("Turn on") }
        },
        dismissButton = { TextButton(onClick = { AppModel.markBiometricAsked() }) { Text("Not now") } },
    )
}

@Composable
private fun StartupErrorScreen() {
    val scope = rememberCoroutineScope()
    Sky {
        Column(
            Modifier.fillMaxSize().safeDrawingPadding().padding(32.dp),
            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center,
        ) {
            Mark(96.dp)
            Spacer(Modifier.height(16.dp))
            Text("rainshadow couldn't start", color = Moon, fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
            Spacer(Modifier.height(8.dp))
            Text(AppModel.info?.startupError ?: "", color = Moon.copy(alpha = 0.8f), textAlign = TextAlign.Center)
            Spacer(Modifier.height(16.dp))
            Box(Modifier.widthIn(max = 360.dp)) {
                PrimaryButton("Try again", onClick = {
                    scope.launch {
                        runCatching { Core.run("retry_startup") }
                        AppModel.refreshInfo()
                    }
                })
            }
        }
    }
}

@Composable
private fun PasscodeField(
    value: String, onChange: (String) -> Unit, label: String, tag: String,
    modifier: Modifier = Modifier, imeAction: ImeAction = ImeAction.Next, onDone: () -> Unit = {},
) {
    OutlinedTextField(
        value = value, onValueChange = onChange, label = { Text(label) }, singleLine = true,
        visualTransformation = PasswordVisualTransformation(),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false, imeAction = imeAction),
        keyboardActions = KeyboardActions(onDone = { onDone() }, onGo = { onDone() }),
        colors = skyFieldColors(), shape = FieldShape,
        modifier = modifier.fillMaxWidth().testTag(tag),
    )
}

/**
 * The data dir is encrypted and the core isn't running: nothing is readable until the
 * passcode or a biometric unlocks it (SPEC §9.1).
 */
@Composable
private fun LockScreen(activity: FragmentActivity) {
    var passcode by remember { mutableStateOf("") }
    val focus = remember { FocusRequester() }
    val unlock = {
        if (passcode.isNotEmpty() && !AppModel.busy) {
            val p = passcode
            passcode = ""
            AppModel.unlock(p)
        }
    }
    // Offer the biometric prompt once per lock, as soon as the app is in front (the lock
    // usually happens in the background, where the prompt can't show).
    val resumed = activity.lifecycle.currentStateAsState().value.isAtLeast(Lifecycle.State.RESUMED)
    var offeredFor by rememberSaveable { mutableIntStateOf(-1) }
    LaunchedEffect(AppModel.lockGen, resumed) {
        if (!resumed) return@LaunchedEffect
        if (AppModel.biometricReady && offeredFor != AppModel.lockGen) {
            offeredFor = AppModel.lockGen
            AppModel.unlockBiometric(activity)
        } else if (!AppModel.biometricReady) {
            runCatching { focus.requestFocus() }
        }
    }
    Sky {
        Column(
            Modifier.fillMaxSize().safeDrawingPadding().imePadding().verticalScroll(rememberScrollState()).padding(28.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Spacer(Modifier.height(48.dp))
            Mark(112.dp)
            Spacer(Modifier.height(18.dp))
            Text("rainshadow", color = Moon, fontSize = 34.sp, fontWeight = FontWeight.SemiBold)
            Text("Locked", color = Moon.copy(alpha = 0.7f))
            Spacer(Modifier.height(24.dp))
            Column(Modifier.widthIn(max = 360.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                PasscodeField(passcode, { passcode = it }, "Passcode", "passcode", Modifier.focusRequester(focus), ImeAction.Go, unlock)
                AppModel.authError?.let { Text(it, color = Night.danger, fontSize = 13.sp) }
                PrimaryButton("Unlock", onClick = unlock, enabled = passcode.isNotEmpty(), busy = AppModel.busy)
                if (AppModel.biometricReady) {
                    OutlinedButton(
                        onClick = { AppModel.unlockBiometric(activity) }, enabled = !AppModel.busy,
                        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp), shape = CircleShape,
                    ) {
                        Icon(Icons.Filled.Fingerprint, null, tint = Moon)
                        Spacer(Modifier.width(8.dp))
                        Text("Unlock with biometrics", color = Moon)
                    }
                }
            }
            Spacer(Modifier.height(40.dp))
            Text(
                "Messages and keys on this device are encrypted. A forgotten passcode can't be recovered.",
                color = Moon.copy(alpha = 0.55f), fontSize = 12.sp, textAlign = TextAlign.Center,
            )
        }
    }
}

/** First run: choose the passcode that encrypts everything, before anything is written. */
@Composable
private fun SetupScreen(activity: FragmentActivity) {
    var step by rememberSaveable { mutableIntStateOf(0) }
    var passcode by remember { mutableStateOf("") }
    var confirm by remember { mutableStateOf("") }
    var biometric by remember { mutableStateOf(true) }
    val minLen = AppModel.info?.minPasscodeLen ?: 8
    val problem = when {
        passcode.length < minLen -> "At least $minLen characters."
        confirm != passcode -> "The two don't match yet."
        else -> null
    }
    val scope = rememberCoroutineScope()
    Sky {
        Column(
            Modifier.fillMaxSize().safeDrawingPadding().imePadding().verticalScroll(rememberScrollState()).padding(28.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Spacer(Modifier.height(32.dp))
            Mark(120.dp)
            Spacer(Modifier.height(18.dp))
            Text("rainshadow", color = Moon, fontSize = 34.sp, fontWeight = FontWeight.SemiBold)
            Text("Gather where the storm doesn't reach.", color = Moon.copy(alpha = 0.75f), fontStyle = FontStyle.Italic)
            Spacer(Modifier.height(24.dp))
            Column(Modifier.widthIn(max = 460.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                if (step == 0) {
                    Point(Icons.Outlined.Shield, "End-to-end encrypted", "Messages are sealed with MLS and a post-quantum key exchange before they leave this device.")
                    Point(Icons.Outlined.Inbox, "A server that knows nothing", "The relay stores sealed blobs under rotating, random-looking addresses. No accounts, no names.")
                    Point(Icons.Outlined.Key, "Keys stay here", "Your identity and history never leave this device. A passcode you choose now encrypts them, or you can go without one.")
                    Spacer(Modifier.height(4.dp))
                    PrimaryButton("Get started", onClick = { step = 1 }, modifier = Modifier.testTag("get-started"))
                } else {
                    Text("Choose a passcode", color = Moon, fontWeight = FontWeight.SemiBold, fontSize = 17.sp)
                    Text(
                        "It encrypts your keys and messages on this device. There is no way to recover it: if you forget it, everything here is gone.",
                        color = Moon.copy(alpha = 0.72f), fontSize = 13.sp,
                    )
                    PasscodeField(passcode, { passcode = it }, "Passcode ($minLen+ characters)", "new-passcode")
                    PasscodeField(confirm, { confirm = it }, "Same again", "confirm-passcode", imeAction = ImeAction.Done)
                    if (AppModel.biometricOffered) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text("Unlock with fingerprint or face", color = Moon, modifier = Modifier.weight(1f))
                            androidx.compose.material3.Switch(checked = biometric, onCheckedChange = { biometric = it })
                        }
                    }
                    if (problem != null && passcode.isNotEmpty()) Text(problem, color = Moon.copy(alpha = 0.6f), fontSize = 13.sp)
                    AppModel.authError?.let { Text(it, color = Night.danger, fontSize = 13.sp) }
                    PrimaryButton(
                        "Encrypt and continue", enabled = problem == null, busy = AppModel.busy,
                        modifier = Modifier.testTag("encrypt"),
                        onClick = {
                            val p = passcode
                            val withBiometric = biometric && AppModel.biometricOffered
                            // Switched off on purpose: don't offer again after the next unlock.
                            if (!biometric && AppModel.biometricOffered) AppModel.markBiometricAsked()
                            scope.launch {
                                AppModel.setup(p).join()
                                passcode = ""
                                confirm = ""
                                // Failing here (no fingerprint enrolled, prompt cancelled) isn't
                                // fatal: the passcode works, and the offer comes back once after
                                // the next passcode unlock; Settings has the switch too.
                                if (withBiometric && AppModel.phase == "running") {
                                    runCatching { AppModel.setBiometric(true, activity) }
                                }
                            }
                        },
                    )
                    Spacer(Modifier.height(6.dp))
                    Text(
                        "Or skip the passcode. Your messages and keys are then protected by your phone's screen lock only, and the app stays open when you leave it. You can set a passcode later in Settings.",
                        color = Moon.copy(alpha = 0.6f), fontSize = 12.sp,
                    )
                    OutlinedButton(
                        onClick = {
                            passcode = ""
                            confirm = ""
                            AppModel.openPlain()
                        },
                        enabled = !AppModel.busy,
                        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag("no-passcode"), shape = CircleShape,
                    ) {
                        Text("Continue without a passcode", color = Moon)
                    }
                }
            }
        }
    }
}

@Composable
private fun Point(icon: ImageVector, title: String, text: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
        Icon(icon, null, tint = Night.accent, modifier = Modifier.size(28.dp))
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(title, color = Moon, fontWeight = FontWeight.SemiBold)
            Text(text, color = Moon.copy(alpha = 0.72f), fontSize = 14.sp)
        }
    }
}

/** A notice that slides up from the bottom and goes after a few seconds. */
@Composable
fun Toast(modifier: Modifier = Modifier) {
    val t = AppModel.toast
    LaunchedEffect(t) {
        if (t != null) {
            kotlinx.coroutines.delay(6000)
            if (AppModel.toast == t) AppModel.toast = null
        }
    }
    AnimatedVisibility(t != null, modifier = modifier) {
        androidx.compose.material3.Surface(
            color = T.raised, shape = androidx.compose.foundation.shape.RoundedCornerShape(12.dp), shadowElevation = 8.dp,
            modifier = Modifier.padding(16.dp).widthIn(max = 560.dp).fillMaxWidth(),
            onClick = { AppModel.toast = null },
        ) {
            Text(t ?: "", color = T.fg, fontSize = 14.sp, modifier = Modifier.padding(14.dp))
        }
    }
}

val Transparent = Color.Transparent
