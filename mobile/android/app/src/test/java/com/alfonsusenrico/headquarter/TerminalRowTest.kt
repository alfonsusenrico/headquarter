package com.alfonsusenrico.headquarter

import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import com.alfonsusenrico.headquarter.ui.DarkTokens
import com.alfonsusenrico.headquarter.ui.LightTokens
import com.alfonsusenrico.headquarter.ui.contrast
import com.alfonsusenrico.headquarter.ui.rowText
import com.alfonsusenrico.headquarter.ui.spanStyle
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.hq_mobile.Paint
import uniffi.hq_mobile.Span

class TerminalRowTest {
    private fun span(
        col: Int,
        text: String,
        cells: Int = text.length,
        fg: Paint = Paint.Foreground,
        bold: Boolean = false,
        dim: Boolean = false,
    ) = Span(col.toUShort(), cells.toUShort(), text, fg, Paint.Background, bold, false, false, false, dim)

    private fun style(span: Span) = spanStyle(span, DarkTokens)

    @Test
    fun spansStartAtTheirColumnsInTheirOwnStyles() {
        val row = listOf(span(0, "18333"), span(6, "build", fg = Paint.Ansi(4u), bold = true), span(14, "test"))
        val text = rowText(row, ::style)!!

        assertEquals("18333 build   test", text.text)
        val styles = text.spanStyles
        assertEquals(3, styles.size)
        assertEquals(6, styles[1].start)
        assertEquals(11, styles[1].end)
        assertEquals(DarkTokens.ansi[4], styles[1].item.color)
        assertEquals(FontWeight.Bold, styles[1].item.fontWeight)
        assertEquals(14, styles[2].start)
    }

    @Test
    fun supplementaryCharactersKeepColumnAlignment() {
        // U+1D400 (mathematical bold A) is 2 UTF-16 code units but 1 code point / 1 cell.
        val mathA = "\uD835\uDC00"
        val row = listOf(span(0, mathA, cells = 1), span(3, "ok"))
        val text = rowText(row, ::style)!!
        assertEquals("$mathA  ok", text.text)
    }

    @Test
    fun rgbAndDimTextMeetContrastOnLightAndDarkThemes() {
        val lightAmber = spanStyle(span(0, "warn", fg = Paint.Rgb(0xFFC107u)), LightTokens)
        assertTrue(contrast(lightAmber.color, LightTokens.terminalBackground) >= 4.5)

        val darkMuted = spanStyle(span(0, "sub", fg = Paint.Rgb(0x2A2F3Au)), DarkTokens)
        assertTrue(contrast(darkMuted.color, DarkTokens.terminalBackground) >= 4.5)

        val dimLight = spanStyle(span(0, "dim", dim = true), LightTokens)
        assertTrue(contrast(dimLight.color, LightTokens.terminalBackground) >= 4.5)
    }

    @Test
    fun aRowWithWideCharactersIsDrawnSpanBySpan() {
        val row = listOf(span(0, "ok "), span(3, "中文", cells = 4), span(7, " done"))

        assertNull(rowText(row, ::style))
    }

    @Test
    fun anEmptyRowIsEmptyText() {
        assertEquals("", rowText(emptyList(), ::style)!!.text)
    }

    @Test
    fun claudesReplyDotIsDrawnAsATextDot() {
        assertEquals("● Done", rowText(listOf(span(0, "⏺ Done")), ::style)!!.text)
    }

    @Test
    fun struckTextIsDrawnStruck() {
        val struck = span(0, "old").copy(strike = true)
        assertEquals(TextDecoration.LineThrough, style(struck).textDecoration)
        val both = style(struck.copy(underline = true)).textDecoration!!
        assertTrue(both.contains(TextDecoration.LineThrough) && both.contains(TextDecoration.Underline))
    }
}
