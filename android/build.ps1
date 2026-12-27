# Build and test bluekvm for Android. Output: android\bluekvm.apk.
#   powershell -ExecutionPolicy Bypass -File android\build.ps1
#   Add -Install to deploy to a connected device over adb.
param([switch]$Install, [switch]$NoTests)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$tools = Join-Path $env:USERPROFILE 'Android'
if (-not $env:JAVA_HOME -and (Test-Path "$tools\jdk-21")) { $env:JAVA_HOME = "$tools\jdk-21" }
if (-not $env:ANDROID_HOME -and (Test-Path "$tools\Sdk")) { $env:ANDROID_HOME = "$tools\Sdk" }
if (-not $env:JAVA_HOME) { throw 'Set JAVA_HOME to a JDK 17+ installation. See android/README.md.' }
if (-not $env:ANDROID_HOME) { throw 'Set ANDROID_HOME to the Android SDK directory.' }
$props = Join-Path $root 'local.properties'
if (-not (Test-Path $props)) {
    $sdk = $env:ANDROID_HOME.Replace('\', '/').Replace(':', '\:')
    "sdk.dir=$sdk" | Out-File -Encoding ascii $props
}

Push-Location $root
try {
    $tasks = @('assembleDebug')
    if (-not $NoTests) { $tasks = @('testDebugUnitTest') + $tasks }
    & .\gradlew.bat --console=plain @tasks
    if ($LASTEXITCODE -ne 0) { throw "Build failed (exit code $LASTEXITCODE)" }
    Copy-Item 'app\build\outputs\apk\debug\app-debug.apk' 'bluekvm.apk' -Force
    Write-Host "APK: $root\bluekvm.apk"
    if ($Install) {
        $adb = Join-Path $env:ANDROID_HOME 'platform-tools\adb.exe'
        & $adb install -r 'bluekvm.apk'
        if ($LASTEXITCODE -ne 0) { throw 'adb install failed. Check the connection and debugging authorization.' }
        & $adb shell am start -n io.github.bluekvm/.MainActivity | Out-Null
    }
} finally {
    Pop-Location
}
