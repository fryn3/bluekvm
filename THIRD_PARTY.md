# Third-party notices

The [MIT license](LICENSE) covers the original bluekvm code, documentation
and diagrams. The following files retain their upstream licenses.

## Files in this source tree

| Work | Files | License and attribution |
| --- | --- | --- |
| Noto Sans | [Regular](bluekvm/assets/NotoSans-Regular.ttf), [SemiBold](bluekvm/assets/NotoSans-SemiBold.ttf) | [SIL Open Font License 1.1](bluekvm/assets/OFL.txt) · Google |
| Lucide icon font | [Desktop](bluekvm/assets/Lucide.ttf), [Android](android/app/src/main/res/font/lucide.ttf) | [ISC and MIT notices](bluekvm/assets/Lucide-LICENSE.txt) · Lucide contributors and Cole Bemis for Feather-derived icons |
| Gradle Wrapper | [Shell launcher](android/gradlew), [Windows launcher](android/gradlew.bat), [wrapper JAR](android/gradle/wrapper/gradle-wrapper.jar) | [Apache License 2.0](android/gradle/LICENSE-APACHE) · [Gradle notice](android/gradle/NOTICE) |

## Recorded demonstrations

The video and screenshots show the project running on actual devices.
Apple’s macOS interface, TextEdit, desktop wallpaper, application icons and
other third-party elements visible in the recordings belong to their respective
owners. The bluekvm license covers the project's original contributions.

## Dependencies resolved during builds

The desktop dependencies are declared in [Cargo.toml](bluekvm/Cargo.toml)
and pinned in [Cargo.lock](Cargo.lock). These include Rust bindings and
native code such as [SDL](https://github.com/libsdl-org/SDL/blob/main/LICENSE.txt)
and [libjpeg-turbo](https://github.com/libjpeg-turbo/libjpeg-turbo/blob/main/LICENSE.md).

The Android build uses AndroidX, Kotlin and Compose. Its [Gradle script](android/app/build.gradle.kts)
downloads native sources with pinned versions and checksums. The
[CMake project](android/app/src/main/cpp/CMakeLists.txt) links them into the JNI library.

| Native source | License information |
| --- | --- |
| libusb 1.0.30 | [LGPL 2.1 or later](https://github.com/libusb/libusb/blob/v1.0.30/libusb/core.c) · [License text](https://github.com/libusb/libusb/blob/v1.0.30/COPYING) |
| libuvc 0.0.9 | [BSD 3-Clause](https://github.com/libuvc/libuvc/blob/v0.0.9/LICENSE.txt) |
| libjpeg-turbo 3.2.1 | [IJG and Modified BSD terms](https://github.com/libjpeg-turbo/libjpeg-turbo/blob/3.2.1/LICENSE.md) |

This software is based in part on the work of the Independent JPEG Group.

## Binary distribution

This repository distributes source and documentation. Before distributing
a desktop executable, Debian package or APK, collect the applicable notices
for the exact dependencies and bundled assets in that build. In particular,
Android currently links libusb statically. Review the source and relinking
conditions in [section 6 of its license](https://github.com/libusb/libusb/blob/v1.0.30/COPYING)
when preparing an APK. A debug build is intended for local development.
