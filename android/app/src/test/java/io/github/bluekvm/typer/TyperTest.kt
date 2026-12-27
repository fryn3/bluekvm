package io.github.bluekvm.typer

import io.github.bluekvm.hid.KeyboardState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Match the desktop typing tests in bluekvm/src/typer.rs. */
class TyperTest {
    private fun label(usage: Int): Char = LABELS[USAGES.indexOf(usage)]

    /** Format report sequences as modifiers and ABC labels for tests. */
    private fun keys(plan: Plan): String {
        val out = mutableListOf<String>()
        var held = 0
        for (step in plan.steps) {
            val b = step.report.bytes.map { it.toInt() and 0xFF }
            val modifiers = b[1]
            val key = b[3]
            assertTrue("Two keys pressed at once", b.drop(4).all { it == 0 })
            if (key != 0 && held == 0) {
                val s = StringBuilder()
                for ((m, sym) in listOf(CTRL to '⌃', OPTION to '⌥', SHIFT to '⇧')) if (modifiers and m != 0) s.append(sym)
                s.append(
                    when (key) {
                        SPACE -> '␣'
                        RETURN -> '⏎'
                        TAB -> '⇥'
                        else -> label(key)
                    }
                )
                out.add(s.toString())
            }
            held = key
        }
        return out.joinToString(" ")
    }

    /** Replay the generated reports assuming Control + Space switches between the specified layouts. */
    private fun replay(plan: Plan, layouts: List<Layout>, keyboardType: String, endOn: Int = 0): String {
        val text = StringBuilder()
        var on = 0
        var held = 0
        var dead: Dead? = null
        for (step in plan.steps) {
            val b = step.report.bytes.map { it.toInt() and 0xFF }
            val modifiers = b[1]
            var key = b[3]
            val down = key != 0 && held == 0
            held = key
            if (!down) continue
            key = when {
                key == GRAVE && keyboardType == "iso" -> ISO_KEY
                key == ISO_KEY && keyboardType == "iso" -> GRAVE
                else -> key
            }
            val layout = layouts[on]
            fun onKey(chars: IntArray, keys: String): Int = chars[keys.indexOf(label(key))]
            val c: Int = when {
                modifiers == CTRL && key == SPACE -> {
                    on = 1 - on
                    continue
                }
                modifiers == 0 && key == SPACE -> ' '.code
                modifiers == 0 && key == RETURN -> '\n'.code
                modifiers == 0 && key == TAB -> '\t'.code
                modifiers == 0 -> onKey(layout.plain, LABELS)
                modifiers == SHIFT -> onKey(layout.shift, LABELS)
                modifiers == OPTION -> {
                    val d = layout.dead.firstOrNull { it.key == label(key) }
                    if (d != null) {
                        dead = d
                        continue
                    }
                    onKey(layout.option.first, layout.option.second)
                }
                else -> onKey(layout.optionShift.first, layout.optionShift.second)
            }
            val d = dead
            dead = null
            if (d != null) text.appendCodePoint(d.results[d.letters.indexOf(c)]) else text.appendCodePoint(c)
        }
        assertEquals("Unexpected Mac layout", endOn, on)
        return text.toString()
    }

    @Test
    fun english() {
        val p = plan("Hi, you!", ABC, RUSSIAN_PC, "ansi")
        assertEquals("⇧h i , ␣ y o u ⇧1", keys(p))
        assertEquals(listOf(0, 0, 8), listOf(p.switches, p.skipped.size, p.total))
    }

    @Test
    fun russian() {
        assertEquals("⇧g h b d t n ⇧/ ␣ ` ; b r /", keys(plan("Привет, ёжик.", RUSSIAN_PC, ABC, "ansi")))
        assertEquals("⌃␣ [ ⌃␣ j r ⌃␣ ] ⌃␣", keys(plan("[ок]", RUSSIAN_PC, ABC, "ansi")))
        assertEquals("⇧g h b d t n ⇧6 ␣ \\ ; b r ⇧7", keys(plan("Привет, ёжик.", RUSSIAN, ABC, "ansi")))
    }

    @Test
    fun mixed() {
        val p = plan("Hello, мир! ok", ABC, RUSSIAN_PC, "ansi")
        assertEquals("⇧h e l l o , ␣ ⌃␣ v b h ⇧1 ␣ ⌃␣ o k", keys(p))
        assertEquals(2, p.switches)
        val q = plan("Привет, world", RUSSIAN_PC, ABC, "ansi")
        assertEquals("⇧g h b d t n ⇧/ ␣ ⌃␣ w o r l d ⌃␣", keys(q))
        assertEquals(2, q.switches)
    }

    @Test
    fun optionSymbols() {
        assertEquals(
            "⌥⇧- ␣ ⌥- ␣ ⌥; ␣ ⌥\\ ␣ ⌥⇧\\ ␣ ⌥[ ␣ ⌥⇧[ ␣ ⌥] ␣ ⌥⇧]",
            keys(plan("— – … « » “ ” ‘ ’", ABC, null, "ansi")),
        )
        assertEquals("⌥] ⇧` k r b ␣ ⌥⇧- ␣ g f k r b ⌥g ⌥⇧]", keys(plan("«Ёлки — палки…»", RUSSIAN_PC, ABC, "ansi")))
        val p = plan("«Ёлки — палки…»", RUSSIAN, ABC, "ansi")
        assertEquals("⌥⇧= ⇧\\ k r b ␣ ⌥⇧- ␣ g f k r b ⌥; ⌥=", keys(p))
        assertEquals(0, p.switches)
    }

    @Test
    fun deadKeys() {
        assertEquals("c a f ⌥e e ␣ ⇧m ⌥u u l l e r", keys(plan("café Müller", ABC, null, "ansi")))
    }

    @Test
    fun returnTabAndSpaces() {
        assertEquals("a ⇥ b ⏎ c ⏎ d ⏎", keys(plan("a\tb\r\nc\rd\n", ABC, null, "ansi")))
        val p = plan("a b​c­d", ABC, null, "ansi")
        assertEquals("a ␣ b c d", keys(p))
        assertTrue(p.skipped.isEmpty())
    }

    @Test
    fun skipped() {
        val p = plan("ok ✓ 😀 ₽ ✓", ABC, RUSSIAN_PC, "ansi")
        assertEquals(cps("✓😀₽").toList(), p.skipped)
        assertEquals("o k ␣ ␣ ␣ ␣", keys(p))
        val q = plan("мир ok", ABC, null, "ansi")
        assertEquals(cps("мир").toList(), q.skipped)
        assertEquals("␣ o k", keys(q))
        assertEquals(0, q.switches)
    }

    @Test
    fun isoSwapsGrave() {
        fun usages(text: String, layout: Layout, kt: String) =
            plan(text, layout, null, kt).steps.map { it.report.bytes[3].toInt() and 0xFF }.filter { it != 0 }
        assertEquals(listOf(GRAVE), usages("ё", RUSSIAN_PC, "ansi"))
        assertEquals(listOf(GRAVE), usages("ё", RUSSIAN_PC, "jis"))
        assertEquals(listOf(ISO_KEY), usages("ё", RUSSIAN_PC, "iso"))
        assertEquals(listOf(0x33), usages("Ж", RUSSIAN_PC, "iso"))
        assertEquals(listOf(GRAVE), usages("`", ABC, "ansi"))
        assertEquals(listOf(ISO_KEY), usages("`", ABC, "iso"))
    }

    @Test
    fun reportsAndPauses() {
        fun report(modifiers: Int, key: Int) =
            KeyboardState(modifiers).also { if (key != 0) it.press(key) }.report()
        val p = plan("Aж", ABC, RUSSIAN_PC, "ansi")
        fun switch(done: Int) = listOf(
            Step(report(CTRL, 0), Pause.Hold, done),
            Step(report(CTRL, SPACE), Pause.Hold, done),
            Step(report(CTRL, 0), Pause.Hold, done),
            Step(report(0, 0), Pause.Settle, done),
        )
        val expected = mutableListOf(
            Step(report(SHIFT, 0), Pause.Key, 1),
            Step(report(SHIFT, 0x04), Pause.Key, 1),
            Step(report(SHIFT, 0), Pause.Key, 1),
        )
        expected += switch(1)
        expected += listOf(Step(report(0, 0x33), Pause.Key, 2), Step(report(0, 0), Pause.Key, 2))
        expected += switch(2)
        assertEquals(expected, p.steps)
        assertEquals(5L * 8 + 6 * 100 + 2 * 300, p.durationMs(Speed.Normal))
        assertEquals(5L * 30 + 6 * 100 + 2 * 600, p.durationMs(Speed.Slow))
    }

    @Test
    fun returnAtTheEnd() {
        val p = plan("мир", ABC, RUSSIAN_PC, "ansi")
        p.pressReturn()
        assertEquals("⌃␣ v b h ⌃␣ ⏎", keys(p))
        assertEquals("мир\n", replay(p, listOf(ABC, RUSSIAN_PC), "ansi"))
        val last = p.steps.last()
        assertEquals(KeyboardState().report(), last.report)
        assertEquals(3, last.done)
    }

    @Test
    fun stopAnywhere() {
        val texts = listOf("Hello, мир! ok", "Привет, world", "café — «ёлки»", "Aж")
        for ((a, b) in listOf(ABC to RUSSIAN_PC, RUSSIAN to ABC)) {
            for (text in texts) {
                val full = plan(text, a, b, "iso")
                for (sent in 0..full.steps.size) {
                    val p = plan(text, a, b, "iso")
                    p.stop(sent)
                    val what = "$text, ${a.id} → ${b.id}, after $sent"
                    val n = minOf(sent, p.steps.size)
                    assertEquals("$what: preserve sent prefix", full.steps.subList(0, sent), p.steps.subList(0, n))
                    val typed = replay(p, listOf(a, b), "iso")
                    assertTrue("$what: $typed", text.startsWith(typed))
                    p.steps.lastOrNull()?.let { assertEquals("$what: keys still pressed", KeyboardState().report(), it.report) }
                    assertTrue("$what: tail", p.steps.size <= sent + 3 + 1 + 4)
                }
                val p = plan(text, a, b, "iso")
                p.stop(full.steps.size)
                assertEquals(full.steps, p.steps)
            }
        }
        val p = plan("мир", ABC, RUSSIAN_PC, "ansi")
        p.stop(2)
        assertEquals("⌃␣ ⌃␣", keys(p))
        assertEquals(2, p.steps.count { it.pause == Pause.Settle })
    }

    @Test
    fun macTypesTheSame() {
        val texts = listOf(
            "Hello, world!",
            "Привет, мир! Ёлка, ёж.",
            "Сборка готова: https://ci.example.com/b/4182 — проверь, пожалуйста.",
            "«Ёлочки», „лапки“, ‘одиночные’ и “английские” — с тире – и многоточием…",
            "café, naïve, Ångström, Ñandú, Übermäßig",
            "[]{}<>@#\$%^&*()_+-=|\\/?.,;:'\"`~№",
            "a\tb\nc",
            "Mixed: тест test тест, 2+2=4.",
        )
        for (kt in listOf("ansi", "iso")) {
            for ((a, b) in listOf(ABC to RUSSIAN_PC, RUSSIAN_PC to ABC, ABC to RUSSIAN, RUSSIAN to ABC)) {
                for (text in texts) {
                    val p = plan(text, a, b, kt)
                    val what = "$text: ${a.id} → ${b.id}, $kt"
                    assertTrue("$what: ${p.skipped}", p.skipped.isEmpty())
                    assertEquals(what, text, replay(p, listOf(a, b), kt))
                    assertTrue(what, p.steps.zipWithNext().all { (x, y) -> x.done <= y.done })
                    val last = p.steps.last()
                    assertEquals(what, KeyboardState().report(), last.report)
                    assertEquals(what, p.total, last.done)
                }
            }
        }
    }

    /** Without restoration the on-screen keyboard keeps the source used for the last character. */
    @Test
    fun liveTypingKeepsLayout() {
        val p = plan("ok мир", ABC, RUSSIAN_PC, "ansi", restore = false)
        assertEquals("o k ␣ ⌃␣ v b h", keys(p))
        assertEquals(1, p.endLayout)
        assertEquals("ok мир", replay(p, listOf(ABC, RUSSIAN_PC), "ansi", endOn = 1))
        val q = plan("да", ABC, RUSSIAN_PC, "ansi", restore = false)
        assertEquals(1, q.endLayout)
        assertEquals(0, plan("ok", ABC, RUSSIAN_PC, "ansi", restore = false).endLayout)
    }

    @Test
    fun tables() {
        assertEquals(USAGES.size, LABELS.length)
        for (l in LAYOUTS) {
            assertEquals(l.id, USAGES.size, l.plain.size)
            assertEquals(l.id, USAGES.size, l.shift.size)
            for ((chars, ks) in listOf(l.option, l.optionShift)) {
                assertEquals(l.id, chars.size, ks.length)
                ks.forEachIndexed { i, k -> assertTrue("${l.id}: $k", keyOf(k) != null && k !in ks.substring(i + 1)) }
            }
            for (d in l.dead) {
                assertTrue("${l.id}: ${d.key}", keyOf(d.key) != null && d.key !in l.option.second)
                assertEquals(d.letters.size, d.results.size)
                assertTrue(d.letters.all { c -> l.find(c)?.second == null })
            }
        }
        assertEquals("Russian – PC", layout("russian_pc")?.name)
        assertEquals(null, layout("dvorak"))
    }
}
