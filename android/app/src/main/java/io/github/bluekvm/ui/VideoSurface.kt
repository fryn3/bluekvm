// TextureView displays native capture frames and handles transformed Mac input.
package io.github.bluekvm.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Matrix
import android.graphics.SurfaceTexture
import android.os.SystemClock
import android.text.InputType
import android.view.HapticFeedbackConstants
import android.view.KeyEvent
import android.view.Surface
import android.view.TextureView
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.widget.FrameLayout
import androidx.compose.ui.input.pointer.PointerButtons
import androidx.compose.ui.input.pointer.PointerEvent
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.PointerInputChange
import androidx.compose.ui.input.pointer.PointerType
import androidx.compose.ui.input.pointer.isPrimaryPressed
import androidx.compose.ui.input.pointer.isSecondaryPressed
import androidx.compose.ui.input.pointer.isTertiaryPressed
import io.github.bluekvm.Kvm
import io.github.bluekvm.hid.BUTTON_LEFT
import io.github.bluekvm.hid.BUTTON_MIDDLE
import io.github.bluekvm.hid.BUTTON_RIGHT
import io.github.bluekvm.input.Action
import io.github.bluekvm.input.Gestures
import io.github.bluekvm.input.Viewport
import io.github.bluekvm.link.acceptsInput
import io.github.bluekvm.link.inputSession

@SuppressLint("ViewConstructor")
class VideoSurface(context: Context, private val kvm: Kvm) : FrameLayout(context) {
    private val texture = TextureView(context)
    val viewport = Viewport()
    val gestures = Gestures(resources.displayMetrics.density, viewport)
    private var videoW = 1920
    private var videoH = 1080
    var onKeyboardToggle: () -> Unit = {}
    /** A disconnected Classic link can reconnect and wake the Mac on touch. */
    var onTouchWhileOffline: () -> Unit = {}
    /** Update the fit action when zoom changes. */
    var onZoom: (Boolean) -> Unit = {}

    private val inputSession get() = kvm.linkState.value.takeIf { it.acceptsInput }?.inputSession
    private val longPress = Runnable {
        syncInputSession()
        dispatch(gestures.tick(SystemClock.uptimeMillis()))
    }

    init {
        addView(texture, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        texture.isOpaque = true
        texture.surfaceTextureListener = object : TextureView.SurfaceTextureListener {
            override fun onSurfaceTextureAvailable(st: SurfaceTexture, w: Int, h: Int) {
                st.setDefaultBufferSize(videoW, videoH)
                kvm.capture.setSurface(Surface(st))
            }

            override fun onSurfaceTextureSizeChanged(st: SurfaceTexture, w: Int, h: Int) {}
            override fun onSurfaceTextureDestroyed(st: SurfaceTexture): Boolean {
                kvm.capture.setSurface(null)
                return true
            }

            override fun onSurfaceTextureUpdated(st: SurfaceTexture) {}
        }
        isFocusable = true
        isFocusableInTouchMode = true
    }

    fun setVideoSize(w: Int, h: Int) {
        if (w <= 0 || h <= 0 || (w == videoW && h == videoH)) return
        videoW = w
        videoH = h
        texture.surfaceTexture?.setDefaultBufferSize(w, h)
        relayout()
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        relayout()
    }

    private fun relayout() {
        viewport.layout(width.toFloat(), height.toFloat(), videoW.toFloat() / videoH)
        applyMatrix()
    }

    /** Map the video texture to the scaled and translated viewport. */
    fun applyMatrix() {
        if (width == 0 || height == 0) return
        val m = Matrix()
        m.setScale(viewport.width / width, viewport.height / height)
        m.postTranslate(viewport.offX, viewport.offY)
        texture.setTransform(m)
        texture.invalidate()
        onZoom(viewport.zoomed)
    }

    fun resetZoom() {
        viewport.reset()
        applyMatrix()
    }

    // Pointer handling

    /** A timer or pointer event can arrive before Compose observes a reconnect. */
    internal fun syncInputSession() {
        if (gestures.cancelIfSessionChanged(inputSession)) removeCallbacks(longPress)
    }

    private fun cancelGestures() {
        removeCallbacks(longPress)
        if (!gestures.cancelIfSessionChanged(inputSession)) dispatch(gestures.cancel())
    }

    override fun onWindowFocusChanged(hasWindowFocus: Boolean) {
        super.onWindowFocusChanged(hasWindowFocus)
        if (!hasWindowFocus) cancelGestures()
    }

    override fun onDetachedFromWindow() {
        cancelGestures()
        super.onDetachedFromWindow()
    }

    /**
     * Compose forwards pointer events from the layer above this view so keyboard touches can be routed
     * separately.
     */
    fun onPointers(e: PointerEvent) {
        val first = e.changes.firstOrNull() ?: return
        if (hasWindowFocus()) {
            syncInputSession()
            if (first.type == PointerType.Mouse) mouse(e, first) else touches(e, first.uptimeMillis)
        }
        e.changes.forEach { it.consume() }
    }

    private fun touches(e: PointerEvent, t: Long) {
        val out = mutableListOf<Action>()
        if (e.motionEvent == null) {
            out += gestures.cancel() // A gesture claimed by the window can arrive without a native MotionEvent.
        } else {
            for (c in e.changes) {
                if (!c.pressed || c.previousPressed) continue
                if (inputSession == null) onTouchWhileOffline()
                out += gestures.down(c.id.value.toInt(), c.position.x, c.position.y, t)
            }
            if (e.changes.any { it.pressed && it.previousPressed && it.position != it.previousPosition }) {
                out += gestures.move(e.changes.filter { it.pressed }.associate { it.id.value.toInt() to (it.position.x to it.position.y) }, t)
            }
            for (c in e.changes) {
                if (!c.pressed && c.previousPressed) out += gestures.up(c.id.value.toInt(), c.position.x, c.position.y, t)
            }
        }
        dispatch(out)
        removeCallbacks(longPress)
        gestures.longPressAt?.let { at -> postDelayed(longPress, (at - SystemClock.uptimeMillis()).coerceAtLeast(0)) }
    }

    private fun dispatch(actions: List<Action>) {
        var viewChanged = false
        for (a in actions) {
            when (a) {
                is Action.Zoom -> { viewport.zoom(a.factor, a.fx, a.fy); viewChanged = true }
                is Action.Pan -> { viewport.pan(a.dx, a.dy); viewChanged = true }
                is Action.Keyboard -> onKeyboardToggle()
                is Action.Haptic -> performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
                is Action.MacSwipe -> kvm.input.swipe(a.swipe)
                is Action.Move -> {
                    kvm.input.apply(a)
                    // Pan the zoomed image to follow the pointer.
                    if (gestures.mode == io.github.bluekvm.input.Mode.Trackpad) {
                        viewport.follow(a.x, a.y, 48 * resources.displayMetrics.density)
                        viewChanged = true
                    }
                }
                else -> kvm.input.apply(a)
            }
        }
        if (viewChanged) applyMatrix()
    }

    /** Map an attached mouse to the corresponding Mac image position. */
    private fun mouse(e: PointerEvent, c: PointerInputChange) {
        when (e.type) {
            PointerEventType.Exit -> return
            PointerEventType.Scroll -> {
                kvm.input.apply(Action.Scroll(Math.round(-c.scrollDelta.y), Math.round(c.scrollDelta.x)))
                return
            }
        }
        val (x, y) = viewport.toMac(c.position.x, c.position.y)
        kvm.input.apply(Action.Move(x, y))
        mouseButtonAction(e.type, e.buttons)?.let(kvm.input::apply)
    }

    // On-screen keyboard

    override fun onCheckIsTextEditor() = true

    override fun onCreateInputConnection(info: EditorInfo): InputConnection {
        // Disable suggestions, autocorrection and full-screen landscape editing.
        info.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD or
            InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        info.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_FLAG_NO_FULLSCREEN or
            EditorInfo.IME_ACTION_NONE
        return MacInput(this)
    }

    /** Forward committed text directly while keeping the IME composition local. */
    private inner class MacInput(view: View) : BaseInputConnection(view, false) {
        private var composing = ""

        override fun commitText(text: CharSequence, newCursorPosition: Int): Boolean {
            replaceComposing(text.toString())
            composing = ""
            return true
        }

        override fun setComposingText(text: CharSequence, newCursorPosition: Int): Boolean {
            replaceComposing(text.toString())
            composing = text.toString()
            return true
        }

        override fun finishComposingText(): Boolean {
            composing = ""
            return true
        }

        private fun replaceComposing(next: String) {
            val common = composing.commonPrefixWith(next).length
            repeat(composing.length - common) { kvm.input.tap(BACKSPACE) }
            kvm.input.type(next.substring(common))
        }

        override fun deleteSurroundingText(beforeLength: Int, afterLength: Int): Boolean {
            repeat(beforeLength.coerceAtMost(64)) { kvm.input.tap(BACKSPACE) }
            repeat(afterLength.coerceAtMost(64)) { kvm.input.tap(FORWARD_DELETE) }
            return true
        }

        override fun sendKeyEvent(event: KeyEvent): Boolean {
            if (event.action == KeyEvent.ACTION_DOWN) {
                val u = io.github.bluekvm.input.Keymap.usage(event.keyCode, false)
                if (u != null && u !in 0xE0..0xE7) kvm.input.tap(u)
                else if (event.unicodeChar != 0) kvm.input.type(String(Character.toChars(event.unicodeChar)))
            }
            return true
        }
    }

    fun showKeyboard(show: Boolean) {
        val imm = context.getSystemService(InputMethodManager::class.java)
        if (show) {
            requestFocus()
            imm.showSoftInput(this, 0)
        } else {
            imm.hideSoftInputFromWindow(windowToken, 0)
        }
    }

    companion object {
        const val BACKSPACE = 0x2A
        const val FORWARD_DELETE = 0x4C
    }
}

/** Moves can report buttons held across focus loss or a reconnect. InputController tracks actual presses. */
internal fun mouseButtonAction(type: PointerEventType, buttons: PointerButtons): Action.Buttons? {
    if (type != PointerEventType.Press && type != PointerEventType.Release) return null
    val mask = (if (buttons.isPrimaryPressed) BUTTON_LEFT else 0) or
        (if (buttons.isSecondaryPressed) BUTTON_RIGHT else 0) or
        (if (buttons.isTertiaryPressed) BUTTON_MIDDLE else 0)
    return Action.Buttons(mask)
}
