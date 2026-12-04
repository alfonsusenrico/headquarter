package com.alfonsusenrico.headquarter

import org.json.JSONException
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

/** A release newer than the app that carries an Android APK (add-android-app D10). */
data class NewerRelease(
    val version: String,
    val page: String,
)

object UpdateCheck {
    private const val LATEST = "https://api.github.com/repos/alfonsusenrico/headquarter/releases/latest"
    const val DAY_MS = 24L * 60 * 60 * 1000

    /** Asks GitHub for the latest release. Null when it is not newer or has no APK. */
    fun latest(installed: String): NewerRelease? {
        val connection = URL(LATEST).openConnection() as HttpURLConnection
        connection.connectTimeout = 10_000
        connection.readTimeout = 10_000
        connection.setRequestProperty("Accept", "application/vnd.github+json")
        return try {
            if (connection.responseCode != HttpURLConnection.HTTP_OK) return null
            newer(connection.inputStream.bufferedReader().readText(), installed)
        } finally {
            connection.disconnect()
        }
    }

    /** Reads GitHub's answer: the release when it is newer than [installed] and carries an APK. */
    fun newer(
        json: String,
        installed: String,
    ): NewerRelease? {
        val release =
            try {
                JSONObject(json)
            } catch (_: JSONException) {
                return null
            }
        val version = release.optString("tag_name").removePrefix("v")
        val page = release.optString("html_url")
        if (!page.startsWith("https://")) return null
        val assets = release.optJSONArray("assets") ?: return null
        val hasApk =
            (0 until assets.length()).any { index ->
                assets.optJSONObject(index)?.optString("name")?.endsWith(".apk") == true
            }
        if (!hasApk || !isNewer(version, installed)) return null
        return NewerRelease(version, page)
    }

    /**
     * Whether version `a` (such as 0.2.0) comes after `b` (including pre-releases like
     * `0.2.0-rc.1`). Anything unreadable is not newer.
     */
    fun isNewer(
        a: String,
        b: String,
    ): Boolean {
        val (leftBase, leftPre) = splitVersion(a) ?: return false
        val (rightBase, rightPre) = splitVersion(b) ?: return false
        for (index in 0 until maxOf(leftBase.size, rightBase.size)) {
            val difference = leftBase.getOrElse(index) { 0 } - rightBase.getOrElse(index) { 0 }
            if (difference != 0) return difference > 0
        }
        return when {
            leftPre == null && rightPre != null -> true
            leftPre != null && rightPre == null -> false
            leftPre != null && rightPre != null -> leftPre > rightPre
            else -> false
        }
    }

    private fun splitVersion(text: String): Pair<List<Int>, String?>? {
        val parts = text.trim().removePrefix("v").split("-", limit = 2)
        val numbers = parts[0].split(".").map { it.toIntOrNull() ?: return null }
        val pre = parts.getOrNull(1)?.takeIf { it.isNotEmpty() }
        return numbers to pre
    }
}
