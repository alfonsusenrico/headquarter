package com.alfonsusenrico.headquarter

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AlertNotifierTest {
    @Test
    fun sessionTagScopesByComputerAndSession() {
        assertEquals("host-a:sess-1", AlertNotifier.sessionTag("host-a", "sess-1"))
    }

    @Test
    fun statusTitleUsesComputerNameWhenKnown() {
        assertEquals("Watching MacBook", AlertNotifier.statusTitle("MacBook"))
        assertEquals("Watching computer", AlertNotifier.statusTitle(null))
        assertEquals("Watching computer", AlertNotifier.statusTitle("   "))
    }

    @Test
    fun redactedBodyRevealsNoSessionContent() {
        assertEquals("A session needs your attention", AlertNotifier.redactedBody())
    }

    @Test
    fun backgroundWatchingRequiresAllFiveConditions() {
        assertTrue(
            AlertNotifier.shouldWatchInBackground(
                notificationsEnabled = true,
                hasPermission = true,
                isLastDevice = true,
                isLocked = false,
                hasComputer = true,
            ),
        )
        assertFalse(
            AlertNotifier.shouldWatchInBackground(
                notificationsEnabled = false,
                hasPermission = true,
                isLastDevice = true,
                isLocked = false,
                hasComputer = true,
            ),
        )
        assertFalse(
            AlertNotifier.shouldWatchInBackground(
                notificationsEnabled = true,
                hasPermission = false,
                isLastDevice = true,
                isLocked = false,
                hasComputer = true,
            ),
        )
        assertFalse(
            AlertNotifier.shouldWatchInBackground(
                notificationsEnabled = true,
                hasPermission = true,
                isLastDevice = false,
                isLocked = false,
                hasComputer = true,
            ),
        )
        assertFalse(
            AlertNotifier.shouldWatchInBackground(
                notificationsEnabled = true,
                hasPermission = true,
                isLastDevice = true,
                isLocked = true,
                hasComputer = true,
            ),
        )
        assertFalse(
            AlertNotifier.shouldWatchInBackground(
                notificationsEnabled = true,
                hasPermission = true,
                isLastDevice = true,
                isLocked = false,
                hasComputer = false,
            ),
        )
    }
}
