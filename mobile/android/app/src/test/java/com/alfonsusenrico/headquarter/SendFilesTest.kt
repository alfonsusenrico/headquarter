package com.alfonsusenrico.headquarter

import com.alfonsusenrico.headquarter.ui.readUpTo
import com.alfonsusenrico.headquarter.ui.sendProblem
import com.alfonsusenrico.headquarter.ui.sendingText
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import uniffi.hq_mobile.SendReport
import uniffi.hq_mobile.Sending
import java.io.InputStream

class SendFilesTest {
    private fun report(
        count: Int,
        arrived: Int,
        reason: String? = null,
        cancelled: Boolean = false,
    ) = SendReport(count.toUInt(), arrived.toUInt(), reason, cancelled)

    @Test
    fun theBannerSaysWhichOneIsGoing() {
        assertEquals("Sending 2 of 5… 40%", sendingText(Sending(2u, 5u, 1u, 40uL, 100uL)))
        assertEquals("Sending… 0%", sendingText(Sending(1u, 1u, 0u, 0uL, 100uL)))
        assertEquals("not open yet", "Sending 1 of 2…", sendingText(Sending(1u, 2u, 0u, 0uL, 0uL)))
    }

    @Test
    fun onlyProblemsAreTold() {
        assertNull(sendProblem(report(5, 5), images = false, leftOut = false))
        assertEquals("The image didn't arrive", sendProblem(report(1, 0), images = true, leftOut = false))
        assertEquals("Too big", sendProblem(report(1, 0, "Too big"), images = false, leftOut = false))
        assertNull(sendProblem(report(1, 0, cancelled = true), images = false, leftOut = false))
        assertEquals("2 of 5 files didn't arrive", sendProblem(report(5, 3), images = false, leftOut = false))
        assertEquals(
            "1 of 5 images didn't arrive: Too big",
            sendProblem(report(5, 4, "Too big"), images = true, leftOut = false),
        )
        assertEquals("Only the first 10 were sent", sendProblem(report(10, 10), images = false, leftOut = true))
    }

    @Test
    fun aPieceIsFullUntilTheEnd() {
        // A stream from the cloud gives a few bytes at a time.
        val slow =
            object : InputStream() {
                private var next = 0

                override fun read(): Int = if (next < 7) next++ else -1

                override fun read(
                    bytes: ByteArray,
                    offset: Int,
                    length: Int,
                ): Int {
                    val byte = read()
                    if (byte < 0) return -1
                    bytes[offset] = byte.toByte()
                    return 1
                }
            }
        assertArrayEquals(byteArrayOf(0, 1, 2, 3, 4), slow.readUpTo(5))
        assertArrayEquals(byteArrayOf(5, 6), slow.readUpTo(5))
        assertArrayEquals(ByteArray(0), slow.readUpTo(5))
    }
}
