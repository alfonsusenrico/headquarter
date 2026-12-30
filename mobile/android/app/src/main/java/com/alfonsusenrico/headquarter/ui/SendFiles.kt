package com.alfonsusenrico.headquarter.ui

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import uniffi.hq_mobile.FileException
import uniffi.hq_mobile.PickedDetails
import uniffi.hq_mobile.PickedFile
import uniffi.hq_mobile.SendReport
import uniffi.hq_mobile.Sending
import java.io.IOException
import java.io.InputStream

/** The most that go in one pick (send-files-from-phone D1). */
const val MAX_PICK = 10

private const val COUNT_BUFFER = 64 * 1024

/** A pick made for a session while the app was locked. */
class HeldPick(
    val session: String,
    val picked: List<Uri>,
    val images: Boolean,
)

/** What the banner says while a pick is on its way. */
fun sendingText(sending: Sending): String {
    val which = if (sending.count > 1u) "Sending ${sending.index} of ${sending.count}…" else "Sending…"
    // Nothing is known of its size until it is open.
    return if (sending.total > 0uL) "$which ${sending.sent * 100uL / sending.total}%" else which
}

/** What the owner should know about a finished pick, or null when all is well. */
fun sendProblem(
    report: SendReport,
    images: Boolean,
    leftOut: Boolean,
): String? {
    val noun = if (images) "image" else "file"
    val missing = report.count - report.arrived
    val problem =
        when {
            missing == 0u -> null
            report.count == 1u -> if (report.cancelled) null else report.reason ?: "The $noun didn't arrive"
            else -> "$missing of ${report.count} ${noun}s didn't arrive" + (report.reason?.let { ": $it" } ?: "")
        }
    val limit = if (leftOut) "Only the first $MAX_PICK were sent" else null
    return listOfNotNull(problem, limit).joinToString(". ").ifEmpty { null }
}

/** A photo, made one the agents read when its turn comes (D1). The computer names it. */
class PickedPhoto(
    private val context: Context,
    private val uri: Uri,
) : PickedFile {
    private var left: InputStream? = null

    @Synchronized
    override fun open(): PickedDetails =
        orUnreadable("The image couldn't be opened") {
            val bytes = prepareImage(context, uri)
            left = bytes.inputStream()
            PickedDetails(name = null, size = bytes.size.toULong())
        }

    @Synchronized
    override fun read(max: UInt): ByteArray = left?.readUpTo(max.toInt()) ?: ByteArray(0)

    @Synchronized
    override fun finished() {
        left = null
    }
}

/** Any other file, exactly as it is, read piece by piece and never kept on the phone (D6). */
class PickedDocument(
    private val context: Context,
    private val uri: Uri,
) : PickedFile {
    private var stream: InputStream? = null

    @Synchronized
    override fun open(): PickedDetails =
        orUnreadable("The file couldn't be opened") {
            val (name, size) = describe()
            val counted = size ?: opened().use(::count)
            stream = opened()
            PickedDetails(name = name, size = counted.toULong())
        }

    @Synchronized
    override fun read(max: UInt): ByteArray =
        orUnreadable("The file couldn't be read") { stream?.readUpTo(max.toInt()) ?: ByteArray(0) }

    @Synchronized
    override fun finished() {
        try {
            stream?.close()
        } catch (_: IOException) {
            // It was only read: nothing is lost.
        }
        stream = null
    }

    private fun opened(): InputStream = context.contentResolver.openInputStream(uri) ?: throw IOException("no stream")

    /** The file's name, and its size when its provider knows it. */
    private fun describe(): Pair<String, Long?> {
        val columns = arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
        return context.contentResolver.query(uri, columns, null, null, null)?.use { row ->
            if (!row.moveToFirst()) return@use null
            val name = row.getColumnIndex(OpenableColumns.DISPLAY_NAME)
            val size = row.getColumnIndex(OpenableColumns.SIZE)
            Pair(
                if (name >= 0) row.getString(name).orEmpty() else "",
                // Some providers say 0 when they do not know.
                if (size >= 0 && !row.isNull(size)) row.getLong(size).takeIf { it > 0 } else null,
            )
        } ?: Pair("", null)
    }
}

private fun count(stream: InputStream): Long {
    val buffer = ByteArray(COUNT_BUFFER)
    var total = 0L
    while (true) {
        val read = stream.read(buffer)
        if (read < 0) return total
        total += read
    }
}

/** The next [max] bytes, fewer only at the end. */
fun InputStream.readUpTo(max: Int): ByteArray {
    val bytes = ByteArray(max)
    var filled = 0
    while (filled < max) {
        val read = read(bytes, filled, max - filled)
        if (read < 0) break
        filled += read
    }
    return if (filled == max) bytes else bytes.copyOf(filled)
}

/** Runs [read], telling the core what the owner should read when it fails. */
private fun <T> orUnreadable(
    reason: String,
    read: () -> T,
): T =
    try {
        read()
    } catch (problem: ImageProblem) {
        throw FileException.Unreadable(problem.message ?: reason)
    } catch (_: IOException) {
        throw FileException.Unreadable(reason)
    } catch (_: SecurityException) {
        throw FileException.Unreadable(reason)
    }
