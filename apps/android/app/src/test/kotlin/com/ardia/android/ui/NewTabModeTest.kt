package com.ardia.android.ui

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Test

class NewTabModeTest {
    @Test
    fun onlyScreensNamedByTheModeOpenANewTabInTheCurrentMode() {
        val ui = File("src/main/kotlin/com/ardia/android/ui")
        val current = Regex("""browser(::newTab\b|\.newTab\(\))""")
        val users = ui.walkTopDown().filter { it.extension == "kt" && current.containsMatchIn(it.readText()) }.map { it.name }.toSortedSet()
        assertEquals(sortedSetOf("StartCustomization.kt", "StartScreen.kt", "TabDeck.kt"), users)
    }
}
