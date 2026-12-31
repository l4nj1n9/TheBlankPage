# Build the server binary (frontend assets in static/ are native, no build step).
build:
    cargo build --release

# Run all tests (including browser-JS cross-checks via test-only Boa JS engine).
test:
    cargo test --offline

# Check formatting.
fmt-check:
    cargo fmt --check

fmt:
    cargo fmt

# Reset local dev DB, run server, open browser.
init-run:
    rm -f data/the-blank-page.db*
    (sleep 2 && xdg-open "http://127.0.0.1:${PORT:-3000}") &
    cargo run
