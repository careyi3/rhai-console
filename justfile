# List available recipes
default:
    @just --list

# Build the library and examples
build:
    cargo build --all-targets

# Format code and lint with clippy, treating warnings as errors
lint:
    cargo fmt
    cargo clippy --all-targets -- -D warnings

# Run the test suite
test:
    cargo test

# Check dependencies against the RustSec advisory database
audit:
    cargo audit

# Run the same checks as CI, without modifying files
ci:
    cargo fmt --all --check
    cargo clippy --all-targets -- -D warnings
    cargo test
    RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
    cargo audit

# Run the interactive demo REPL
demo:
    cargo run --example demo

# Regenerate the README screenshots (needs vhs: brew install vhs)
screenshots:
    cargo build --example demo
    vhs docs/screenshots/repl.tape
    vhs docs/screenshots/completion.tape
    vhs docs/screenshots/traceback.tape
    vhs docs/screenshots/logs.tape
