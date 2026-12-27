#!/usr/bin/env bash
# Build and test bluekvm for Android on Linux or Git Bash. The APK is saved as
# android/bluekvm.apk.
#   android/build.sh              run tests and build
#   android/build.sh --install    install and launch via adb over Wi-Fi or USB
#   android/build.sh --no-tests   skip unit tests
set -euo pipefail
cd "$(dirname "$0")"

install=0
tests=1
for a in "$@"; do
    case "$a" in
        --install | -i) install=1 ;;
        --no-tests) tests=0 ;;
        *) echo "Unknown option: $a" >&2; exit 2 ;;
    esac
done

: "${ANDROID_HOME:=${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}"
export ANDROID_HOME
[ -d "$ANDROID_HOME" ] || { echo "No Android SDK at $ANDROID_HOME. See android/README.md." >&2; exit 1; }
if [ -z "${JAVA_HOME:-}" ]; then
    for j in "$HOME/Android/jdk-21" /usr/lib/jvm/java-21-openjdk-amd64 /usr/lib/jvm/java-17-openjdk-amd64; do
        if [ -x "$j/bin/java" ]; then export JAVA_HOME="$j"; break; fi
    done
fi
[ -n "$JAVA_HOME" ] || { echo "JDK 17+ required. Try sudo apt install openjdk-21-jdk-headless" >&2; exit 1; }
[ -f local.properties ] || echo "sdk.dir=$ANDROID_HOME" > local.properties

tasks=(assembleDebug)
[ "$tests" = 1 ] && tasks=(testDebugUnitTest assembleDebug)
./gradlew --console=plain "${tasks[@]}"
cp app/build/outputs/apk/debug/app-debug.apk bluekvm.apk
echo "APK: $PWD/bluekvm.apk"

if [ "$install" = 1 ]; then
    adb="$ANDROID_HOME/platform-tools/adb"
    ./adb-wifi.sh
    "$adb" install -r bluekvm.apk
    "$adb" shell am start -n io.github.bluekvm/.MainActivity >/dev/null
fi
