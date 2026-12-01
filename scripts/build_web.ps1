# Builds Pincel for the browser: web/pincel.wasm (needs `rustup target add wasm32-unknown-unknown`), then runs the
# smoke test with node if it is installed. Serve the web/ folder with any static server to try it:
#   cd web; python -m http.server 8000
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location (Join-Path $root "src\pincel\rust")
try {
    cargo rustc --release --lib --crate-type cdylib --target wasm32-unknown-unknown --no-default-features --features web
    if ($LASTEXITCODE -ne 0) { throw "cargo failed" }
    Copy-Item "target\wasm32-unknown-unknown\release\pincel_core.wasm" (Join-Path $root "web\pincel.wasm") -Force
} finally {
    Pop-Location
}
if (Get-Command node -ErrorAction SilentlyContinue) {
    node (Join-Path $root "web\test.mjs")
}
Write-Host "web\pincel.wasm is ready."
