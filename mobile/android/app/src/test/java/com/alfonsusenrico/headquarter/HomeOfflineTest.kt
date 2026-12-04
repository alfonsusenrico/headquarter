package com.alfonsusenrico.headquarter

import com.alfonsusenrico.headquarter.ui.CANT_REACH_MS
import com.alfonsusenrico.headquarter.ui.isOfflineWait
import com.alfonsusenrico.headquarter.ui.linkWord
import com.alfonsusenrico.headquarter.ui.reconnectBannerText
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.hq_mobile.LinkStatus

class HomeOfflineTest {
    @Test
    fun offlineThresholdIsFortyFiveSeconds() {
        assertEquals(45_000L, CANT_REACH_MS)
        assertFalse(isOfflineWait(44_999L))
        assertTrue(isOfflineWait(45_000L))
    }

    @Test
    fun computerRowAndBannerSwitchToOfflineAfterThreshold() {
        val reconnecting = LinkStatus.Reconnecting(sinceMs = 1_000UL, attempts = 2u)
        assertEquals("reconnecting…", linkWord(reconnecting, offline = false))
        assertEquals("offline", linkWord(reconnecting, offline = true))
        assertEquals("connected", linkWord(LinkStatus.Connected, offline = true))

        assertEquals(
            "Reconnecting to MacBook… · 5m",
            reconnectBannerText("MacBook", offline = false, age = "5m"),
        )
        assertEquals(
            "MacBook is offline · 5m",
            reconnectBannerText("MacBook", offline = true, age = "5m"),
        )
        assertEquals(
            "MacBook is offline",
            reconnectBannerText("MacBook", offline = true, age = null),
        )
    }
}
