package io.github.bluekvm

import android.os.Build
import io.github.bluekvm.audio.SoundState
import io.github.bluekvm.hid.KeyboardState
import io.github.bluekvm.hid.mouseReport
import io.github.bluekvm.input.Mode
import io.github.bluekvm.link.LinkState
import io.github.bluekvm.link.ReportSender
import io.github.bluekvm.link.Transport
import io.github.bluekvm.ui.traceTestReport
import io.github.bluekvm.video.VideoState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

class DiagnosticReportTest {
    private val messages = mutableListOf<String>()
    private val log = DiagnosticLog { _, message -> messages.add(message) }
    private val markers = listOf("Synthetic Owner’s Mac", "02:00:00:AA:BB:CC", "/dev/bus/usb/111/222", "SN-TEST-42", "type:secret")
    private val privateText = markers.joinToString("\n")

    private fun assertPrivateDataAbsent(text: String) {
        for (marker in markers) assertFalse(marker in text)
    }

    @Test fun copiedReportContainsOnlySelectedFields() {
        val options = Options(
            classicMac = "02:00:00:AA:BB:CC", leMac = "02:00:00:DD:EE:FF", macName = privateText,
            language = privateText, macLayouts = privateText to privateText, keyboardType = privateText,
            mode = Mode.Touch, videoWidth = 1920, videoHeight = 1080, videoFps = 60, floatingKeyboard = true,
        )
        // Even an explicit test trace or a future free-form warning must stay out of the clipboard.
        log.i(privateText)
        log.d("test report: ${KeyboardState(2, mutableListOf(4)).report().hex()}")
        log.w(privateText)
        val report = diagnosticReport(
            options, Transport.Le, LinkState.Connected(privateText, 987654321L),
            VideoState.Streaming(privateText, 1280, 720, 30, 28, 1.25f), SoundState.Listening(privateText), log,
        )
        assertEquals(
            """
            bluekvm ${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE}, ${BuildConfig.BUILD_TYPE})
            Android API ${Build.VERSION.SDK_INT}
            Bluetooth: connected, transport Bluetooth LE, selected automatic
            Control: Touch, floating keyboard true
            Video requested: 1920x1080 @ 60 fps
            Video: streaming 1280x720, capture 30 fps, displayed 28 fps, decode 1.3 ms
            Audio: listening, enabled true
            """.trimIndent(),
            report,
        )
    }

    @Test fun reportDistinguishesUnconfirmedAndUnavailableInput() {
        for ((state, label) in listOf(
            LinkState.LeRestored() to "LE input awaiting confirmation",
            LinkState.LeNotDetected to "LE transport not confirmed",
            LinkState.LeUnavailable to "LE input unavailable",
        )) {
            val report = diagnosticReport(Options(macName = privateText), Transport.Le, state, VideoState.NoCard, SoundState.Off, log)
            assertTrue(report.contains("Bluetooth: $label, transport Bluetooth LE"))
            assertPrivateDataAbsent(report)
        }
    }

    @Test fun namesAndErrorDetailsStayOnScreen() {
        val links = listOf(
            LinkState.Connected(privateText, 1234), LinkState.Lost(privateText, true),
            LinkState.Unsupported(privateText), LinkState.Error(privateText),
        )
        val videos = listOf(
            VideoState.NeedPermission(privateText), VideoState.Opening(privateText), VideoState.NoSignal(privateText),
            VideoState.MacScreenOff(privateText), VideoState.Failed(privateText, privateText),
        )
        val sounds = listOf(SoundState.NoInput(privateText), SoundState.Listening(privateText), SoundState.Failed(privateText))
        val sender = ReportSender("test", log) { true }
        try {
            for (link in links) {
                sender.set(link)
                assertEquals(link, sender.state.value)
                for (video in videos) for (sound in sounds) {
                    val report = diagnosticReport(Options(), null, link, video, sound, log)
                    assertPrivateDataAbsent(report)
                }
            }
        } finally {
            sender.close()
        }
        assertEquals(
            listOf("connection: connected", "connection: waiting for reconnect", "connection: unsupported", "connection: error"),
            messages,
        )
    }

    @Test fun shareOnlyCountsAndLastStatusOrExceptionCategory() {
        val cause = SecurityException(privateText, IllegalStateException(privateText))
        cause.addSuppressed(IllegalArgumentException(privateText))
        log.failure(Failure.AudioService, cause = cause)
        log.failure(Failure.UsbOpen, cause = object : RuntimeException(privateText) {
            override fun toString(): String = error("do not stringify exceptions")
        })
        log.failure(Failure.VideoStart, code = -7)
        log.failure(Failure.VideoStart, code = -11)
        assertEquals("Background audio denied (total 1, last SecurityException)", messages.first())
        messages.forEach(::assertPrivateDataAbsent)
        val report = diagnosticReport(
            Options(), Transport.Classic, LinkState.Error(privateText),
            VideoState.Failed(privateText, privateText), SoundState.Failed(privateText), log,
        )
        assertTrue(report.contains("Bluetooth: error"))
        assertTrue(report.contains("Video: failed"))
        assertTrue(report.contains("Audio: failed"))
        assertPrivateDataAbsent(report)
        assertEquals(
            """
            Background audio denied: 1, last SecurityException
            USB open failed: 1, last other exception
            UVC stream start failed: 2, last code -11
            """.trimIndent(),
            report.substringAfter("Failures since app start:\n"),
        )
    }

    @Test fun deliveryFailuresNeverLogKeystrokesOrCoordinates() {
        val keyboard = KeyboardState(2, mutableListOf(4, 5, 6)).report()
        val mouse = mouseReport(3, 12345, 23456, -4, 1)
        assertEquals("HID report", keyboard.toString())
        assertEquals("HID report", mouse.toString())
        val done = CountDownLatch(1)
        var attempts = 0
        val sender = ReportSender("test", log) { report ->
            when (report) {
                keyboard -> {
                    attempts++
                    false
                }
                mouse -> throw SecurityException("$privateText ${report.hex()}")
                else -> {
                    done.countDown()
                    true
                }
            }
        }
        try {
            sender.set(LinkState.Connected(privateText, 1234))
            sender.send(keyboard)
            sender.send(mouse)
            sender.send(KeyboardState().report())
            assertTrue("Sender must continue after a platform exception", done.await(5, TimeUnit.SECONDS))
        } finally {
            sender.close()
        }
        assertEquals(4, attempts)
        assertEquals(listOf("connection: connected", "HID report failed (total 1)"), messages)
        assertEquals("HID report failed: 2, last SecurityException", log.failureSummary())
    }

    @Test fun repetitiveFailuresAreCountedWithoutLoggingEveryEvent() {
        repeat(101) { log.failure(Failure.BleNotification, code = it) }
        assertEquals(3, messages.size)
        assertEquals("BLE notification rejected: 101, last code 100", log.failureSummary())
    }

    @Test fun explicitInputTraceRequiresDedicatedBuildAndNeverEntersReport() {
        val before = diagnosticReport(Options(), null, LinkState.Connecting, VideoState.NoCard, SoundState.Off, log)
        log.traceTestReport(KeyboardState(2, mutableListOf(4)).report())
        log.traceTestReport(mouseReport(1, 0, 32767))
        if (BuildConfig.DEBUG && BuildConfig.TEST_INPUT) {
            assertEquals(
                listOf("report: keyboard modifiers 02 keys 04", "report: mouse buttons 1 x 0% y 100% wheel 0 pan 0"),
                messages,
            )
        } else {
            assertTrue(messages.isEmpty())
        }
        assertEquals(before, diagnosticReport(Options(), null, LinkState.Connecting, VideoState.NoCard, SoundState.Off, log))
    }
}
