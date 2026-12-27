// Stop a UVC stream safely during a format change.
//
// Canceling live transfers on the MediaTek MUSB controller can restart a Galaxy Tab A9. Stop resubmission and
// let pending transfers complete before freeing them.
#include <libuvc/libuvc.h>
#include <libuvc/libuvc_internal.h>

#include <errno.h>
#include <pthread.h>
#include <stdlib.h>
#include <time.h>

// If a card stops delivering data, bound the wait for outstanding transfers.
#define QUIET_MS 150

/** Stop streaming on the device after draining transfers where possible. */
void bluekvm_halt_card(uvc_device_handle_t *devh) {
  for (uvc_streaming_interface_t *s = devh->info->stream_ifs; s; s = s->next) {
    if (devh->info->config->interface[s->bInterfaceNumber].num_altsetting > 1) continue;
    uvc_claim_if(devh, s->bInterfaceNumber);
    libusb_clear_halt(devh->usb_devh, s->bEndpointAddress);
  }
}

static int any_flying(const uvc_stream_handle_t *s) {
  for (int i = 0; i < LIBUVC_NUM_TRANSFER_BUFS; i++) {
    if (s->transfers[i]) return 1;
  }
  return 0;
}

/** Drain and halt while the libusb event thread can still process completions. */
void bluekvm_uvc_stop(uvc_device_handle_t *devh) {
  uvc_stream_handle_t *s = devh->streams;
  if (!s) return;
  pthread_mutex_lock(&s->cb_mutex);
  s->running = 0;
  pthread_cond_broadcast(&s->cb_cond);
  while (any_flying(s)) {
    struct timespec until;
    clock_gettime(CLOCK_REALTIME, &until);
    until.tv_nsec += QUIET_MS * 1000000L;
    until.tv_sec += until.tv_nsec / 1000000000L;
    until.tv_nsec %= 1000000000L;
    if (pthread_cond_timedwait(&s->cb_cond, &s->cb_mutex, &until) == ETIMEDOUT) break;
  }
  pthread_mutex_unlock(&s->cb_mutex);
  // The libuvc worker has observed running == 0. Avoid waiting for it again.
  if (s->user_cb) pthread_join(s->cb_thread, NULL);
  bluekvm_halt_card(devh);
}

/** Close after the event thread has stopped without issuing further USB requests. */
int bluekvm_uvc_close(uvc_device_handle_t *devh) {
  struct libusb_transfer *flying[LIBUVC_NUM_TRANSFER_BUFS];
  int n = 0;
  if (devh->streams) {
    for (int i = 0; i < LIBUVC_NUM_TRANSFER_BUFS; i++) {
      if (devh->streams->transfers[i]) {
        flying[n++] = devh->streams->transfers[i];
        devh->streams->transfers[i] = NULL;
      }
    }
  }
  // Only claimed interfaces trigger USB operations during release.
  devh->claimed = 0;
  uvc_close(devh);
  // Free transfers after libusb_close removes them from its internal list.
  for (int i = 0; i < n; i++) {
    free(flying[i]->buffer);
    libusb_free_transfer(flying[i]);
  }
  return n;
}

/** Intercept libuvc transfer submission to apply the stream shutdown and timeout policy. */
int bluekvm_submit_transfer(struct libusb_transfer *t) {
  t->timeout = 0;
  return libusb_submit_transfer(t);
}
