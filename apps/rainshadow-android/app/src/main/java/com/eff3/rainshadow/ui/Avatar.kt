// Members' pictures (SPEC §8.14): a round avatar, the default orca on a disc tinted per
// member (core/Avatars.kt, shared with desktop and iOS), and picking my own.
package com.eff3.rainshadow.ui

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.exifinterface.media.ExifInterface
import com.eff3.rainshadow.R
import com.eff3.rainshadow.core.AVATAR_TINTS
import com.eff3.rainshadow.core.AppModel
import com.eff3.rainshadow.core.AvatarCache
import com.eff3.rainshadow.core.avatarTintIndex
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream

/** The disc behind a member's default orca, the same in light and dark themes. */
fun avatarTint(memberId: String): Color = Color(0xFF000000 or AVATAR_TINTS[avatarTintIndex(memberId)])

/**
 * A member's picture in a circle: [avatar] (their picture's ID) when set and readable, else
 * the orca on their tint ([memberId]; unknown → the first tint). Decorative: the nick is
 * always next to it.
 */
@Composable
fun Avatar(memberId: String?, avatar: String?, size: Dp, modifier: Modifier = Modifier) {
    var image by remember(avatar) { mutableStateOf(avatar?.let { AvatarCache.get(it) }) }
    if (avatar != null && image == null) {
        LaunchedEffect(avatar) { image = AvatarCache.load(avatar) }
    }
    Box(modifier.size(size).clip(CircleShape)) {
        val img = image
        if (img != null) {
            Image(img, null, contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize())
        } else {
            Box(Modifier.fillMaxSize().background(if (memberId != null) avatarTint(memberId) else Color(0xFF000000 or AVATAR_TINTS[0])))
            Image(painterResource(R.drawable.avatar_orca), null, modifier = Modifier.fillMaxSize())
        }
    }
}

/**
 * The photo picker for my picture: decoded here (Android reads HEIC and AVIF, the core
 * doesn't), turned upright, shrunk to at most 1024 px and re-encoded as JPEG (no EXIF), then
 * given to the core, which makes the ≤256 px square every network sees. [onError] gets a
 * message to show, or null when it worked.
 */
@Composable
fun rememberAvatarPicker(onBusy: (Boolean) -> Unit, onError: (String?) -> Unit): () -> Unit {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            onBusy(true)
            try {
                val jpeg = withContext(Dispatchers.IO) { prepareAvatar(context, uri) }
                if (jpeg == null) onError("That picture couldn't be read.")
                else { AppModel.setAvatar(jpeg); onError(null) }
            } catch (e: Exception) {
                onError(e.message)
            } finally {
                onBusy(false)
            }
        }
    }
    return {
        AppModel.beginExcursion()
        picker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
    }
}

private const val AVATAR_MAX_PX = 1024

private fun prepareAvatar(context: Context, uri: Uri): ByteArray? = runCatching {
    val bytes = context.contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: return null
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
    if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
    var sample = 1
    while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= AVATAR_MAX_PX) sample *= 2
    var bmp = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
        ?: return null
    val long = maxOf(bmp.width, bmp.height)
    val scale = if (long > AVATAR_MAX_PX) AVATAR_MAX_PX.toFloat() / long else 1f
    val rotation = runCatching { ExifInterface(bytes.inputStream()).rotationDegrees }.getOrDefault(0)
    if (rotation != 0 || scale < 1f) {
        val m = Matrix().apply { postScale(scale, scale); postRotate(rotation.toFloat()) }
        bmp = Bitmap.createBitmap(bmp, 0, 0, bmp.width, bmp.height, m, true)
    }
    ByteArrayOutputStream().also { bmp.compress(Bitmap.CompressFormat.JPEG, 90, it) }.toByteArray()
}.getOrNull()
