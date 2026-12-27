# Run in a separate PowerShell process with CMake, NASM and Inno Setup 6 installed.
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot\..\.."
$version = (Select-String '^version = "(\d+\.\d+\.\d+)"$' -Path Cargo.toml).Matches.Groups[1].Value
if (!$version) { throw 'Missing workspace version.' }

$iscc = (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source
if (!$iscc) {
    foreach ($base in "$env:LOCALAPPDATA\Programs", "$env:ProgramFiles", "${env:ProgramFiles(x86)}") {
        $path = Join-Path $base 'Inno Setup 6\ISCC.exe'
        if (Test-Path -LiteralPath $path) { $iscc = $path; break }
    }
}
if (!$iscc) { throw 'Install Inno Setup 6 before building the installer.' }

# Keep the static runtime build separate from local development builds.
$target = 'x86_64-pc-windows-msvc'
if (!$env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = "$PWD\target\installer" }
$env:CMAKE_TOOLCHAIN_FILE_x86_64_pc_windows_msvc = "$PSScriptRoot\windows-static.cmake".Replace('\', '/')
$env:CARGO_ENCODED_RUSTFLAGS = @(
    '-C', 'target-feature=+crt-static',
    "--remap-path-prefix=$HOME=/builder",
    "--remap-path-prefix=$HOME\.cargo=/cargo",
    "--remap-path-prefix=$PWD=/src"
) -join [char]31
# SDL embeds __FILE__ in diagnostics. Map those paths with the native compiler too.
$env:_CL_ = '/experimental:deterministic "/pathmap:' + $HOME + '=C:\Builder"'
cargo build --locked --profile dist --target $target
if ($LASTEXITCODE) { throw 'Windows distribution build failed.' }

$bin = (Resolve-Path "$env:CARGO_TARGET_DIR\$target\dist").Path
& $iscc /Q "/DAppVersion=$version" "/DBinaryDir=$bin" "/O$PWD\target\packages" "$PSScriptRoot\windows.iss"
if ($LASTEXITCODE) { throw 'Inno Setup failed.' }
