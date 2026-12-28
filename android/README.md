# bluekvm for Android

[Project overview](../README.md) · [Desktop setup](../docs/setup.md) · [Gestures](#connect)

**Use an Android tablet as a screen, keyboard and trackpad for your Mac mini.**
Drag a Mac window by its title bar, switch to Trackpad and pinch to zoom.
The enlarged view follows the pointer as it moves across the desktop.

[![A Galaxy Tab A9 moves Mac windows, zooms in and follows the pointer between TextEdit and Displays.](../docs/media/android.webp)](../docs/media/android.mp4)

[Watch the 30-second recording](../docs/media/android.mp4) · [See the Windows and Android demo](../docs/media/bluekvm.mp4)

The recording shows a Galaxy Tab A9 controlling a real Mac mini over Classic
Bluetooth. A script repeated touch gestures through the app. The aqua dots
show finger positions. The gold ring highlights the Mac pointer.

You need Android 9 or later, a 64-bit ARM or x86 device, USB host mode for
video and a supported Bluetooth peripheral role for input.

## Install

Download the [signed APK](https://github.com/fryn3/bluekvm/releases/download/v0.5.1/bluekvm-0.5.1-android.apk)
on your tablet or phone, open it in Downloads and select **Install**.
Android may ask you to allow this installation source. You can turn the
permission off again after installing. To update, install a newer signed
release over the current one.

Release builds use `io.github.bluekvm.app`. A local debug build can remain
installed separately. Quit it before opening the release so the two apps
do not compete for Bluetooth and USB. Change the interface language under
**Settings → App language**. This setting is independent of the Mac input sources.

## Build

Set `JAVA_HOME` and `ANDROID_HOME`. The build scripts also look in
`~/Android/jdk-21` and `~/Android/Sdk`. With JDK 21, Android command-line
tools and NASM on your path, install the matching SDK components.

```sh
sdkmanager "platform-tools" "platforms;android-37.0" "build-tools;36.0.0" "ndk;29.0.14206865" "cmake;3.31.6"
```

Run the script for your platform from the **repository root**.

```bash
./android/build.sh
```

```powershell
powershell -ExecutionPolicy Bypass -File .\android\build.ps1
```

Each script runs JVM tests and writes a debug APK to `android/bluekvm.apk`.
Install it on your own device with `adb install -r android/bluekvm.apk`.
The first build downloads Gradle, Maven dependencies and three native source
archives. [Gradle](app/build.gradle.kts) checks the archives against pinned
SHA-256 values. The [CMake build](app/src/main/cpp/CMakeLists.txt) targets
`arm64-v8a` and `x86_64`.

### Rebuild with a modified libusb

The release includes a native source archive with the versions used by
the APK. Extract its three library directories into `android/app/.deps/`.
Edit the libusb sources in `libusb-1.0.30` and run `./gradlew clean :app:assembleDebug`
from `android/`. This recompiles the native code and links libusb into
`libbluekvm.so`. The debug APK can be installed under its own application ID.
For an unsigned release build use `:app:assembleRelease`, then sign it with
your own key. Keep private signing material outside the project.

## Connect

1. Connect the Mac's HDMI output to the capture card and the card to the tablet's
   USB port. If needed, use an OTG adapter. Open bluekvm and grant USB access.
   Camera permission is for the UVC stream, Nearby devices for Bluetooth and
   Microphone for the card's audio input. You can decline audio.
2. Choose **Pair…** and follow the banner. In macOS **System Settings →
   Bluetooth**, connect to the device shown in the banner. Keep a mouse
   available on the Mac for this first connection.
3. Choose **Trackpad** for relative motion or **Touch** for
   direct positioning. Pinch to zoom the local view. A three-finger tap opens
   the keyboard. Cmd, Option, Ctrl and Shift can stay pressed for the next key.
4. To disconnect, use **Quit bluekvm** in the notification or press Back
   twice. Backgrounding the app can keep the Bluetooth link active.

| Gesture | Trackpad | Touch |
| --- | --- | --- |
| One-finger drag | Move pointer | Move pointer, or pan when zoomed |
| Tap | Click at pointer | Click at finger |
| Long press | Right-click at pointer | Right-click at finger |
| Tap, then drag | Drag an item | Drag an item |
| Pinch | Zoom around the fingers | Zoom around the fingers |
| Drag while zoomed | Follow the pointer at the edge | Pan the picture |
| Three-finger tap | Toggle keyboard | Toggle keyboard |
| Two-finger swipe | Scroll | Scroll |
| Three-finger swipe | Send Ctrl + arrow | Send Ctrl + arrow |

Tap **Fit** to return to the full desktop.

Leave Bluetooth on **Automatic** for the first connection. Classic Bluetooth
has been tested on the Galaxy Tab A9 and Redmi Note 11 Pro. Bluetooth LE
has been tested on a Galaxy Tab A9 running Android 16 with a Mac mini.

When switching a paired Galaxy Tab A9 to **Bluetooth LE**, the Mac may
reopen its Classic connection. It can subscribe to both input reports over
Classic GATT while ignoring every keystroke and pointer movement. If bluekvm
cannot verify LE, use **Classic Bluetooth** to resume control. To switch to
LE, keep another mouse and keyboard available, forget this pairing on the
Mac and the tablet, then pair again with **Bluetooth LE** selected. Returning
to Classic may require pairing again. The app never removes a system pairing
when you change the connection type.

Video and input work independently. Try 720p if 1080p feels slow.

### Copy a diagnostic report

In **Settings → About bluekvm**, tap **Copy report**. The clipboard receives
the app version, build type and Android API level, Bluetooth transport and
connection state, control mode, floating keyboard setting, video settings
and performance, and audio status. The report counts failures by category
since app startup. When available, it includes the status code or exception
type for the latest failure in each category.

Device names and addresses, USB identifiers and paths, typed text, HID
payloads, free-form error text and logcat history stay out of the report. Review
the report before sharing it.

### Check Bluetooth LE on a Galaxy Tab A9 and Mac

Keep a separate mouse and keyboard available on the Mac. Use a blank TextEdit
document and turn off **Keep awake** so idle keystrokes cannot affect the test.
Quit any other build of bluekvm. Bluetooth LE requires Android peripheral
advertising and, on Android 12 or later, **Nearby devices** access.

1. In bluekvm choose **Settings → Connection type → Bluetooth LE**. For a
   fresh pairing, first remove the old pairing on both devices if you are
   prepared to pair them again. Choose **Pair…** or **Pair again…**, connect
   from **System Settings → Bluetooth** on the Mac and confirm matching codes.
   Check that bluekvm waits for the HID services, a verified LE transport
   and both input subscriptions. On older Android versions bluekvm needs a
   successful LE PHY reading. If the stack cannot report it, use Classic.
   Seeing *Connected* in macOS alone does not establish that input works.
2. In **Trackpad**, scroll a long page with two fingers. Move the pointer to
   TextEdit, drag the window by its title bar, release it and click in the
   document. Type `1x,x.x abc`, hold Shift for `D`, release Shift and type
   `e`, then press Return. With the ABC layout, check for exactly
   `1x,x.x abcDe` and a single line break. Check for dragging after release.
   Repeat after each reconnection. A Mac that reconnects may need several
   seconds to refresh its HID services. Wait until **Connecting to the Mac…**
   disappears. Keystrokes during connection are discarded.
3. Leave bluekvm open. On the Mac disconnect the tablet, then reconnect it
   without forgetting the pairing. Also turn Bluetooth off and on on the
   tablet. Check that the green status disappears on loss, that input made
   while offline is discarded and that the saved Mac can return automatically.
4. Wait at least five seconds after a successful connection. Choose **Quit
   bluekvm** and reopen it while the Mac remains paired. Try again after
   leaving the app closed for a minute. A Mac that retains its subscriptions
   may skip writing them again. If bluekvm asks you to test input, both
   controls are enabled. Choose **Input works** only after checking step 2.
   The [Android callback](https://developer.android.com/reference/android/bluetooth/BluetoothGattServerCallback#onNotificationSent(android.bluetooth.BluetoothDevice,%20int))
   reports transmission. Only a check on the Mac confirms that it acted on the input.
5. To exercise recovery, quit and reopen immediately after reconnecting.
   Leave the app open for 35 seconds. It requests service rediscovery at
   about 4, 10 and 30 seconds on a silent LE link. A Mac with no usable
   subscriptions should stay offline. An upgrade from a build that saved
   only the Mac address may need a fresh subscription. If either control fails, disconnect
   and reconnect in Bluetooth settings on the Mac with bluekvm open. Use
   **Try again** to restart the Android GATT server if offered. If needed,
   pair again on both devices or switch to **Classic Bluetooth**.
6. On Android 12 or later, deny **Nearby devices** and reopen the app. Check
   that it requests access without reporting a connection. Restore access,
   check input again, then return to **Automatic** and verify Classic input
   on a tablet that supports it. Changing transport may require pairing again.

## Development

Run these commands inside `android/`. On Windows use `.\gradlew.bat`.

```bash
./gradlew testDebugUnitTest lintDebug assembleDebug
./gradlew -PnoNative testDebugUnitTest
./gradlew assembleRelease
```

`-PnoNative` is for JVM tests without the native video build. Local
`assembleRelease` builds produce an unsigned APK. The APK on the
[release page](https://github.com/fryn3/bluekvm/releases/latest) is signed.
The debug key is for local testing only. Review the
[third-party terms](../THIRD_PARTY.md) before distributing binaries.

For a test device whose USB port is occupied, use Android's **Wireless
debugging** and `adb pair` with the pairing address shown on the device.
`./adb-wifi.sh` can then locate it via mDNS. Do not include pairing codes,
device addresses or raw logcat output in a public issue.

### Optional diagnostics

The default builds leave both features below off. Enable only the one you
need in a temporary debug build, on a dedicated test device.

| Gradle option | What it enables |
| --- | --- |
| `-PsaveFrames=true` | [Diagnostics](app/src/main/java/io/github/bluekvm/video/Diagnostics.kt) can overwrite the app's `files/mac.jpg` with a captured Mac frame every two seconds. |
| `-PtestInput=true` | The launcher accepts [test scripts](app/src/main/java/io/github/bluekvm/ui/TestGestures.kt) via intent extras. They can send real input and change settings. The explicit `dry:1` and `log:1` steps write keyboard and pointer data to logcat. Other apps can also send intents. |

Keep these builds off shared devices. Rebuild without the options when
finished. Remove any saved test frame separately. Release builds disable
both features regardless of the Gradle options.

### Implementation notes

- [Gestures](app/src/main/java/io/github/bluekvm/input/Gestures.kt) maps touch events to actions.
  [InputController](app/src/main/java/io/github/bluekvm/input/InputController.kt) sends
  keyboard and absolute pointer reports through the [Bluetooth transports](app/src/main/java/io/github/bluekvm/link).
- [Capture](app/src/main/java/io/github/bluekvm/video/Capture.kt) obtains the USB file descriptor.
  [Native code](app/src/main/cpp/uvc_jni.cpp) decodes MJPEG directly into a window buffer.
  On the Tab A9, cancelling live transfers during a format change caused device restarts.
  [Stream shutdown](app/src/main/cpp/uvc_stop.c) stops submitting new transfers, drains
  the queue and halts the card before closing the connection.
- [MacSound](app/src/main/java/io/github/bluekvm/audio/MacSound.kt) checks the audio route
  when the card is unplugged. [LeLink](app/src/main/java/io/github/bluekvm/link/LeLink.kt)
  exposes the GATT services. [LeHid](app/src/main/java/io/github/bluekvm/link/LeHid.kt)
  manages per-host subscriptions, macOS rediscovery and the notification queue.
