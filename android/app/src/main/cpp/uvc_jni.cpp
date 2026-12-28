// Wrap the UsbManager descriptor in libusb, stream MJPEG with libuvc and decode into the native window with
// libjpeg-turbo.
//
// Handle USB events separately. The UVC callback publishes the latest frame to the decoding thread.
#include <jni.h>
#include <android/log.h>
#include <android/native_window_jni.h>
#include <libusb.h>
#include <libuvc/libuvc.h>
#include <turbojpeg.h>

#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstring>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#define TAG "bluekvm"
#define LOGI(...) __android_log_print(ANDROID_LOG_INFO, TAG, __VA_ARGS__)
#define LOGW(...) __android_log_print(ANDROID_LOG_WARN, TAG, __VA_ARGS__)

// uvc_stop.c
extern "C" {
void bluekvm_halt_card(uvc_device_handle_t *devh);
void bluekvm_uvc_stop(uvc_device_handle_t *devh);
int bluekvm_uvc_close(uvc_device_handle_t *devh);
}

namespace {

int64_t nowUs() {
    return std::chrono::duration_cast<std::chrono::microseconds>(
               std::chrono::steady_clock::now().time_since_epoch()).count();
}

struct Capture {
    libusb_context *usb = nullptr;
    uvc_context_t *uvc = nullptr;
    uvc_device_handle_t *devh = nullptr;
    std::thread events;
    std::atomic<bool> running{false};
    bool streaming = false;

    std::mutex m;
    std::condition_variable cv;
    std::vector<uint8_t> frame;   // Newest capture frame.
    bool fresh = false;
    std::vector<uint8_t> last;    // Last decoded image for screenshots and comparison.
    std::mutex lastM;
    std::thread decoder;
    std::atomic<bool> decoding{false};

    std::mutex wm;
    ANativeWindow *window = nullptr;
    int geomW = 0, geomH = 0;
    tjhandle tj = nullptr;

    std::atomic<int64_t> received{0}, decoded{0}, same{0}, decodeSumUs{0}, decodeMaxUs{0}, windowSumUs{0}, lastFrameUs{0};
    std::atomic<int> width{0}, height{0}, luma{-1};
    std::string error;

    int64_t frameAtUs = 0;        // Arrival time guarded by m.
    // Last frame posted to the window for latency measurement.
    std::mutex probeM;
    int64_t probeArrivedUs = 0, probePostedUs = 0;
    int probeLuma = -1;
};

void eventLoop(Capture *c) {
    while (c->running) {
        timeval tv{0, 100000};
        libusb_handle_events_timeout_completed(c->usb, &tv, nullptr);
    }
}

void onFrame(uvc_frame_t *f, void *user) {
    auto *c = static_cast<Capture *>(user);
    c->received++;
    c->lastFrameUs = nowUs();
    if (f->frame_format != UVC_FRAME_FORMAT_MJPEG || f->data_bytes < 4) return;
    {
        std::lock_guard<std::mutex> l(c->m);
        const auto *p = static_cast<const uint8_t *>(f->data);
        c->frame.assign(p, p + f->data_bytes);
        c->frameAtUs = nowUs();
        c->fresh = true;
    }
    c->cv.notify_one();
}

/** Estimate luma on a grid to detect a dark, stationary Mac screen. */
int sampleLuma(const uint8_t *bits, int stride, int w, int h) {
    int64_t sum = 0;
    int n = 0;
    for (int gy = 1; gy < 10; gy++) {
        for (int gx = 1; gx < 17; gx++) {
            const uint8_t *p = bits + (int64_t)(h * gy / 10) * stride + (w * gx / 17) * 4;
            sum += (p[0] * 77 + p[1] * 150 + p[2] * 29) >> 8;
            n++;
        }
    }
    return n ? (int)(sum / n) : -1;
}

void decodeLoop(Capture *c) {
    std::vector<uint8_t> jpeg;
    int64_t arrivedUs = 0;
    while (c->decoding) {
        {
            std::unique_lock<std::mutex> l(c->m);
            c->cv.wait_for(l, std::chrono::milliseconds(200), [c] { return c->fresh || !c->decoding; });
            if (!c->decoding) break;
            if (!c->fresh) continue;
            jpeg.swap(c->frame);
            arrivedUs = c->frameAtUs;
            c->fresh = false;
        }
        {
            std::lock_guard<std::mutex> l(c->lastM);
            if (jpeg.size() == c->last.size() && memcmp(jpeg.data(), c->last.data(), jpeg.size()) == 0) {
                c->same++;
                continue;
            }
        }
        int64_t t0 = nowUs();
        int64_t decodeUs = 0;
        if (tj3DecompressHeader(c->tj, jpeg.data(), jpeg.size()) != 0) {
            LOGW("invalid frame header (JPEG error %d)", tj3GetErrorCode(c->tj));
            continue;
        }
        int w = tj3Get(c->tj, TJPARAM_JPEGWIDTH);
        int h = tj3Get(c->tj, TJPARAM_JPEGHEIGHT);
        c->width = w;
        c->height = h;
        bool drawn = false;
        {
            std::lock_guard<std::mutex> l(c->wm);
            if (c->window) {
                if (w != c->geomW || h != c->geomH) {
                    ANativeWindow_setBuffersGeometry(c->window, w, h, AHARDWAREBUFFER_FORMAT_R8G8B8X8_UNORM);
                    c->geomW = w;
                    c->geomH = h;
                }
                ANativeWindow_Buffer buf;
                if (ANativeWindow_lock(c->window, &buf, nullptr) == 0) {
                    if (buf.width == w && buf.height == h) {
                        auto *bits = static_cast<uint8_t *>(buf.bits);
                        int64_t d0 = nowUs();
                        if (tj3Decompress8(c->tj, jpeg.data(), jpeg.size(), bits, buf.stride * 4, TJPF_RGBX) == 0) {
                            decodeUs = nowUs() - d0;
                            drawn = true;
                            c->luma = sampleLuma(bits, buf.stride * 4, w, h);
                        } else {
                            LOGW("decode failed (JPEG error %d)", tj3GetErrorCode(c->tj));
                        }
                    }
                    ANativeWindow_unlockAndPost(c->window);
                }
            }
        }
        if (drawn) {
            c->decoded++;
            c->decodeSumUs += decodeUs;
            if (decodeUs > c->decodeMaxUs) c->decodeMaxUs = decodeUs;
            int64_t now = nowUs();
            c->windowSumUs += now - t0 - decodeUs;
            std::lock_guard<std::mutex> l(c->probeM);
            c->probeLuma = c->luma;
            c->probeArrivedUs = arrivedUs;
            c->probePostedUs = now;
        }
        std::lock_guard<std::mutex> l(c->lastM);
        c->last.swap(jpeg);
    }
}

void stopDecoder(Capture *c) {
    if (c->decoding) {
        c->decoding = false;
        c->cv.notify_all();
        if (c->decoder.joinable()) c->decoder.join();
    }
}

Capture *get(jlong h) { return reinterpret_cast<Capture *>(h); }

}  // namespace

extern "C" {

JNIEXPORT jlong JNICALL Java_io_github_bluekvm_video_Uvc_open(JNIEnv *env, jclass, jint fd, jobjectArray err) {
    auto *c = new Capture();
    auto fail = [&](const char *stage, int code, const char *description) -> jlong {
        LOGW("capture card: %s failed (code %d)", stage, code);
        if (err && env->GetArrayLength(err) > 0) {
            const std::string what = std::string(stage) + ": " + description;
            jstring s = env->NewStringUTF(what.c_str());
            env->SetObjectArrayElement(err, 0, s);
        }
        if (c->devh) uvc_close(c->devh);
        if (c->running) {
            c->running = false;
            if (c->events.joinable()) c->events.join();
        }
        if (c->uvc) uvc_exit(c->uvc);
        if (c->usb) libusb_exit(c->usb);
        delete c;
        return 0;
    };
    libusb_set_option(nullptr, LIBUSB_OPTION_NO_DEVICE_DISCOVERY);
    int r = libusb_init(&c->usb);
    if (r != 0) return fail("libusb_init", r, libusb_strerror(r));
    uvc_error_t e = uvc_init(&c->uvc, c->usb);
    if (e != UVC_SUCCESS) return fail("uvc_init", e, uvc_strerror(e));
    c->running = true;
    c->events = std::thread(eventLoop, c);
    e = uvc_wrap(fd, c->uvc, &c->devh);
    if (e != UVC_SUCCESS) {
        c->devh = nullptr;
        return fail("uvc_wrap", e, uvc_strerror(e));
    }
    c->tj = tj3Init(TJINIT_DECOMPRESS);
    return reinterpret_cast<jlong>(c);
}

/** List the capture card's advertised MJPEG modes. */
JNIEXPORT jstring JNICALL Java_io_github_bluekvm_video_Uvc_formats(JNIEnv *env, jclass, jlong h) {
    auto *c = get(h);
    std::string out;
    for (const uvc_format_desc_t *f = uvc_get_format_descs(c->devh); f; f = f->next) {
        const char *name = f->bDescriptorSubtype == UVC_VS_FORMAT_MJPEG ? "MJPEG"
                           : f->bDescriptorSubtype == UVC_VS_FORMAT_UNCOMPRESSED ? "RAW" : "?";
        for (const uvc_frame_desc_t *d = f->frame_descs; d; d = d->next) {
            if (!out.empty()) out += "; ";
            out += std::string(name) + " " + std::to_string(d->wWidth) + "x" + std::to_string(d->wHeight) + "@";
            bool first = true;
            if (d->intervals) {
                for (const uint32_t *i = d->intervals; *i; i++) {
                    out += (first ? "" : ",") + std::to_string((10000000 + *i / 2) / *i);
                    first = false;
                }
            } else if (d->dwMinFrameInterval) {
                out += std::to_string(10000000 / d->dwMinFrameInterval);
            }
        }
    }
    return env->NewStringUTF(out.c_str());
}

/** Start the requested MJPEG stream. Return zero on success or a libuvc error with text in err[0]. */
JNIEXPORT jint JNICALL Java_io_github_bluekvm_video_Uvc_start(JNIEnv *env, jclass, jlong h, jint w, jint hgt, jint fps,
                                                              jobjectArray err) {
    auto *c = get(h);
    if (c->streaming) return UVC_ERROR_BUSY;
    // A killed process may leave the card streaming.
    bluekvm_halt_card(c->devh);
    std::this_thread::sleep_for(std::chrono::milliseconds(20));
    uvc_stream_ctrl_t ctrl;
    uvc_error_t e = uvc_get_stream_ctrl_format_size(c->devh, &ctrl, UVC_FRAME_FORMAT_MJPEG, w, hgt, fps);
    if (e == UVC_SUCCESS) {
        c->decoding = true;
        c->decoder = std::thread(decodeLoop, c);
        e = uvc_start_streaming(c->devh, &ctrl, onFrame, c, 0);
        if (e == UVC_SUCCESS) {
            c->streaming = true;
            LOGI("video: %dx%d @ %d fps, MJPEG, libuvc, frame up to %u B, transfer %u B", w, hgt, fps, ctrl.dwMaxVideoFrameSize,
                 ctrl.dwMaxPayloadTransferSize);
        } else {
            stopDecoder(c);
        }
    }
    if (e != UVC_SUCCESS && err && env->GetArrayLength(err) > 0) {
        jstring s = env->NewStringUTF(uvc_strerror(e));
        env->SetObjectArrayElement(err, 0, s);
    }
    return e;
}

JNIEXPORT void JNICALL Java_io_github_bluekvm_video_Uvc_setSurface(JNIEnv *env, jclass, jlong h, jobject surface) {
    auto *c = get(h);
    std::lock_guard<std::mutex> l(c->wm);
    if (c->window) ANativeWindow_release(c->window);
    c->window = surface ? ANativeWindow_fromSurface(env, surface) : nullptr;
    c->geomW = c->geomH = 0;
    if (c->window) {
        // Redraw the previous frame immediately on a replacement surface.
        std::lock_guard<std::mutex> ll(c->lastM);
        c->last.clear();
    }
}

/** Capture and decode counts, consecutive duplicates, total decode time and active format. */
JNIEXPORT jlongArray JNICALL Java_io_github_bluekvm_video_Uvc_stats(JNIEnv *env, jclass, jlong h) {
    auto *c = get(h);
    int64_t last = c->lastFrameUs;
    jlong v[10] = {c->received, c->decoded, c->same, c->decodeSumUs, c->width, c->height, c->luma,
                   last ? nowUs() - last : -1, c->decodeMaxUs.exchange(0), c->windowSumUs};
    jlongArray a = env->NewLongArray(10);
    env->SetLongArrayRegion(a, 0, 10, v);
    return a;
}

/** Return the original JPEG for a Mac screenshot. */
JNIEXPORT jbyteArray JNICALL Java_io_github_bluekvm_video_Uvc_snapshot(JNIEnv *env, jclass, jlong h) {
    auto *c = get(h);
    std::lock_guard<std::mutex> l(c->lastM);
    if (c->last.empty()) return nullptr;
    jbyteArray a = env->NewByteArray((jsize)c->last.size());
    env->SetByteArrayRegion(a, 0, (jsize)c->last.size(), reinterpret_cast<const jbyte *>(c->last.data()));
    return a;
}

/** Last presented frame's luma and capture and presentation timestamps in microseconds. */
JNIEXPORT jlongArray JNICALL Java_io_github_bluekvm_video_Uvc_probe(JNIEnv *env, jclass, jlong h) {
    auto *c = get(h);
    jlong v[3];
    {
        std::lock_guard<std::mutex> l(c->probeM);
        v[0] = c->probeLuma;
        v[1] = c->probeArrivedUs;
        v[2] = c->probePostedUs;
    }
    jlongArray a = env->NewLongArray(3);
    env->SetLongArrayRegion(a, 0, 3, v);
    return a;
}

/** Drain transfers before closing the native handle and releasing the Android USB connection. */
JNIEXPORT void JNICALL Java_io_github_bluekvm_video_Uvc_close(JNIEnv *, jclass, jlong h) {
    auto *c = get(h);
    int64_t t0 = nowUs();
    bluekvm_uvc_stop(c->devh);
    int64_t drained = nowUs() - t0;
    c->running = false;
    if (c->events.joinable()) c->events.join();
    int left = bluekvm_uvc_close(c->devh);
    stopDecoder(c);
    uvc_exit(c->uvc);
    libusb_exit(c->usb);
    LOGI("card closed in %d ms, drained in %d ms, %d transfers pending", (int)((nowUs() - t0) / 1000), (int)(drained / 1000), left);
    {
        std::lock_guard<std::mutex> l(c->wm);
        if (c->window) ANativeWindow_release(c->window);
    }
    if (c->tj) tj3Destroy(c->tj);
    delete c;
}

}  // extern "C"
