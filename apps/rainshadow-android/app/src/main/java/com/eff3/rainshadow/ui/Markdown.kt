// Chat markdown, line-oriented like the other clients (GUI.md §3, rainshadow_commands::markdown):
// `**bold**`, `*italic*`, `~~strike~~`, `` `code` ``, fenced code, `> ` quotes, `-`/`1.`
// lists, `#`–`###` headings, links. Links are never opened or fetched (that would leak
// metadata): they're coloured, and a label that differs from its URL shows the URL after it.
package com.eff3.rainshadow.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

sealed interface MdBlock {
    data class Para(val text: String) : MdBlock
    data class Code(val text: String) : MdBlock
    data class Quote(val text: String) : MdBlock
    data class Item(val bullet: String, val text: String) : MdBlock
    data class Heading(val level: Int, val text: String) : MdBlock
}

object Markdown {
    fun blocks(text: String): List<MdBlock> {
        val out = mutableListOf<MdBlock>()
        var code: MutableList<String>? = null
        for (line in text.split("\n")) {
            if (line.startsWith("```")) {
                val c = code
                if (c != null) {
                    out += MdBlock.Code(c.joinToString("\n"))
                    code = null
                } else if (line.length > 6 && line.endsWith("```")) { // "```ls -la```" on one line
                    out += MdBlock.Code(line.substring(3, line.length - 3))
                } else {
                    code = mutableListOf() // the info string after ``` is ignored
                }
                continue
            }
            code?.let { it += line; null } ?: run {
                out += when {
                    line.startsWith("> ") -> MdBlock.Quote(line.drop(2))
                    line.startsWith("- ") || line.startsWith("* ") -> MdBlock.Item("•", line.drop(2))
                    numbered(line) != null -> numbered(line)!!.let { MdBlock.Item("${it.first}.", it.second) }
                    line.startsWith("### ") -> MdBlock.Heading(3, line.drop(4))
                    line.startsWith("## ") -> MdBlock.Heading(2, line.drop(3))
                    line.startsWith("# ") -> MdBlock.Heading(1, line.drop(2))
                    else -> MdBlock.Para(line)
                }
            }
        }
        code?.let { out += MdBlock.Code(it.joinToString("\n")) } // unterminated fence
        return out
    }

    /** `12. text` → ("12", "text"). */
    private fun numbered(line: String): Pair<String, String>? {
        val digits = line.takeWhile { it in '0'..'9' }
        if (digits.length !in 1..3) return null
        val rest = line.drop(digits.length)
        if (!rest.startsWith(". ")) return null
        return digits to rest.drop(2)
    }

    private val urlRe = Regex("""\bhttps?://[^\s<>()]+[^\s<>().,;:!?'"]""")

    /** Inline markdown with every link defanged: no tap target, URL visible. */
    fun inline(s: String, link: Color, muted: Color, codeBg: Color): AnnotatedString = buildAnnotatedString {
        var i = 0
        fun emitPlain(t: String) {
            // Bare URLs: coloured, never tappable.
            var last = 0
            for (m in urlRe.findAll(t)) {
                append(t.substring(last, m.range.first))
                pushStyle(SpanStyle(color = link, textDecoration = TextDecoration.Underline))
                append(m.value)
                pop()
                last = m.range.last + 1
            }
            append(t.substring(last))
        }

        val plain = StringBuilder()
        fun flush() {
            if (plain.isNotEmpty()) { emitPlain(plain.toString()); plain.clear() }
        }

        while (i < s.length) {
            val rest = s.substring(i)
            fun span(open: String, close: String = open, style: SpanStyle, recurse: Boolean = true): Boolean {
                if (!rest.startsWith(open)) return false
                val end = s.indexOf(close, i + open.length)
                if (end <= i + open.length) return false
                flush()
                val inner = s.substring(i + open.length, end)
                pushStyle(style)
                if (recurse) append(inline(inner, link, muted, codeBg)) else append(inner)
                pop()
                i = end + close.length
                return true
            }
            if (rest.startsWith("`") && span("`", style = SpanStyle(fontFamily = FontFamily.Monospace, background = codeBg), recurse = false)) continue
            if (span("**", style = SpanStyle(fontWeight = FontWeight.Bold))) continue
            if (span("__", style = SpanStyle(fontWeight = FontWeight.Bold))) continue
            if (span("~~", style = SpanStyle(textDecoration = TextDecoration.LineThrough))) continue
            if (rest.startsWith("*") && !rest.startsWith("* ") && span("*", style = SpanStyle(fontStyle = FontStyle.Italic))) continue
            if (rest.startsWith("_") && (i == 0 || !s[i - 1].isLetterOrDigit()) && span("_", style = SpanStyle(fontStyle = FontStyle.Italic))) continue
            if (rest.startsWith("[")) {
                val close = s.indexOf("](", i)
                val end = if (close > 0) s.indexOf(')', close + 2) else -1
                if (close > i && end > close) {
                    flush()
                    val label = s.substring(i + 1, close)
                    val url = s.substring(close + 2, end)
                    pushStyle(SpanStyle(color = link, textDecoration = TextDecoration.Underline))
                    append(label)
                    pop()
                    if (label != url && label != url.removePrefix("mailto:")) {
                        pushStyle(SpanStyle(color = muted))
                        append(" ($url)")
                        pop()
                    }
                    i = end + 1
                    continue
                }
            }
            plain.append(s[i])
            i++
        }
        flush()
    }
}

@Composable
fun MarkdownText(text: String, color: Color = T.fg, style: TextStyle = TextStyle(fontSize = 15.sp)) {
    val blocks = remember(text) { Markdown.blocks(text) }
    val p = T
    @Composable
    fun inl(s: String, c: Color = color, st: TextStyle = style) =
        Text(remember(s, p) { Markdown.inline(s, p.link, p.muted, p.sunk) }, color = c, style = st)
    if (blocks.size == 1 && blocks[0] is MdBlock.Para) {
        inl((blocks[0] as MdBlock.Para).text)
        return
    }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        for (b in blocks) when (b) {
            is MdBlock.Para -> if (b.text.isEmpty()) Spacer(Modifier.height(4.dp)) else inl(b.text)
            is MdBlock.Code -> Text(
                b.text, fontFamily = FontFamily.Monospace, fontSize = 13.sp, color = color,
                modifier = Modifier.fillMaxWidth().background(T.sunk, RoundedCornerShape(8.dp)).padding(8.dp),
            )
            is MdBlock.Quote -> Row(Modifier.height(IntrinsicSize.Min)) {
                Spacer(Modifier.width(3.dp).fillMaxHeight().background(T.faint))
                Spacer(Modifier.width(8.dp))
                inl(b.text, T.dim)
            }
            is MdBlock.Item -> Row {
                Text(b.bullet, color = T.muted, style = style)
                Spacer(Modifier.width(6.dp))
                inl(b.text)
            }
            is MdBlock.Heading -> inl(
                b.text,
                st = style.copy(
                    fontWeight = if (b.level == 3) FontWeight.SemiBold else FontWeight.Bold,
                    fontSize = when (b.level) { 1 -> 20.sp; 2 -> 17.sp; else -> 15.sp },
                ),
            )
        }
    }
}
