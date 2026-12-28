package io.github.bluekvm

import android.os.Build
import io.github.bluekvm.audio.SoundState
import io.github.bluekvm.link.LinkState
import io.github.bluekvm.link.Transport
import io.github.bluekvm.video.VideoState
import java.util.Locale

/** The settings screen may show names and detailed errors. Only fixed labels and metrics leave it. */
internal fun diagnosticReport(
    options: Options,
    transport: Transport?,
    link: LinkState,
    video: VideoState,
    sound: SoundState,
    log: DiagnosticLog = Log,
): String = buildString {
    appendLine("bluekvm ${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE}, ${BuildConfig.BUILD_TYPE})")
    appendLine("Android API ${Build.VERSION.SDK_INT}")
    append("Bluetooth: ${link.diagnosticStatus()}, transport ${transport?.title ?: "none"}")
    appendLine(", selected ${options.transport?.title ?: "automatic"}")
    appendLine("Control: ${options.mode.title}, floating keyboard ${options.floatingKeyboard}")
    appendLine("Video requested: ${options.videoWidth}x${options.videoHeight} @ ${options.videoFps} fps")
    appendLine("Video: ${video.diagnosticStatus()}")
    append("Audio: ${sound.diagnosticStatus()}, enabled ${options.sound}")
    val errors = log.failureSummary()
    if (errors.isNotEmpty()) append("\nFailures since app start:\n$errors")
}

/** Shared with the connection log. Never interpolate a LinkState or its free-form fields. */
internal fun LinkState.diagnosticStatus(): String = when (this) {
    LinkState.Connecting -> "connecting"
    is LinkState.Connected -> "connected"
    is LinkState.LeRestored -> "LE input awaiting confirmation"
    LinkState.LeNotDetected -> "LE transport not confirmed"
    LinkState.LeUnavailable -> "LE input unavailable"
    is LinkState.Lost -> if (macReconnects) "waiting for reconnect" else "disconnected"
    LinkState.BluetoothOff -> "off"
    LinkState.NoAdapter -> "no adapter"
    LinkState.NoPermission -> "permission required"
    is LinkState.Unsupported -> "unsupported"
    LinkState.NotPaired -> "not paired"
    is LinkState.Pairing -> "pairing"
    is LinkState.Error -> "error"
}

private fun VideoState.diagnosticStatus(): String = when (this) {
    VideoState.NoCard -> "no card"
    is VideoState.NeedPermission -> "permission required"
    is VideoState.Opening -> "opening"
    is VideoState.Streaming -> "streaming ${width}x$height, capture $fps fps, displayed $shown fps, " +
        "decode ${"%.1f".format(Locale.ROOT, decodeMs)} ms"
    is VideoState.NoSignal -> "no signal"
    is VideoState.MacScreenOff -> "display asleep"
    is VideoState.Failed -> "failed"
}

private fun SoundState.diagnosticStatus(): String = when (this) {
    SoundState.Off -> "off"
    SoundState.NoPermission -> "permission required"
    SoundState.NoCard -> "no card"
    is SoundState.NoInput -> "no input"
    SoundState.Sleeping -> "sleeping"
    is SoundState.Listening -> "listening"
    is SoundState.Failed -> "failed"
}
