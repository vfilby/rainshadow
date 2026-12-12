// The rainshadow palette (apps/rainshadow-desktop/src/app.css): lee night (dark, the
// default) and lee day (light). Alpenglow accent; mentions are the accent ("for you").
package com.eff3.rainshadow.ui

import android.app.Activity
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextFieldColors
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import com.eff3.rainshadow.R

@Immutable
data class Palette(
    val bg: Color, val chat: Color, val raised: Color, val sunk: Color, val sidebar: Color,
    val fg: Color, val dim: Color, val muted: Color, val faint: Color,
    val accent: Color, val accentFg: Color, val link: Color, val rain: Color, val sage: Color,
    val danger: Color, val border: Color, val dark: Boolean,
)

private fun c(hex: Long) = Color(0xFF000000 or hex)

val Night = Palette(
    bg = c(0x10131e), chat = c(0x141826), raised = c(0x1b2031), sunk = c(0x0b0d16), sidebar = c(0x0d0f19),
    fg = c(0xece6d3), dim = c(0xaaa597), muted = c(0x939089), faint = c(0x6f6e7a),
    accent = c(0xf4a988), accentFg = c(0x1c120d), link = c(0xa1cae8), rain = c(0xa2b0d8), sage = c(0x9ecba6),
    danger = c(0xf56b76), border = c(0x232839), dark = true,
)

val Day = Palette(
    bg = c(0xf3eee2), chat = c(0xfaf7f0), raised = c(0xfffdf8), sunk = c(0xefe9dc), sidebar = c(0xece5d4),
    fg = c(0x1b1d29), dim = c(0x5c5850), muted = c(0x67625a), faint = c(0x8a8478),
    accent = c(0xa8481e), accentFg = c(0xfffaf3), link = c(0x23588a), rain = c(0x4f5990), sage = c(0x376742),
    danger = c(0xb3222e), border = c(0xe0d8c5), dark = false,
)

/** Night sky of the mark: the lock and welcome screens. */
val SkyTop = c(0x232b4d)
val SkyBottom = c(0x0c1022)
val Moon = c(0xece6d3)

val LocalPalette = staticCompositionLocalOf { Night }

/** The palette in effect. */
val T: Palette @Composable get() = LocalPalette.current

private val nickDark = longArrayOf(0x78cdda, 0x98cd9f, 0xd5bb7d, 0xd8acdf, 0xf0a99f, 0xb8c687, 0x89c6ee, 0xa0bef5, 0xe9a7c3, 0x7ed0be, 0xe8b187, 0xbcb5f1)
private val nickLight = longArrayOf(0x006c7b, 0x33733f, 0x7c5f00, 0x7f4d87, 0x964940, 0x5e6b18, 0x116b98, 0x41629f, 0x8f4869, 0x006f5e, 0x8f521b, 0x63579b)

/** FNV-1a over the lowercased UTF-8 nick, mod 12: the same slot as the TUI, desktop and iOS. */
fun nickSlot(nick: String): Int {
    var h = 0x811c9dc5u
    for (b in nick.lowercase().toByteArray()) {
        h = h xor (b.toUInt() and 0xffu)
        h *= 0x01000193u
    }
    return (h % 12u).toInt()
}

@Composable
fun nickColor(nick: String): Color = c(if (T.dark) nickDark[nickSlot(nick)] else nickLight[nickSlot(nick)])

@Composable
fun RainshadowTheme(forceDark: Boolean = false, content: @Composable () -> Unit) {
    val p = if (forceDark || isSystemInDarkTheme()) Night else Day
    val scheme = if (p.dark) {
        darkColorScheme(
            primary = p.accent, onPrimary = p.accentFg, secondary = p.rain, background = p.bg, onBackground = p.fg,
            surface = p.bg, onSurface = p.fg, surfaceVariant = p.raised, onSurfaceVariant = p.dim,
            surfaceContainer = p.raised, surfaceContainerHigh = p.raised, surfaceContainerHighest = p.raised,
            surfaceContainerLow = p.sidebar, outline = p.border, outlineVariant = p.border, error = p.danger,
            secondaryContainer = p.accent.copy(alpha = 0.16f), onSecondaryContainer = p.fg,
        )
    } else {
        lightColorScheme(
            primary = p.accent, onPrimary = p.accentFg, secondary = p.rain, background = p.bg, onBackground = p.fg,
            surface = p.bg, onSurface = p.fg, surfaceVariant = p.raised, onSurfaceVariant = p.dim,
            surfaceContainer = p.raised, surfaceContainerHigh = p.raised, surfaceContainerHighest = p.raised,
            surfaceContainerLow = p.sidebar, outline = p.border, outlineVariant = p.border, error = p.danger,
            secondaryContainer = p.accent.copy(alpha = 0.16f), onSecondaryContainer = p.fg,
        )
    }
    // Status and navigation bar icons dark on the light theme, light on the dark one.
    val view = LocalView.current
    if (!view.isInEditMode) SideEffect {
        val window = (view.context as? Activity)?.window ?: return@SideEffect
        WindowCompat.getInsetsController(window, view).apply {
            isAppearanceLightStatusBars = !p.dark
            isAppearanceLightNavigationBars = !p.dark
        }
    }
    CompositionLocalProvider(LocalPalette provides p) {
        MaterialTheme(colorScheme = scheme, content = content)
    }
}

/** The project mark (assets/rainshadow.svg): moon, rain cloud and the range. */
@Composable
fun Mark(size: Dp = 120.dp, modifier: Modifier = Modifier) {
    Image(painterResource(R.drawable.mark), contentDescription = null, modifier = modifier.size(size))
}

/** The night-sky background of the lock and welcome screens. */
@Composable
fun Sky(modifier: Modifier = Modifier, content: @Composable BoxScope.() -> Unit = {}) {
    Box(modifier.fillMaxSize().background(Brush.verticalGradient(listOf(SkyTop, SkyBottom))), content = content)
}

/** Unread / mention badge. */
@Composable
fun Badge(count: Int, strong: Boolean = false) {
    Text(
        if (count > 99) "99+" else "$count",
        fontSize = 11.sp, fontWeight = FontWeight.SemiBold,
        color = if (strong) T.accentFg else T.dim,
        modifier = Modifier.background(if (strong) T.accent else T.raised, CircleShape).padding(horizontal = 7.dp, vertical = 2.dp),
    )
}

/** Alpenglow button with ink text (the desktop's `--accent` / `--accent-fg`). */
@Composable
fun PrimaryButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true, busy: Boolean = false) {
    Button(
        onClick = onClick, enabled = enabled && !busy,
        modifier = modifier.fillMaxWidth().heightIn(min = 48.dp),
        shape = CircleShape,
        colors = ButtonDefaults.buttonColors(
            containerColor = T.accent, contentColor = T.accentFg,
            disabledContainerColor = T.accent.copy(alpha = 0.4f), disabledContentColor = T.accentFg.copy(alpha = 0.8f),
        ),
    ) {
        if (busy) CircularProgressIndicator(Modifier.size(20.dp), color = T.accentFg, strokeWidth = 2.dp)
        else Text(text, fontWeight = FontWeight.SemiBold)
    }
}

/** Text fields on the night-sky screens. */
@Composable
fun skyFieldColors(): TextFieldColors = OutlinedTextFieldDefaults.colors(
    focusedTextColor = Moon, unfocusedTextColor = Moon, cursorColor = Night.accent,
    focusedBorderColor = Night.accent, unfocusedBorderColor = Moon.copy(alpha = 0.25f),
    focusedContainerColor = Color.White.copy(alpha = 0.08f), unfocusedContainerColor = Color.White.copy(alpha = 0.08f),
    focusedLabelColor = Moon.copy(alpha = 0.7f), unfocusedLabelColor = Moon.copy(alpha = 0.5f),
    focusedPlaceholderColor = Moon.copy(alpha = 0.45f), unfocusedPlaceholderColor = Moon.copy(alpha = 0.45f),
)

val FieldShape = RoundedCornerShape(12.dp)

/** Centers content and caps its width on tablets. */
@Composable
fun Readable(maxWidth: Dp = 560.dp, content: @Composable BoxScope.() -> Unit) {
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.TopCenter) {
        Box(Modifier.widthIn(max = maxWidth).fillMaxWidth(), content = content)
    }
}
