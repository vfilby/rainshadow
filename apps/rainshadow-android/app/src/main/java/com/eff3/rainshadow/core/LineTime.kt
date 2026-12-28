// The time on a message row. Pure java.time (unit-tested on the JVM); Fmt.lineTime supplies
// the device's zone, locale and Android's localized date patterns.
package com.eff3.rainshadow.core

import java.text.SimpleDateFormat
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.util.Date
import java.util.Locale
import java.util.TimeZone

object LineTime {
    /** What a stamp shows, as a CLDR skeleton (`DateFormat.getBestDateTimePattern`). */
    enum class Kind(val skeleton: String) {
        /** Sent today (local date): the time only. */
        TODAY("jmm"),
        /** An earlier day this year: "Dec 26, 14:02". */
        THIS_YEAR("MMMdjmm"),
        /** Another year: "Dec 26, 2025, 14:02". */
        OLDER("yMMMdjmm"),
    }

    fun kind(i: Instant, now: Instant, zone: ZoneId): Kind {
        val d = i.atZone(zone).toLocalDate()
        val today = now.atZone(zone).toLocalDate()
        return when {
            d == today -> Kind.TODAY
            d.year == today.year -> Kind.THIS_YEAR
            else -> Kind.OLDER
        }
    }

    /**
     * Time only for today, date and time for earlier days, the year only when it isn't this
     * one. [pattern] turns a skeleton into the locale's pattern (on Android
     * `DateFormat.getBestDateTimePattern`); today's time is the same short localized time as
     * before. Patterns are formatted with [SimpleDateFormat], which on Android is ICU's and
     * takes every letter a best pattern can contain.
     */
    fun format(i: Instant, now: Instant, zone: ZoneId, locale: Locale, pattern: (String) -> String): String {
        val k = kind(i, now, zone)
        if (k == Kind.TODAY) return DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT).withLocale(locale).withZone(zone).format(i)
        val p = runCatching { pattern(k.skeleton) }.getOrNull()
        return runCatching {
            SimpleDateFormat(p, locale).apply { timeZone = TimeZone.getTimeZone(zone) }.format(Date(i.toEpochMilli()))
        }.getOrElse {
            DateTimeFormatter.ofLocalizedDateTime(FormatStyle.MEDIUM, FormatStyle.SHORT).withLocale(locale).withZone(zone).format(i)
        }
    }
}
