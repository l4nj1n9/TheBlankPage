# Build everything (web assets + Rust binary).
build: web
    cargo build

# Build web assets (requires npm).
web:
    cd web && npm ci && npm run build

# Run checks.
test:
    cargo test

fmt:
    cargo fmt

# Reset DB, build web assets, run server, open browser.
init-run:
    rm -f data/the-blank-page.db*
    cd web && npm ci && npm run build
    (sleep 2 && xdg-open "http://127.0.0.1:${PORT:-3000}") &
    cargo run
