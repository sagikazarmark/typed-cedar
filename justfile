set lazy
set default-list
set ignore-comments

# Run the CI jobs.
ci: check-workflows fmt clippy test client package doc audit deny

# Check formatting.
fmt:
    cargo fmt --all --check

# Run clippy.
clippy:
    cargo clippy --workspace --all-targets --all-features --locked -- --deny warnings

# Run the test suite.
test:
    cargo test --workspace --all-features --locked

# Test the client separately: the server would enable the engine through feature unification.
client:
    #!/usr/bin/env bash
    set -eu
    cargo test -p client --locked
    cargo check -p client --locked --target wasm32-unknown-unknown
    cargo check -p typed-cedar --locked --no-default-features --features engine
    RUSTDOCFLAGS="--deny warnings" cargo doc -p typed-cedar --no-default-features --no-deps --locked
    for target in "$(rustc -vV | sed -n 's/^host: //p')" wasm32-unknown-unknown; do
        tree=$(cargo tree -p client --locked --target "$target" -e normal,no-proc-macro --prefix none \
            --features typed-cedar/ipaddr,typed-cedar/decimal,typed-cedar/datetime)
        if grep -q '^cedar-policy ' <<< "$tree"; then
            echo "Unexpected cedar-policy dependency on $target" >&2
            exit 1
        fi
    done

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

# Validate GitHub Actions workflows.
check-workflows:
    actionlint .github/workflows/*.yaml
