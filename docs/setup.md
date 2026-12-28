# Desktop setup

[Overview](../README.md) · [Android](../android/README.md) · [Desktop guide](guide.md)

You can test video and Bluetooth independently. Start with video, then pair the
controller once you can see the Mac. There is no server to install on macOS.

1. Connect the Mac's HDMI output to a USB capture card. Plug the card into the
   computer running bluekvm. An ordinary USB-to-HDMI **output** adapter cannot
   capture a signal.
2. Set the Mac's display to 1920 × 1080 at 60 Hz if available. For sound,
   select the HDMI output in macOS. Close other apps using the capture card.
3. Choose a [download](https://github.com/fryn3/bluekvm/releases/latest)
   for your controller. You can also build from source with
   [rustup](https://rustup.rs/) and stable Rust 1.95 or newer. Run build
   commands from the repository root.

## Windows

Run the x64 setup program and open **bluekvm** from the Start menu.
The installer runs under your account. Close bluekvm before updating.
The Windows installer has no Authenticode signature. The release page
includes SHA-256 checksums for verifying your download.

**Build from source** (optional)

Use the MSVC toolchain, Visual Studio 2022 Build Tools with **Desktop development
with C++** and the Windows SDK, CMake, and NASM. The installer also looks for
CMake in Visual Studio Build Tools. Windows N/KN needs the Media Feature Pack.

To install the prerequisites with WinGet, run the commands you need in PowerShell.

```powershell
winget install --id Rustlang.Rustup
winget install --id Kitware.CMake
winget install --id NASM.NASM
winget install --id Microsoft.VisualStudio.2022.BuildTools --override "--wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

Open a new PowerShell window in the project directory.

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

The script builds the locked dependencies, installs
`%LOCALAPPDATA%\Programs\bluekvm\bluekvm.exe` and creates Start menu and desktop
shortcuts. Close bluekvm before running it again to update. To run directly
with the tools on `PATH`, use `cargo run --locked --release -- --no-bt --mute`
for an initial video-only check.

To create a redistributable Windows installer, install Inno Setup 6 and put
CMake and NASM on your `PATH`. Run the following command from the repository
root. The installer in `target/packages` includes the C++ runtime.

```powershell
powershell -NoProfile -File .\bluekvm\packaging\windows.ps1
```

**Pairing** requires a Bluetooth adapter and driver that support the BLE
peripheral role. Close Windows Bluetooth settings so the Mac doesn't select
the laptop's ordinary computer profile. Open bluekvm and select **Pair…**,
then **Start**. On the Mac, open **System Settings →
Bluetooth**. The new device may appear without a name. Compare the codes
on both devices before accepting. Once paired, the Mac reconnects when it sees
bluekvm advertising.

**Pair again…** starts a new pairing flow. Starting it can
remove the existing pairing. Keep a separate input device for the Mac during setup.

## Linux

On Ubuntu 24.04 x86-64, open the downloaded package in App Center or run
the following command from your downloads directory.

```bash
sudo apt install ./bluekvm_0.5.0_amd64.deb
```

Then open **bluekvm** from the application launcher.

**Build from source** (optional)

These commands target a Debian or Ubuntu desktop with BlueZ, systemd, Wayland
and a working Vulkan driver. Install the native build dependencies first.

```bash
sudo apt install build-essential pkg-config cmake nasm libclang-dev \
  libwayland-dev libegl-dev libdecor-0-dev libdbus-1-dev libudev-dev \
  libxkbcommon-dev libasound2-dev
cargo build --locked --release
./target/release/bluekvm --no-bt --mute
```

Close the video-only window. To use the desktop launcher and pair from the
window, install the amd64 Debian package.

```bash
./install.sh
bluekvm
```

The installer builds the program, assembles a local `.deb` with
`dpkg-deb` and uses `sudo apt` to install the binary, desktop entry and
[polkit policy](../bluekvm/packaging/io.github.bluekvm.pair.policy).
You can also run `./target/release/bluekvm pair` from a terminal without
installing, followed by `./target/release/bluekvm`.

**Pairing** temporarily restarts the Bluetooth daemon without its input
plugin to free the HID ports. It needs administrator privileges and may
interrupt other Bluetooth devices. Keep a wired or built-in input device
available. Start pairing in the wizard, select the laptop in macOS Bluetooth
settings and follow the prompts. Use **Use code** if the Mac
requests a six-digit passkey. Run the main window as your normal user.

## Controls

The default switch key is **Right Ctrl**. Change it in **Settings → Keyboard**.
The same key works on its own and in all the shortcuts below.

| Action | Effect |
| --- | --- |
| Click the image or tap Right Ctrl | Enter **Control**. Keys and pointer go to the Mac. |
| Tap Right Ctrl again | Return to **View**. Losing window focus also releases control. |
| Hold Right Ctrl | Show the shortcut overlay. |
| Right Ctrl + F / N | Toggle fullscreen / compact preview. |
| Right Ctrl + V | Preview text from the local clipboard and send it as keystrokes. |
| Right Ctrl + P / M | Save a screenshot and copy it to the clipboard / toggle audio. |
| Right Ctrl + K / S | Open Mac shortcuts / settings. |
| F10 / F11 in View | Open the main menu / toggle fullscreen. |

By default, Win or Super maps to Command and Alt to Option. Select
**Mac layout** to swap them. For text entry, match the input sources on
the Mac and in bluekvm. Verify the destination window and the preview before
sending text. Line breaks can submit commands.

## Hardware checks

| Setup | Observed on hardware | Limits |
| --- | --- | --- |
| Windows 11, Radeon, UGREEN CM716 | 1080p60 MJPEG, HDMI audio, reconnect, input, text entry, screenshots and compact preview | The existing Mac pairing came from an earlier implementation. Fresh pairing, session locking and some global shortcuts still need a physical check. |
| Linux, Wayland, UGREEN CM716 | V4L2 capture, rendering, ALSA and Bluetooth Classic HID | Fresh pairing with the Rust wizard needs a repeat test. Shortcut capture varies by compositor. |
| Galaxy Tab A9, Redmi Note 11 Pro | USB video, gestures, audio and Bluetooth input | Performance and supported Bluetooth roles vary. See [Android](../android/README.md). |

These observations cover the reference devices and earlier hardware sessions.
A passing unit test cannot confirm first pairing, pre-boot input or physical
audio latency. Plan for a wired keyboard in Recovery or at FileVault unlock.

## Troubleshooting

- **No picture** — The default device matches UGREEN 25854. On Windows,
  `--device` takes part of a camera name. On Linux, pass the actual V4L2
  device path, for example `--device /dev/video2`. The card must deliver
  MJPEG in the requested mode. Try `--size 1280x720 --fps 30`.
- **No sound** — Check the Mac's HDMI output, the laptop's default playback
  device and the recording device name. Use `--audio-source` with a distinctive
  substring of the capture card's audio device, or `--mute` to disable audio.
- **Video without input** — Check the Bluetooth status in the header. The
  video path can work without pairing. A Windows computer pairing alone
  does not provide the HID service.
- **Reporting a problem** — On Windows and Linux, use **Settings → Developer →
  Copy report** for a summary of status, performance and selected settings.
  Review it and add the steps that triggered the problem. The report excludes
  device names and addresses, local paths, pairing codes, typed text, logs and
  screenshots. [Local diagnostics](guide.md#collect-local-diagnostics) (`-v`)
  can save private details and Mac screen images. Turn them off after testing
  and review saved files separately.

| Local data | Windows | Linux |
| --- | --- | --- |
| Settings and pairing ID | `%APPDATA%\bluekvm\config.json` | `~/.config/bluekvm/config.json` |
| Logs and diagnostic frames | `%LOCALAPPDATA%\bluekvm` | `$XDG_STATE_HOME/bluekvm` or `~/.local/state/bluekvm` |

For the full command list, run `cargo run --locked --release -- --help`.
See the [desktop guide](guide.md) for detailed settings and troubleshooting.
Maintainers can follow the [release guide](releasing.md) to publish all three packages.
