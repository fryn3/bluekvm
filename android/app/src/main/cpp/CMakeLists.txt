# Use the UsbManager file descriptor with libusb, stream UVC with libuvc, and
# decode MJPEG directly into the RGBX window buffer with libjpeg-turbo.
# Gradle verifies the source archives and extracts them to app/.deps.
cmake_minimum_required(VERSION 3.22)
project(bluekvm C CXX)

set(DEPS ${CMAKE_CURRENT_SOURCE_DIR}/../../../.deps)
set(LIBUSB ${DEPS}/libusb-1.0.30)
set(LIBUVC ${DEPS}/libuvc-0.0.9)
set(JPEG ${DEPS}/libjpeg-turbo-3.2.1)

# Static TurboJPEG with NEON or SSE.
# libjpeg-turbo requires a separate build. Reuse the parent NDK and generator.
include(ExternalProject)
set(JPEG_BUILD ${CMAKE_BINARY_DIR}/jpeg-build)
ExternalProject_Add(jpeg
    SOURCE_DIR ${JPEG}
    BINARY_DIR ${JPEG_BUILD}
    CMAKE_GENERATOR ${CMAKE_GENERATOR}
    CMAKE_ARGS
        -DCMAKE_TOOLCHAIN_FILE=${CMAKE_TOOLCHAIN_FILE}
        -DCMAKE_MAKE_PROGRAM=${CMAKE_MAKE_PROGRAM}
        -DANDROID_ABI=${ANDROID_ABI}
        -DANDROID_PLATFORM=${ANDROID_PLATFORM}
        -DCMAKE_BUILD_TYPE=Release
        -DCMAKE_POSITION_INDEPENDENT_CODE=ON
        -DENABLE_SHARED=OFF
        -DENABLE_STATIC=ON
        -DWITH_TURBOJPEG=ON
        -DWITH_TOOLS=OFF
        -DWITH_TESTS=OFF
    BUILD_COMMAND ${CMAKE_COMMAND} --build ${JPEG_BUILD} --target turbojpeg-static
    BUILD_BYPRODUCTS ${JPEG_BUILD}/libturbojpeg.a
    INSTALL_COMMAND "")
add_library(turbojpeg-static STATIC IMPORTED)
set_target_properties(turbojpeg-static PROPERTIES IMPORTED_LOCATION ${JPEG_BUILD}/libturbojpeg.a)

# ---- libusb ----
add_library(usb STATIC
    ${LIBUSB}/libusb/core.c
    ${LIBUSB}/libusb/descriptor.c
    ${LIBUSB}/libusb/hotplug.c
    ${LIBUSB}/libusb/io.c
    ${LIBUSB}/libusb/sync.c
    ${LIBUSB}/libusb/strerror.c
    ${LIBUSB}/libusb/os/linux_usbfs.c
    ${LIBUSB}/libusb/os/events_posix.c
    ${LIBUSB}/libusb/os/threads_posix.c
    ${LIBUSB}/libusb/os/linux_netlink.c)
target_include_directories(usb PRIVATE ${LIBUSB}/android ${LIBUSB}/libusb/os PUBLIC ${LIBUSB}/libusb)
target_compile_options(usb PRIVATE -fvisibility=hidden -pthread -Wno-everything)

# libuvc without its own JPEG decoder.
file(WRITE ${CMAKE_BINARY_DIR}/uvcconf/libuvc/libuvc_config.h
"#ifndef LIBUVC_CONFIG_H
#define LIBUVC_CONFIG_H
#define LIBUVC_VERSION_MAJOR 0
#define LIBUVC_VERSION_MINOR 0
#define LIBUVC_VERSION_PATCH 9
#define LIBUVC_VERSION_STR \"0.0.9\"
#define LIBUVC_VERSION_INT ((0 << 16) | (0 << 8) | 9)
#define LIBUVC_VERSION_GTE(major, minor, patch) (LIBUVC_VERSION_INT >= (((major) << 16) | ((minor) << 8) | (patch)))
#endif
")
add_library(uvc STATIC
    ${LIBUVC}/src/ctrl.c
    ${LIBUVC}/src/ctrl-gen.c
    ${LIBUVC}/src/device.c
    ${LIBUVC}/src/diag.c
    ${LIBUVC}/src/frame.c
    ${LIBUVC}/src/init.c
    ${LIBUVC}/src/misc.c
    ${LIBUVC}/src/stream.c
    uvc_stop.c)
target_include_directories(uvc PUBLIC ${LIBUVC}/include ${CMAKE_BINARY_DIR}/uvcconf)
target_compile_options(uvc PRIVATE -Wno-everything)
# Keep the queue short enough to drain before stopping the stream (uvc_stop.c).
target_compile_definitions(uvc PRIVATE LIBUVC_NUM_TRANSFER_BUFS=32)
# See bluekvm_submit_transfer in uvc_stop.c for the reason to disable timeouts.
set_source_files_properties(${LIBUVC}/src/stream.c PROPERTIES
    COMPILE_DEFINITIONS "libusb_submit_transfer=bluekvm_submit_transfer")
target_link_libraries(uvc PUBLIC usb)

# ---- bluekvm ----
add_library(bluekvm SHARED uvc_jni.cpp)
add_dependencies(bluekvm jpeg)
target_include_directories(bluekvm PRIVATE ${JPEG}/src ${JPEG_BUILD})
target_compile_options(bluekvm PRIVATE -Wall -O2)
target_link_libraries(bluekvm uvc usb turbojpeg-static android log)
