package io.github.bluekvm

import org.junit.Assert.assertEquals
import org.junit.Test

class I18nTest {
    @Test fun languageSelectionDoesNotChangeKeyboardSettings() {
        val original = Options()
        assertEquals("en", languageFor("unknown").code)
        assertEquals(11, appLanguages.map { it.code }.distinct().size)
        for (language in appLanguages) {
            val next = original.copy(language = language.code)
            assertEquals(language, languageFor(next.language))
            assertEquals(original.macLayouts, next.macLayouts)
        }
    }

    @Test fun deviceNamesAreNotInterpretedAsPlaceholders() {
        assertEquals("Mac {1} — 12", tr("{0} — {1}", "Mac {1}", 12))
        assertEquals("2/1", tr("{1}/{0}", 1, 2))
    }
}
