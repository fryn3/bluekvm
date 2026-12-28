# Using bluekvm on a laptop

[Overview](../README.md) · [Installation and pairing](setup.md) · [Android](../android/README.md) · [How it works](architecture.md)

Start with **View**. The window shows the Mac while the laptop keeps its own
keyboard and pointer. When the Mac shows a green connection indicator, click
the video once to enter **Control**. The first click moves the pointer into
position. The next click activates whatever is under it.

Press **Right Ctrl** to go back to the laptop. Losing focus also releases
control. The Mac can keep playing video and sound while you work locally.

## Try the demo yourself

1. Click the video. Open **System Settings → Displays** on the Mac and
   select the display that represents your capture card. Check the resolution
   and refresh rate. The recording shows 1920 × 1080 at 60 Hz.
2. Open TextEdit from the Dock and click the green window button to go full
   screen. Click the document and type a few lines.
3. Select the last line with **Command + Shift + Left** and press
   **Command + B** to make it bold.
4. Tap **Right Ctrl** to return control to the laptop. Hold it to see shortcuts.

[Watch the 36-second Windows recording](media/windows.mp4).
The recording uses the Mac layout option, which puts Command on the laptop’s Alt key.

![The shortcut overlay in a connected Windows session](media/shortcuts.png)

## Keyboard and mouse

Open **Settings → Keyboard**. Choose a switch key you can reach comfortably.
All shortcuts in this guide use the default, **Right Ctrl**. A laptop without
that key can use Right Alt, Right Super, Menu, Pause, Scroll Lock or Insert.

| Setting | Choose it when |
| --- | --- |
| As labeled | You want Win or Super to send Command, and Alt to send Option. |
| Mac layout | You want Command next to the space bar. Alt sends Command, and Win or Super sends Option. |
| ANSI | The key immediately to the right of Left Shift is Z on a US keyboard. |
| ISO | There is an extra key between Left Shift and Z. |
| JIS | You have a Japanese keyboard. |

Reconnect after changing the keyboard type. If macOS still sees the previous
layout, check the keyboard setup on the Mac before attempting another pairing.

![Choosing a switch key and a Command key in the Windows app](media/keyboard.png)

Move or resize the window as you work. The pointer follows the Mac image,
including its position inside a letterboxed window. To change the wheel speed,
open **Mouse and scrolling**. Adjust **Natural scrolling** on the Mac to change
direction.

## Shortcuts

Combine the switch key with a letter in either mode. Letter keys use their
physical positions, even when you change input languages. The switch key and
its command letter stay on the laptop.

| Right Ctrl + | Action |
| --- | --- |
| F | Enter or exit full screen |
| N | Switch between the full viewer and the mini window |
| M | Mute or unmute Mac audio |
| V | Preview clipboard text and type it on the Mac |
| P | Save the current Mac image and copy it to the clipboard |
| K | Show shortcuts for Mission Control, Spotlight, input source, Force Quit and Lock |
| W | Toggle Keep Mac awake |
| L | Send the Mac lock shortcut |
| S | Open settings |
| Q | Quit bluekvm |

In View, **F10** opens the menu and **F11** toggles full screen. **Esc**
closes a menu or dialog first, then exits full screen. In Control, system
shortcuts may still be reserved by Windows or the Linux desktop. Use
**Right Ctrl + K** to send supported Mac commands directly.

## Type clipboard text

Use this for a link, a paragraph or a snippet of code. The Mac receives
keyboard events. Its clipboard is unchanged.

1. Set **Keyboard → Mac input sources** to match the Mac. Choose ABC alone,
   ABC with Russian, or ABC with Russian – PC.
2. Place the caret in the destination on the Mac. Copy text on the laptop
   and open **Right Ctrl + V**.
3. Check **Current Mac layout** against the input source shown on the Mac.
   For bilingual text, enable switching only if **Control + Space** on the
   Mac switches between the same two sources.
4. Review the preview. Unsupported characters are skipped. A line break can
   send Return, so check where the text will land before pressing **Type**.

Try **Slow** if a destination drops characters. Click **Stop** or press the
switch key to interrupt typing. Check the active Mac layout after interrupting.
For direct keyboard input the Mac always interprets the physical keys itself.

## Video, audio and screenshots

- **Full screen** fills the laptop display. In **Video**, choose a pinned or
  auto-hiding toolbar. Return to View before moving to the top edge to reveal it.
- **Mini window** keeps the Mac visible in a corner. Drag it to move it.
  Hover to restore the viewer or mute sound. Window placement and stacking
  depend on the desktop environment.
- **Video quality** selects the format delivered by the capture card.
  **Frame rate** limits the work done on the laptop. For a small preview try
  15 or 30 fps. For typing and pointer movement start with the full card rate.
- **Scaling** controls enlarged video. Use Sharp for text or Efficient to
  reduce graphics work. Choose **When out of focus → Paused** to freeze the
  picture when the laptop switches to another window.
- **Mac audio** plays the card’s audio input on the laptop. Select HDMI as
  the Mac’s sound output. Check the card’s audio device if the picture works
  but the speakers stay silent.
- **Take screenshot** captures the Mac image without the bluekvm interface.
  Check the visible content before sharing a screenshot or pasting it elsewhere.

## Sleep and reconnect

A sleeping display and a missing capture card have different remedies. Check
the banner and the connection indicator first. If Bluetooth is connected and
the display is asleep, use the wake action. On Windows, allow the Mac time to
reconnect when bluekvm starts advertising. On Linux, the laptop initiates
the Classic Bluetooth connection.

In **Sleep and lock**, Keep Mac awake sends an idle key or a small pointer
movement after 30 seconds without input. Choose an action that has no special
meaning in the active application. Leaving both actions off lets the Mac
sleep normally.

**Lock Mac with laptop** and **Lock Mac on exit** send Control + Command + Q.
They depend on a live link and the Mac accepting the shortcut. Check the Mac’s
lock screen before leaving the desk. For Recovery or FileVault, keep wired
input available.

## Diagnose a problem

Use these commands with a built desktop executable on your path.
Settings changes in the window are saved automatically. Command-line choices
apply to one run except for the remembered keyboard type.

```sh
bluekvm --no-bt --mute
bluekvm --size 1280x720 --fps 30
bluekvm --release-key ralt --swap-alt-cmd
bluekvm --help
```

| Symptom | First check |
| --- | --- |
| A picture appears but typing does nothing | Wait for the green Mac status, enter Control and check the destination. |
| The Mac appears as a computer in Windows | Close Windows Bluetooth settings. Use the bluekvm pairing wizard with a separate Mac input device available. |
| The card is busy | Close camera previews, meeting apps and other bluekvm windows. |
| A key stays pressed after a disconnect | Reconnect, return to View and check the modifier keys on the Mac. |
| Playback is slow | Compare the card and window rates under **Developer → Performance overlay**. Try a lower resolution or a smaller window. |
| Clipboard text produces the wrong characters | Verify ABC, Russian or Russian – PC on both devices, then check the physical keyboard type. |

### Share a diagnostic report

Choose **Settings → Developer → Copy report** while the problem is visible.
Paste the report into a text editor and review it before sharing. It lists
the bluekvm version, operating system, current mode and selected settings.
It also shows the status of Bluetooth, video and audio. For frame rates,
timing and CPU and GPU usage, turn on **Performance overlay** and wait
for readings.

The report excludes logs, screenshots, device names and addresses, file paths,
pairing codes, typed text and system error messages. You can copy it with
**Detailed log and Mac screenshots** turned off.

### Collect local diagnostics

**Detailed log and Mac screenshots** (`-v`) adds detail to the local log and
saves a frame every two seconds during live video. It keeps the latest 150
frames. Use a clean document and turn the setting off after testing. Saved
files remain on disk. Logs can contain device identifiers, local paths and
pairing details. Check each file before sharing it.
See [storage locations and device selection](setup.md#troubleshooting).
