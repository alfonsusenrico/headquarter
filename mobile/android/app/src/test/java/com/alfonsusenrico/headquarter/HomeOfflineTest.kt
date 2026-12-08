package com.alfonsusenrico.headquarter

import com.alfonsusenrico.headquarter.ui.CANT_REACH_MS
import com.alfonsusenrico.headquarter.ui.isBreathingLink
import com.alfonsusenrico.headquarter.ui.isOfflineWait
import com.alfonsusenrico.headquarter.ui.linkWord
import com.alfonsusenrico.headquarter.ui.movedFolderGuidance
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

    @Test
    fun breathingDotIsLimitedToActiveConnectingAndReconnecting() {
        val reconnecting = LinkStatus.Reconnecting(sinceMs = 1_000UL, attempts = 1u)
        assertTrue(isBreathingLink(LinkStatus.Connecting, offline = false))
        assertTrue(isBreathingLink(reconnecting, offline = false))
        assertFalse(isBreathingLink(reconnecting, offline = true))
        assertFalse(isBreathingLink(LinkStatus.Connected, offline = false))
        assertFalse(isBreathingLink(LinkStatus.Off, offline = false))
        assertFalse(isBreathingLink(LinkStatus.NoComputer, offline = false))
        assertFalse(isBreathingLink(LinkStatus.NotKnown, offline = false))
        assertFalse(isBreathingLink(LinkStatus.ComputerTooOld("0.5.0"), offline = false))
        assertFalse(isBreathingLink(LinkStatus.AppTooOld("0.7.0"), offline = false))
    }

    @Test
    fun movedFolderGuidanceDistinguishesClaudeFromRelocatableAgents() {
        val claude = movedFolderGuidance("claude", "api")
        assertTrue(claude.contains("Claude Code ties conversations"))
        val codex = movedFolderGuidance("codex", "api")
        assertTrue(codex.contains("hq resume --cwd"))
    }
}
