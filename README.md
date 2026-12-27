# bluekvm

**Control a Mac mini from a Windows or Linux laptop, or an Android tablet.**
Use the screen, speakers and controls you already have. Nothing to install on the Mac. No network required.

**[Download bluekvm 0.5.0](https://github.com/fryn3/bluekvm/releases/tag/v0.5.0)** · [Windows installer](https://github.com/fryn3/bluekvm/releases/download/v0.5.0/bluekvm-0.5.0-windows-x64-setup.exe) · [Linux .deb](https://github.com/fryn3/bluekvm/releases/download/v0.5.0/bluekvm_0.5.0_amd64.deb) · [Android APK](https://github.com/fryn3/bluekvm/releases/download/v0.5.0/bluekvm-0.5.0-android.apk)

[![Open macOS Displays and type in TextEdit from Windows. Then move windows, zoom and follow the Mac pointer on Android.](docs/media/mac-mini.webp)](docs/media/bluekvm.mp4)

**[Watch the 45-second demo](docs/media/bluekvm.mp4)** · [Windows setup](docs/setup.md#windows) · [Linux setup](docs/setup.md#linux) · [Android setup](android/README.md)

## Install bluekvm

| Device | Getting started |
| --- | --- |
| Windows x64 | Run the installer and open **bluekvm** from the Start menu. |
| Ubuntu 24.04 x64 | Open the Debian package in App Center or [install it with apt](docs/setup.md#linux). |
| Android 9 or newer | Open the APK on an ARM64 or x86-64 device and follow the [installation steps](android/README.md#install). |

Select **App language** during desktop setup or in **Settings** on either
device. Choose **English**, **Deutsch**, **Español**, **Français**, **Italiano**,
**Português**, **Русский**, **Türkçe**, **简体中文**, **日本語** or **한국어**.
The app remembers your choice. The Mac keyboard layout stays the same.

## From a mouse to a touchscreen

**On a laptop**, open System Settings on the Mac, check the display at
1920 × 1080 and 60 Hz, then take TextEdit full screen. Type on your laptop
keyboard. Press **Right Ctrl** to get back to Windows or Linux.
[Watch the Windows recording](docs/media/windows.mp4).

**On a tablet**, drag windows directly with **Touch** or switch to
**Trackpad** for precise pointer control. Pinch to zoom in. As the pointer
reaches the edge, the view moves with it. A three-finger tap opens the
keyboard. [Watch the Android recording](docs/media/android.mp4).

The videos show a real Mac mini connected to each device in turn. Scripts
repeat the gestures and keystrokes through bluekvm. Touch markers and
a ring around the pointer make the recorded actions easier to follow.
The highlight reel shortens the two recordings.

## Get connected

1. Connect the Mac’s HDMI output to a USB capture card. Plug the card into
   your laptop or tablet. For sound, select HDMI audio on the Mac.
2. Open bluekvm and pair over Bluetooth. Keep a mouse handy for the initial
   setup on the Mac.
3. Click the video or tap the tablet to start. On a laptop, hold
   <kbd>Right Ctrl</kbd> to see the shortcuts.

[Desktop controls](docs/guide.md) · [Tablet gestures](android/README.md#connect) · [Tested hardware](docs/setup.md#hardware-checks) · [Connection diagram](docs/media/connection.webp)

## Keeping video responsive

I tried several ways to reduce CPU and GPU load. I compared processing
each full frame with decoding and redrawing only the areas that changed.

The desktop app uses Rust. The Android app uses Kotlin and C++.
[How it works](docs/architecture.md) · [Download the offline simulation](docs/demo.html)

## License

© Mger Karapetyan · [MIT](LICENSE). See [third-party notices](THIRD_PARTY.md)
for the fonts, build tools and libraries.
