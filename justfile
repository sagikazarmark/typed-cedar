set lazy
set default-list
set ignore-comments

# Run the CI jobs.
ci: fmt clippy test package doc audit deny

# Check formatting.
fmt:
    cargo fmt --all --check

# Run clippy.
clippy:
    cargo clippy --workspace --all-targets --all-features --locked -- --deny warnings

# Run the test suite.
test:
    cargo test --workspace --all-features --locked

# `cargo publish` without uploading, as the Release workflow packages: catches files missing from
# the packages.
package:
    cargo publish --dry-run --workspace --locked

# Build the docs, failing on warnings.
[env("RUSTDOCFLAGS", "--deny warnings")]
doc:
    cargo doc --workspace --all-features --no-deps --locked

# Audit Cargo.lock for vulnerable crates.
audit:
    cargo audit

# Check licenses, advisories and sources.
deny:
    cargo deny check
