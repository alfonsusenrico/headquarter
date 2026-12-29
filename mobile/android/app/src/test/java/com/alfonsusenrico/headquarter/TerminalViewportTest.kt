package com.alfonsusenrico.headquarter

import com.alfonsusenrico.headquarter.ui.lastOccupiedRow
import com.alfonsusenrico.headquarter.ui.restingTerminalHeightPx
import com.alfonsusenrico.headquarter.ui.screenRowAt
import com.alfonsusenrico.headquarter.ui.splitScrollDelta
import com.alfonsusenrico.headquarter.ui.terminalViewport
import org.junit.Assert.assertEquals
import org.junit.Test
import uniffi.hq_mobile.Paint
import uniffi.hq_mobile.Span

class TerminalViewportTest {
    private fun span(
        text: String,
        bg: Paint = Paint.Background,
    ) = Span(0u, text.length.toUShort(), text, Paint.Foreground, bg, false, false, false, false, false)

    @Test
    fun restingTerminalHeightStaysConstantAcrossImeAnimation() {
        val bodyHeight = 2000
        val restingKeyBar = 340
        val restingTerm = bodyHeight - restingKeyBar

        assertEquals(
            restingTerm,
            restingTerminalHeightPx(
                bodyHeightPx = bodyHeight,
                visibleHeightPx = restingTerm,
                restingKeyBarHeightPx = restingKeyBar,
                currentKeyBarHeightPx = restingKeyBar,
                imeActive = false,
                extraKeyRowPx = 150,
            ),
        )
        // Every intermediate IME slide frame keeps the exact same resting PTY height.
        for (visible in listOf(1600, 1400, 1100, 880, 1200, 1550)) {
            assertEquals(
                restingTerm,
                restingTerminalHeightPx(
                    bodyHeightPx = bodyHeight,
                    visibleHeightPx = visible,
                    restingKeyBarHeightPx = restingKeyBar,
                    currentKeyBarHeightPx = 190,
                    imeActive = true,
                    extraKeyRowPx = 150,
                ),
            )
        }
    }

    @Test
    fun restingTerminalHeightEstimatesKeyGridWhenOpenedWithImeVisible() {
        assertEquals(
            1660,
            restingTerminalHeightPx(
                bodyHeightPx = 2000,
                visibleHeightPx = 880,
                restingKeyBarHeightPx = 0,
                currentKeyBarHeightPx = 190,
                imeActive = true,
                extraKeyRowPx = 150,
            ),
        )
    }

    @Test
    fun viewportDoesNotPanWhenKeyboardClosedOrShortContentFits() {
        val closed =
            terminalViewport(
                totalRows = 42,
                lastContentRow = 41,
                cursorRow = 39,
                cursorVisible = true,
                cellHeightPx = 40f,
                visibleContentHeightPx = 42 * 40f,
                localScrollBack = 5,
            )
        assertEquals(0f, closed.scrollPx, 0.01f)
        assertEquals(0, closed.maxLocalScrollBack)

        val shortOutput =
            terminalViewport(
                totalRows = 42,
                lastContentRow = 8,
                cursorRow = 8,
                cursorVisible = true,
                cellHeightPx = 40f,
                visibleContentHeightPx = 22 * 40f,
                localScrollBack = 0,
            )
        assertEquals(0f, shortOutput.scrollPx, 0.01f)
        assertEquals(0, shortOutput.maxLocalScrollBack)
    }

    @Test
    fun viewportPansToKeepPromptAndStatusVisibleAboveKeyboard() {
        val filled =
            terminalViewport(
                totalRows = 42,
                lastContentRow = 41,
                cursorRow = 39,
                cursorVisible = true,
                cellHeightPx = 40f,
                visibleContentHeightPx = 22 * 40f,
                localScrollBack = 0,
            )
        assertEquals(20 * 40f, filled.scrollPx, 0.01f)
        assertEquals(20, filled.maxLocalScrollBack)

        // Hidden hardware cursor (e.g. Claude Code) still anchors to the bottom prompt box.
        val hiddenCursor =
            terminalViewport(
                totalRows = 42,
                lastContentRow = 41,
                cursorRow = 0,
                cursorVisible = false,
                cellHeightPx = 40f,
                visibleContentHeightPx = 22 * 40f,
                localScrollBack = 0,
            )
        assertEquals(20 * 40f, hiddenCursor.scrollPx, 0.01f)
    }

    @Test
    fun viewportFollowsVisibleCursorAboveBottomBand() {
        // Editor like vim: status bar on row 41, cursor editing row 5.
        val editingTop =
            terminalViewport(
                totalRows = 42,
                lastContentRow = 41,
                cursorRow = 5,
                cursorVisible = true,
                cellHeightPx = 40f,
                visibleContentHeightPx = 22 * 40f,
                localScrollBack = 0,
            )
        assertEquals(5 * 40f, editingTop.scrollPx, 0.01f)
        assertEquals(5, editingTop.maxLocalScrollBack)
    }

    @Test
    fun pointerRowMapsThroughViewportPanOffset() {
        // Row 20 is at the top of the panned canvas when scrollPx = 20 * 40.
        assertEquals(20, screenRowAt(yPx = 24f, paddingPx = 16f, scrollPx = 800f, cellHeightPx = 40f, totalRows = 42))
        assertEquals(
            39,
            screenRowAt(
                yPx = 16f + 19 * 40f + 10f,
                paddingPx = 16f,
                scrollPx = 800f,
                cellHeightPx = 40f,
                totalRows = 42,
            ),
        )
        assertEquals(41, screenRowAt(yPx = 5000f, paddingPx = 16f, scrollPx = 800f, cellHeightPx = 40f, totalRows = 42))
    }

    @Test
    fun scrollDeltaConsumesLocalImeBandBeforeCoreHistoryAndUnwindsInReverse() {
        // Keyboard closed: everything goes to core.
        val closed = splitScrollDelta(lines = 4, localScrollBack = 0, maxLocalScrollBack = 0, coreScrolledBack = 0)
        assertEquals(0, closed.newLocalScrollBack)
        assertEquals(4, closed.forwardLines)

        // Keyboard open with 20 hidden rows above: first 5 lines pan locally with zero network traffic.
        val localOnly = splitScrollDelta(lines = 5, localScrollBack = 0, maxLocalScrollBack = 20, coreScrolledBack = 0)
        assertEquals(5, localOnly.newLocalScrollBack)
        assertEquals(0, localOnly.forwardLines)

        // Overflow past top of local band seamlessly continues into core scrollback.
        val overflow = splitScrollDelta(lines = 20, localScrollBack = 5, maxLocalScrollBack = 20, coreScrolledBack = 0)
        assertEquals(20, overflow.newLocalScrollBack)
        assertEquals(5, overflow.forwardLines)

        // Dragging back toward live unwinds core scrollback first, then local pan.
        val unwind = splitScrollDelta(lines = -8, localScrollBack = 20, maxLocalScrollBack = 20, coreScrolledBack = 5)
        assertEquals(17, unwind.newLocalScrollBack)
        assertEquals(-5, unwind.forwardLines)

        // With core at live (0), dragging down finishes local pan and forwards excess to full-screen agents.
        val pastBottom =
            splitScrollDelta(
                lines = -20,
                localScrollBack = 17,
                maxLocalScrollBack = 20,
                coreScrolledBack = 0,
            )
        assertEquals(0, pastBottom.newLocalScrollBack)
        assertEquals(-3, pastBottom.forwardLines)
    }

    @Test
    fun lastOccupiedRowDetectsTextAndColoredCells() {
        assertEquals(-1, lastOccupiedRow(listOf(emptyList(), listOf(span("   ")))))
        assertEquals(
            2,
            lastOccupiedRow(
                listOf(
                    listOf(span("hello")),
                    emptyList(),
                    listOf(span("  ", bg = Paint.Ansi(4u))),
                    emptyList(),
                ),
            ),
        )
    }
}
