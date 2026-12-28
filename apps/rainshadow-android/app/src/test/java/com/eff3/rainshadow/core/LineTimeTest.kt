package com.eff3.rainshadow.core

import org.junit.Assert.assertEquals
import org.junit.Test
import java.time.Instant
import java.time.ZoneId
import java.util.Locale

class LineTimeTest {
    private val utc = ZoneId.of("UTC")
    private val now = Instant.parse("2026-12-27T15:00:00Z")

    /** Stand-ins for Android's best patterns (en, 24-hour). */
    private val patterns = mapOf("MMMdjmm" to "MMM d, HH:mm", "yMMMdjmm" to "MMM d, y, HH:mm")
    private fun fmt(i: String, zone: ZoneId = utc) =
        LineTime.format(Instant.parse(i), now, zone, Locale.UK) { patterns.getValue(it) }

    @Test fun todayIsTimeOnly() {
        assertEquals(LineTime.Kind.TODAY, LineTime.kind(Instant.parse("2026-12-27T00:01:00Z"), now, utc))
        assertEquals("14:02", fmt("2026-12-27T14:02:00Z"))
    }

    @Test fun yesterdayHasTheDate() {
        assertEquals(LineTime.Kind.THIS_YEAR, LineTime.kind(Instant.parse("2026-12-26T23:59:00Z"), now, utc))
        assertEquals("Dec 26, 14:02", fmt("2026-12-26T14:02:00Z"))
    }

    @Test fun lastYearHasTheYear() {
        assertEquals(LineTime.Kind.OLDER, LineTime.kind(Instant.parse("2025-12-27T15:00:00Z"), now, utc))
        assertEquals("Dec 31, 2025, 09:30", fmt("2025-12-31T09:30:00Z"))
    }

    @Test fun localDateDecides() {
        // 23:30 UTC on the 26th is already the 27th in Berlin.
        val berlin = ZoneId.of("Europe/Berlin")
        assertEquals(LineTime.Kind.TODAY, LineTime.kind(Instant.parse("2026-12-26T23:30:00Z"), now, berlin))
        assertEquals("00:30", fmt("2026-12-26T23:30:00Z", berlin))
        assertEquals(LineTime.Kind.THIS_YEAR, LineTime.kind(Instant.parse("2026-12-26T23:30:00Z"), now, utc))
    }

    @Test fun aBadPatternStillShowsSomething() {
        val s = LineTime.format(Instant.parse("2026-12-20T10:00:00Z"), now, utc, Locale.UK) { error("no pattern") }
        assert(s.isNotEmpty())
    }
}
