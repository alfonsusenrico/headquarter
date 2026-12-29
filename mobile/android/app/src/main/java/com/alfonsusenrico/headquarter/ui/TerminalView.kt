package com.alfonsusenrico.headquarter.ui

import android.util.LruCache
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.alfonsusenrico.headquarter.R
import com.alfonsusenrico.headquarter.Settings
import kotlinx.coroutines.delay
import uniffi.hq_mobile.Paint
import uniffi.hq_mobile.Screen
import uniffi.hq_mobile.Span
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.pow

private val Padding = 8.dp
private const val RESIZE_SETTLE_MS = 150L

/**
 * The open terminal, drawn from the core's snapshot (add-android-app D8). Reports the resting
 * keyboard-closed grid through [onGrid] (debounced after initial open so pinches do not flood
 * `SIGWINCH`), pans a local viewport when the soft keyboard covers the lower rows so agents never
 * re-render on keyboard show/hide (fix-android-keyboard-viewport-pan), scrolls with a vertical drag
 * at the dragged cell (fix-phone-scroll D2), changes text size with a pinch, and reports taps and
 * long presses mapped back to full grid rows (refine-phone-typing-and-links D4).
 */
@Composable
fun TerminalView(
    screen: Screen?,
    textSize: Float,
    fullHeightPx: Int?,
    snapToLiveNonce: Int,
    resetKey: Any,
    onTextSize: (Float) -> Unit,
    onGrid: (cols: Int, rows: Int) -> Unit,
    onScroll: (lines: Int, row: Int, col: Int) -> Unit,
    onTap: (row: Int, col: Int) -> Unit,
    onLongPress: (row: Int, col: Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = LocalTokens.current
    val density = LocalDensity.current
    val measurer = rememberTextMeasurer(cacheSize = 0)
    val style = TextStyle(fontFamily = Mono, fontSize = textSize.sp)
    val cell = remember(textSize, density) { measurer.measure("M", style).size }
    // The font's own advance, so a row laid out as one text lines up with the grid.
    val advance = remember(textSize, density) { measurer.measure("M".repeat(100), style).size.width / 100f }
    val rowLayouts = remember(textSize, density, tokens) { RowLayouts(measurer, style, tokens) }
    val currentTextSize by rememberUpdatedState(textSize)
    val currentCell by rememberUpdatedState(cell)
    val currentAdvance by rememberUpdatedState(advance)
    val currentOnTextSize by rememberUpdatedState(onTextSize)
    val currentOnGrid by rememberUpdatedState(onGrid)
    val currentOnScroll by rememberUpdatedState(onScroll)
    val currentOnTap by rememberUpdatedState(onTap)
    val currentOnLongPress by rememberUpdatedState(onLongPress)
    var pending by remember { mutableFloatStateOf(0f) }
    var localScrollBack by remember(resetKey) { mutableIntStateOf(0) }
    var reportedInitial by remember(resetKey) { mutableStateOf(false) }

    LaunchedEffect(snapToLiveNonce) {
        if (snapToLiveNonce > 0) localScrollBack = 0
    }

    BoxWithConstraints(modifier.background(tokens.terminalBackground)) {
        val padding = with(density) { Padding.toPx() }
        val gridHeightPx = fullHeightPx?.coerceAtLeast(constraints.maxHeight) ?: constraints.maxHeight
        val cols = floor((constraints.maxWidth - 2 * padding) / advance).toInt().coerceAtLeast(10)
        val rows = floor((gridHeightPx - 2 * padding) / cell.height).toInt().coerceAtLeast(4)
        LaunchedEffect(resetKey, cols, rows) {
            if (reportedInitial) {
                delay(RESIZE_SETTLE_MS)
            }
            reportedInitial = true
            currentOnGrid(cols, rows)
        }

        val ch = cell.height.toFloat()
        val totalRows = screen?.let { maxOf(it.lines.size, it.rows.toInt()) } ?: rows
        val lastContentRow = remember(screen) { screen?.let { lastOccupiedRow(it.lines) } ?: -1 }
        val visibleContentHeightPx = (constraints.maxHeight - 2 * padding).coerceAtLeast(ch)
        val viewport =
            terminalViewport(
                totalRows = totalRows,
                lastContentRow = lastContentRow,
                cursorRow = screen?.cursorRow?.toInt() ?: 0,
                cursorVisible = screen?.cursorVisible == true,
                cellHeightPx = ch,
                visibleContentHeightPx = visibleContentHeightPx,
                localScrollBack = localScrollBack,
            )
        LaunchedEffect(viewport.maxLocalScrollBack) {
            if (localScrollBack > viewport.maxLocalScrollBack) {
                localScrollBack = viewport.maxLocalScrollBack
            }
        }
        val scrolledBack = screen?.scrolledBack?.toInt() ?: 0
        val currentScrollPx by rememberUpdatedState(viewport.scrollPx)
        val currentMaxLocalBack by rememberUpdatedState(viewport.maxLocalScrollBack)
        val currentTotalRows by rememberUpdatedState(totalRows)
        val currentScrolledBack by rememberUpdatedState(scrolledBack)

        Canvas(
            Modifier
                .fillMaxSize()
                .clipToBounds()
                .semantics { contentDescription = "Terminal, tap to type" }
                .pointerInput(Unit) {
                    fun cell(at: Offset): Pair<Int, Int> {
                        val inset = Padding.toPx()
                        val row =
                            screenRowAt(
                                yPx = at.y,
                                paddingPx = inset,
                                scrollPx = currentScrollPx,
                                cellHeightPx = currentCell.height.toFloat(),
                                totalRows = currentTotalRows,
                            )
                        val col = ((at.x - inset) / currentAdvance).toInt().coerceAtLeast(0)
                        return row to col
                    }
                    detectTapGestures(
                        onTap = { at -> cell(at).let { (row, col) -> currentOnTap(row, col) } },
                        onLongPress = { at -> cell(at).let { (row, col) -> currentOnLongPress(row, col) } },
                    )
                }.pointerInput(Unit) {
                    detectTransformGestures { centroid, pan, zoom, _ ->
                        if (zoom != 1f) {
                            val size = (currentTextSize * zoom).coerceIn(Settings.MIN_TEXT_SIZE, Settings.MAX_TEXT_SIZE)
                            if (size != currentTextSize) currentOnTextSize(size)
                        } else {
                            // Dragging down reveals earlier output.
                            pending += pan.y / currentCell.height
                            val lines = pending.toInt()
                            if (lines != 0) {
                                pending -= lines
                                val split =
                                    splitScrollDelta(
                                        lines = lines,
                                        localScrollBack = localScrollBack,
                                        maxLocalScrollBack = currentMaxLocalBack,
                                        coreScrolledBack = currentScrolledBack,
                                    )
                                localScrollBack = split.newLocalScrollBack
                                if (split.forwardLines != 0) {
                                    val inset = Padding.toPx()
                                    val row =
                                        screenRowAt(
                                            yPx = centroid.y,
                                            paddingPx = inset,
                                            scrollPx = currentScrollPx,
                                            cellHeightPx = currentCell.height.toFloat(),
                                            totalRows = currentTotalRows,
                                        )
                                    val col = ((centroid.x - inset) / currentAdvance).toInt().coerceAtLeast(0)
                                    currentOnScroll(split.forwardLines, row, col)
                                }
                            }
                        }
                    }
                },
        ) {
            val shown = screen ?: return@Canvas
            val cw = advance
            val scrollPx = viewport.scrollPx
            shown.lines.forEachIndexed { row, spans ->
                val y = padding + row * ch - scrollPx
                if (y + ch <= 0f || y >= size.height) return@forEachIndexed
                spans.forEach { span ->
                    val bg = color(span.bg, tokens)
                    if (bg != tokens.terminalBackground) {
                        drawRect(bg, Offset(padding + span.col.toInt() * cw, y), Size(span.cells.toInt() * cw, ch))
                    }
                }
                val layout = rowLayouts.layout(spans)
                if (layout != null) {
                    drawText(layout, topLeft = Offset(padding, y))
                } else {
                    spans.forEach { span ->
                        if (span.text.isNotBlank()) {
                            drawText(
                                rowLayouts.spanLayout(span),
                                topLeft = Offset(padding + span.col.toInt() * cw, y),
                            )
                        }
                    }
                }
            }
            if (shown.cursorVisible) {
                val cursorY = padding + shown.cursorRow.toInt() * ch - scrollPx
                if (cursorY + ch > 0f && cursorY < size.height) {
                    drawRect(
                        tokens.terminalForeground.copy(alpha = 0.5f),
                        Offset(padding + shown.cursorCol.toInt() * cw, cursorY),
                        Size(cw, ch),
                    )
                }
            }
        }
        // Soft edges say there is more output above, or below while scrolled back (D1).
        if (screen != null && (screen.history.toInt() > scrolledBack || viewport.scrollPx > 1f)) {
            EdgeFade(Modifier.align(Alignment.TopCenter), tokens.terminalBackground, fromTop = true)
        }
        val scrolledLocally = localScrollBack > 0 && viewport.idealScrollPx - viewport.scrollPx > 1f
        if (scrolledBack > 0 || scrolledLocally) {
            EdgeFade(Modifier.align(Alignment.BottomCenter), tokens.terminalBackground, fromTop = false)
            LiveButton(Modifier.align(Alignment.BottomEnd).padding(12.dp)) {
                localScrollBack = 0
                if (scrolledBack > 0) onScroll(-scrolledBack, 0, 0)
            }
        }
    }
}

/** Local viewport geometry when the soft keyboard covers the lower terminal rows. */
data class ViewportSlice(
    val scrollPx: Float,
    val idealScrollPx: Float,
    val maxScrollPx: Float,
    val maxLocalScrollBack: Int,
)

/** Result of routing a vertical scroll drag between the local IME viewport and the core. */
data class ScrollSplit(
    val newLocalScrollBack: Int,
    val forwardLines: Int,
)

/** Resting keyboard-closed height for sizing the PTY grid without `SIGWINCH` on IME show/hide. */
fun restingTerminalHeightPx(
    bodyHeightPx: Int,
    visibleHeightPx: Int,
    restingKeyBarHeightPx: Int,
    currentKeyBarHeightPx: Int,
    imeActive: Boolean,
    extraKeyRowPx: Int,
): Int {
    if (!imeActive) return visibleHeightPx.coerceAtLeast(1)
    val keyBarHeight = if (restingKeyBarHeightPx > 0) restingKeyBarHeightPx else currentKeyBarHeightPx + extraKeyRowPx
    return (bodyHeightPx - keyBarHeight).coerceAtLeast(visibleHeightPx).coerceAtLeast(1)
}

/** Highest row index containing visible text or a non-default cell background, or `-1` when blank. */
fun lastOccupiedRow(lines: List<List<Span>>): Int {
    for (row in lines.lastIndex downTo 0) {
        if (lines[row].any { it.text.isNotBlank() || it.bg != Paint.Background }) {
            return row
        }
    }
    return -1
}

/**
 * Computes the vertical pan offset keeping active content and cursor inside the visible canvas
 * when the soft keyboard shrinks the viewport without resizing the PTY.
 */
fun terminalViewport(
    totalRows: Int,
    lastContentRow: Int,
    cursorRow: Int,
    cursorVisible: Boolean,
    cellHeightPx: Float,
    visibleContentHeightPx: Float,
    localScrollBack: Int,
): ViewportSlice {
    val safeRows = totalRows.coerceAtLeast(1)
    val safeCell = cellHeightPx.coerceAtLeast(1f)
    val clampedVisible = visibleContentHeightPx.coerceAtLeast(safeCell)
    val maxScrollPx = (safeRows * safeCell - clampedVisible).coerceAtLeast(0f)
    if (maxScrollPx <= 0.5f) {
        return ViewportSlice(scrollPx = 0f, idealScrollPx = 0f, maxScrollPx = 0f, maxLocalScrollBack = 0)
    }
    val bottomRow = lastContentRow.coerceIn(0, safeRows - 1)
    var idealScrollPx = ((bottomRow + 1) * safeCell - clampedVisible).coerceIn(0f, maxScrollPx)
    if (cursorVisible) {
        val clampedCursor = cursorRow.coerceIn(0, safeRows - 1)
        val cursorTopPx = clampedCursor * safeCell
        val cursorBottomPx = (clampedCursor + 1) * safeCell
        if (cursorTopPx < idealScrollPx) {
            idealScrollPx = cursorTopPx.coerceIn(0f, maxScrollPx)
        } else if (cursorBottomPx > idealScrollPx + clampedVisible) {
            idealScrollPx = (cursorBottomPx - clampedVisible).coerceIn(0f, maxScrollPx)
        }
    }
    val maxLocalScrollBack = ceil(idealScrollPx / safeCell).toInt().coerceAtLeast(0)
    val clampedLocalBack = localScrollBack.coerceIn(0, maxLocalScrollBack)
    val scrollPx = (idealScrollPx - clampedLocalBack * safeCell).coerceIn(0f, maxScrollPx)
    return ViewportSlice(
        scrollPx = scrollPx,
        idealScrollPx = idealScrollPx,
        maxScrollPx = maxScrollPx,
        maxLocalScrollBack = maxLocalScrollBack,
    )
}

/** Maps a pointer Y coordinate inside the panned terminal canvas back to the full grid row. */
fun screenRowAt(
    yPx: Float,
    paddingPx: Float,
    scrollPx: Float,
    cellHeightPx: Float,
    totalRows: Int,
): Int {
    val safeCell = cellHeightPx.coerceAtLeast(1f)
    val maxRow = (totalRows - 1).coerceAtLeast(0)
    return floor((yPx - paddingPx + scrollPx) / safeCell).toInt().coerceIn(0, maxRow)
}

/**
 * Splits a vertical scroll gesture (`lines > 0` reveals earlier rows, `lines < 0` moves toward
 * live output) between the local hidden IME viewport band and the core terminal scrollback/agent.
 */
fun splitScrollDelta(
    lines: Int,
    localScrollBack: Int,
    maxLocalScrollBack: Int,
    coreScrolledBack: Int,
): ScrollSplit {
    if (lines == 0) return ScrollSplit(localScrollBack, 0)
    if (lines > 0) {
        val available = (maxLocalScrollBack - localScrollBack).coerceAtLeast(0)
        val take = minOf(lines, available)
        return ScrollSplit(localScrollBack + take, lines - take)
    }
    val down = -lines
    if (coreScrolledBack > 0) {
        val toCore = minOf(down, coreScrolledBack)
        val remaining = down - toCore
        val takeLocal = minOf(remaining, localScrollBack)
        val extraCore = remaining - takeLocal
        return ScrollSplit(localScrollBack - takeLocal, -(toCore + extraCore))
    }
    val takeLocal = minOf(down, localScrollBack)
    return ScrollSplit(localScrollBack - takeLocal, -(down - takeLocal))
}

@Composable
private fun EdgeFade(
    modifier: Modifier,
    color: Color,
    fromTop: Boolean,
) {
    val colors = if (fromTop) listOf(color, Color.Transparent) else listOf(Color.Transparent, color)
    Box(modifier.fillMaxWidth().height(16.dp).background(Brush.verticalGradient(colors)))
}

/** Back to the newest output, shown while scrolled back. */
@Composable
private fun LiveButton(
    modifier: Modifier,
    onClick: () -> Unit,
) {
    val tokens = LocalTokens.current
    Row(
        modifier
            .heightIn(min = 40.dp)
            .clip(RoundedCornerShape(20.dp))
            .background(tokens.accentSoft)
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = "Back to live output" }
            .padding(start = 10.dp, end = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Icon(painterResource(R.drawable.ic_arrow_down), null, tint = tokens.accent, modifier = Modifier.size(20.dp))
        Text("Live", color = tokens.accent, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
    }
}

/**
 * Text layouts of terminal rows, kept while the rows stay the same so output that only moves
 * (scrolling) is not laid out again. A row whose characters each fill one cell is one layout.
 * A row with wide characters falls back to one layout per span, placed at its column.
 */
private class RowLayouts(
    private val measurer: TextMeasurer,
    private val style: TextStyle,
    private val tokens: Tokens,
) {
    private val rows = LruCache<List<Span>, TextLayoutResult>(ROWS_KEPT)
    private val spans = LruCache<Span, TextLayoutResult>(SPANS_KEPT)

    fun layout(row: List<Span>): TextLayoutResult? {
        rows.get(row)?.let { return it }
        val text = rowText(row) { spanStyle(it, tokens) } ?: return null
        val laidOut = measurer.measure(text, style, softWrap = false, maxLines = 1)
        rows.put(row, laidOut)
        return laidOut
    }

    fun spanLayout(span: Span): TextLayoutResult =
        spans.get(span)
            ?: measurer
                .measure(
                    AnnotatedString(drawnText(span), spanStyle(span, tokens)),
                    style,
                    softWrap = false,
                    maxLines = 1,
                ).also { spans.put(span, it) }

    private companion object {
        // A few screens of rows, so scrolling back and forth reuses them.
        const val ROWS_KEPT = 400
        const val SPANS_KEPT = 400
    }
}

/**
 * A row as one text: each span from its column, with spaces before it, in its own style. Null
 * when a span's characters do not each fill one cell (wide or combining characters), since one
 * text would then drift from the grid.
 */
fun rowText(
    row: List<Span>,
    styleOf: (Span) -> SpanStyle,
): AnnotatedString? {
    if (row.any { it.text.codePointCount(0, it.text.length) != it.cells.toInt() }) return null
    return buildAnnotatedString {
        var col = 0
        row.forEach { span ->
            while (col < span.col.toInt()) {
                append(' ')
                col++
            }
            withStyle(styleOf(span)) { append(drawnText(span)) }
            col += span.cells.toInt()
        }
    }
}

/**
 * The text to draw. The terminal's font has no U+23FA, the dot Claude Code starts a reply with,
 * and Android would fall back to a colour emoji. The screen and its links keep the original.
 */
private fun drawnText(span: Span): String = span.text.replace('\u23FA', '\u25CF')

private const val MIN_CONTRAST = 4.5

fun spanStyle(
    span: Span,
    tokens: Tokens,
): SpanStyle {
    val bg = color(span.bg, tokens)
    val base = color(span.fg, tokens)
    val blended = if (span.dim) lerp(bg, base, 0.6f) else base
    val fg =
        if (span.text.isNotBlank() && (span.fg is Paint.Rgb || span.dim || span.bg != Paint.Background)) {
            readable(blended, bg, MIN_CONTRAST)
        } else {
            blended
        }
    return SpanStyle(
        color = fg,
        fontWeight = if (span.bold) FontWeight.Bold else FontWeight.Normal,
        fontStyle = if (span.italic) FontStyle.Italic else FontStyle.Normal,
        textDecoration = decoration(span),
    )
}

private fun decoration(span: Span): TextDecoration? {
    val lines =
        listOfNotNull(
            TextDecoration.Underline.takeIf { span.underline },
            TextDecoration.LineThrough.takeIf { span.strike },
        )
    return if (lines.isEmpty()) null else TextDecoration.combine(lines)
}

/** WCAG 2.x relative luminance, matching desktop `theme::luminance`. */
fun luminance(color: Color): Double {
    fun channel(value: Float): Double {
        val v = value.toDouble()
        return if (v <= 0.03928) v / 12.92 else ((v + 0.055) / 1.055).pow(2.4)
    }
    return 0.2126 * channel(color.red) + 0.7152 * channel(color.green) + 0.0722 * channel(color.blue)
}

/** WCAG 2.x contrast ratio between two opaque colours. */
fun contrast(
    a: Color,
    b: Color,
): Double {
    val la = luminance(a)
    val lb = luminance(b)
    val high = maxOf(la, lb)
    val low = minOf(la, lb)
    return (high + 0.05) / (low + 0.05)
}

/**
 * Moves [text] toward black or white, whichever needs the smaller step, until it meets [minimum]
 * contrast against [background], matching desktop `theme::readable` (fix-light-theme-contrast D3).
 */
fun readable(
    text: Color,
    background: Color,
    minimum: Double = MIN_CONTRAST,
): Color {
    if (minimum <= 1.0 || contrast(text, background) >= minimum) return text

    fun firstStep(toward: Color): Pair<Int, Color>? {
        for (step in 1..50) {
            val moved = lerp(text, toward, step / 50f)
            if (contrast(moved, background) >= minimum) return step to moved
        }
        return null
    }
    val dark = firstStep(Color.Black)
    val light = firstStep(Color.White)
    return when {
        dark != null && light != null -> if (dark.first <= light.first) dark.second else light.second
        dark != null -> dark.second
        light != null -> light.second
        contrast(Color.Black, background) >= contrast(Color.White, background) -> Color.Black
        else -> Color.White
    }
}

fun color(
    paint: Paint,
    tokens: Tokens,
): Color =
    when (paint) {
        Paint.Foreground -> tokens.terminalForeground
        Paint.Background -> tokens.terminalBackground
        is Paint.Ansi -> tokens.ansi.getOrElse(paint.index.toInt()) { tokens.terminalForeground }
        is Paint.Rgb -> Color(0xFF000000 or paint.rgb.toLong())
    }
