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
