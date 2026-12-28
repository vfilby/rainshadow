// The default avatar's tint (SPEC §8.14). Pure Kotlin (unit-tested on the JVM): the same rule
// as the desktop and iOS apps, so a member's disc is the same colour everywhere.
package com.eff3.rainshadow.core

/** The disc colours behind the default orca, as RGB. Shared with desktop and iOS: keep in step. */
val AVATAR_TINTS = longArrayOf(0x5b8fb9, 0x5f9e8f, 0xb9875b, 0x8c7bb8, 0xb86b7d, 0x5a9bb0, 0x9a9652, 0x7d8b9e)

/**
 * Which [AVATAR_TINTS] entry a member's default avatar uses: FNV-1a (32-bit) over the UTF-8
 * bytes of their member ID exactly as the core gives it (base64url, not lowercased), mod 8.
 */
fun avatarTintIndex(memberId: String): Int {
    var h = 0x811c9dc5u
    for (b in memberId.toByteArray(Charsets.UTF_8)) {
        h = h xor (b.toUInt() and 0xffu)
        h *= 0x01000193u
    }
    return (h % AVATAR_TINTS.size.toUInt()).toInt()
}
