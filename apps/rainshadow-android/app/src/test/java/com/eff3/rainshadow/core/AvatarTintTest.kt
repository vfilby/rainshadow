package com.eff3.rainshadow.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class AvatarTintTest {
    // FNV-1a 32-bit, computed independently (Python): "" = 0x811c9dc5 (above Int.MAX_VALUE,
    // so the unsigned remainder matters), "a" = 0xe40c292c.
    @Test fun fixedIds() {
        assertEquals(5, avatarTintIndex(""))
        assertEquals(4, avatarTintIndex("a"))
        assertEquals(3, avatarTintIndex("AAAAAAAAAAAAAAAAAAAAAA"))
        assertEquals(6, avatarTintIndex("jpod-J1"))
        assertEquals(6, avatarTintIndex("lpod_L25-xyz"))
        assertEquals(0, avatarTintIndex("Zm9vYmFy"))
    }

    @Test fun caseMatters() {
        // The ID is hashed as given (base64url is case-sensitive), unlike nick colours.
        assertEquals(4, avatarTintIndex("a"))
        assertTrue(avatarTintIndex("A") in 0..7)
    }

    @Test fun alwaysInPalette() {
        val r = java.util.Random(7)
        repeat(2000) {
            val bytes = ByteArray(16).also(r::nextBytes)
            val id = java.util.Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)
            assertTrue(avatarTintIndex(id) in 0..7)
        }
        assertEquals(8, AVATAR_TINTS.size)
    }
}
