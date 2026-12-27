# How bluekvm works

[Overview](../README.md) · [Interactive walkthrough](demo.html) · [Desktop guide](guide.md)

The Mac sends its display signal to an HDMI capture card. In the other
direction, bluekvm presents a Bluetooth keyboard and mouse to macOS.
The two paths have different timing requirements.
The viewer wants the newest available image. The input path has to preserve
every button press and release.

## From a click to a pixel

1. The [desktop event loop](../bluekvm/src/app.rs) checks whether the pointer
   is over the Mac image, a black border or a local control. It maps positions
   in the image to absolute HID coordinates from 0 to 32767. A click stays
   aligned with the image as the window changes size.
2. [HID reports](../bluekvm/src/hid.rs) carry button state, position and scroll
   deltas. If the transport falls behind, intermediate movement with unchanged
   buttons can be discarded. Button transitions and wheel events must survive.
3. Linux sends the reports over [Classic Bluetooth](../bluekvm/src/bt.rs).
   Windows advertises a [BLE GATT service](../bluekvm/src/ble.rs). Android
   implements [both transports](../android/app/src/main/java/io/github/bluekvm/link)
   and uses the same [report descriptor](../android/app/src/main/java/io/github/bluekvm/hid/Hid.kt).
4. The Mac updates its display. The capture card delivers the resulting
   frame as MJPEG. On desktop, [capture](../bluekvm/src/capture.rs) reads
   compressed bytes from V4L2 or Media Foundation and wakes the window only
   when there is work to present. If the window misses an update, pending
   strips travel with the next frame.
5. The [renderer](../bluekvm/src/render.rs) uploads the decoded Y, Cb and Cr
   planes. [WGSL](../bluekvm/src/video.wgsl) converts them to RGB and scales the
   image. When enlarging text in sharp mode, the renderer caches the scaled
   picture and redraws affected bands with a margin for the filter.

On [Android](../android/README.md#implementation-notes), the native pipeline
decodes into a Surface buffer. The following row optimization is specific to
the desktop implementation.

## Decoding less of a frame

In a recording of someone typing, even rows far from the cursor differed
between frames. The repeating pattern in the captured signal was consistent
with temporal dithering. Re-encoding a still screenshot wouldn't reproduce it.

The UGREEN CM716 produced 4:2:2 JPEGs with a restart marker after every minimum
coded unit (MCU). At 1920 × 1080, a 16 × 8 MCU gives 120 blocks across and
135 rows. The marker sequence cycles every eight blocks, so each row starts
at a predictable point. The [JPEG parser](../bluekvm/src/jpeg.rs) can split
the compressed scan into horizontal strips and hand each strip to libjpeg-turbo.

The key was to compare each compressed row with its counterpart **four input
frames earlier**, matching the observed temporal dithering cycle.

- Track every incoming frame, including those omitted by a frame-rate limit.
- Keep a changed row active for three more frames. A one-frame change would
  otherwise risk leaving stale pixels in the window.
- Accumulate pending rows until the viewer can use them. If there are none,
  skip decoding and uploading. Request a full frame when the GPU has lost
  its previous image.
- Fall back to whole-frame decoding when the restart layout or chroma
  subsampling prevents a safe split.

**Trade-off.** Pixels outside an update can come from a different dithering
phase. A pattern repeating exactly every four frames can appear frozen. The
benefit falls as more of the picture changes.

### What the decoder actually scheduled

Six short recordings from the same card at 1080p60 were replayed through
[`jpeg::Changes`](../bluekvm/src/jpeg.rs). Each row differed from the
preceding frame throughout these samples. The table excludes four warm-up
frames per clip. The middle columns show percentages of all possible MCU
rows across the remaining frames.

| Mac workload | Different from four frames ago | Scheduled for decode | Frames skipped |
| --- | ---: | ---: | ---: |
| Typing in Terminal | 0.7% | 1.8% | 470 / 596 |
| Moving the pointer | 1.1% | 2.2% | 427 / 596 |
| Scrolling Terminal | 2.7% | 5.4% | 416 / 596 |
| Scrolling a document | 9.1% | 13.0% | 394 / 596 |
| Idle desktop with blinking elements | 3.1% | 4.5% | 0 / 296 |
| Continuous numbered output | 42.3% | 42.7% | 0 / 596 |

For the typing sample, 1,467 out of 80,460 rows went to the decoder.
The [offline demo](demo.html) embeds only row counts from four of the
recordings. It contains no captured Mac images.

### CPU and GPU work

I tried several ways to keep the video responsive while reducing CPU and
GPU load. I compared decoding entire frames with decoding only changed
rows. On the rendering side, I tested full redraws against reusing the
previous image and redrawing only the affected bands.

The row counts above describe the decoder's work. They cannot tell us
how busy the CPU or GPU was. The rendering checks below compare the
resulting images across window sizes and scaling modes.

## Verify the implementation

From the repository root with [desktop dependencies](setup.md) installed, the
following checks run without a Mac or a capture card.

```sh
cargo fmt --all -- --check
cargo clippy --locked --release --all-targets -- -D warnings
cargo test --locked --release --lib --bins
```

The [JPEG tests](../bluekvm/src/jpeg.rs) generate synthetic four-phase input,
check strip boundaries and exercise dropped frames. The [HID tests](../bluekvm/src/hid.rs)
and [Android tests](../android/app/src/test/java/io/github/bluekvm)
check modifiers, report bytes, text entry and input state transitions.

For a machine with a compatible GPU, compare incremental drawing against
full redraws in five window and scaling configurations.

```sh
cargo run --locked --release --example bandcheck
```

To replay your own capture, put at least five **consecutive**, zero-padded
`.jpg` files from a compatible MJPEG card in one directory. Keep the resolution
constant and preserve the original JPEG bytes. Diagnostic screenshots taken
two seconds apart are unsuitable for this comparison.

```sh
cargo run --locked --release --example rowdiff -- ./frames
cargo run --locked --release --example rowdiff -- --trace ./frames > rows.csv
```

The [first mode](../bluekvm/examples/rowdiff.rs) checks reconstructed luma
against a full decode. The CSV records frame index, total rows, differences
from one and four frames back, and the number scheduled for decoding. Empty
comparisons at startup indicate missing history.
