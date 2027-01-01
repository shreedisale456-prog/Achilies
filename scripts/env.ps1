$ErrorActionPreference = "Stop"

$env:RUSTUP_HOME = "$env:USERPROFILE\.rustup"
$env:CARGO_HOME = "G:\hermes-desktop\.cache\cargo"
$env:CARGO_TARGET_DIR = "G:\hermes-desktop\.cache\target"
$env:npm_config_cache = "G:\hermes-desktop\.cache\npm"
$env:TEMP = "G:\hermes-desktop\.cache\tmp"
$env:TMP = "G:\hermes-desktop\.cache\tmp"

New-Item -ItemType Directory -Force -Path `
    $env:CARGO_HOME, `
    $env:CARGO_TARGET_DIR, `
    $env:npm_config_cache, `
    $env:TEMP, `
    "G:\hermes-desktop\.runtime\webview2" | Out-Null
