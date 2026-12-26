# Task runner. `just` lists the recipes.

default:
    @just --list

# Formatting and lints
lint:
    cargo fmt --check
    cargo clippy --all-targets --locked -- -D warnings

# Unit and host tests
test:
    cargo test --locked

# The tests with the real face model: downloads it, then needs a picture of a face (see README)
test-model image:
    tools/fetch-models.sh linux-x86_64
    MOONBASE_FACE_DIR="{{ justfile_directory() }}/.cache/models/linux-x86_64" MOONBASE_FACE_IMAGE="{{ image }}" \
        cargo test --locked --test model -- --ignored --nocapture

build:
    cargo build --release --locked

# The Linux x64 folder and .tar.gz in dist/
package:
    #!/usr/bin/env bash
    set -euo pipefail
    tools/fetch-models.sh linux-x86_64
    export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="--remap-path-prefix=${HOME}=/build --remap-path-prefix=${PWD}=/src"
    cargo build --release --locked --target x86_64-unknown-linux-gnu
    tools/package.sh linux-x86_64 target/x86_64-unknown-linux-gnu/release/moonbase-director-podcast

# The Windows x64 folder and .zip in dist/, cross-compiled from WSL with cargo-xwin
[linux]
package-win:
    #!/usr/bin/env bash
    set -euo pipefail
    tools/fetch-models.sh windows-x86_64
    # Static CRT: the program itself needs no VCRUNTIME140.dll (ONNX Runtime does).
    export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="-C target-feature=+crt-static --remap-path-prefix=${HOME}=/build --remap-path-prefix=${PWD}=/src"
    cargo xwin build --release --locked --target x86_64-pc-windows-msvc
    tools/package.sh windows-x86_64 target/x86_64-pc-windows-msvc/release/moonbase-director-podcast.exe

# Write THIRD-PARTY-NOTICES.txt (needs cargo-about 0.9.3)
notices:
    cargo about generate --locked packaging/about.hbs --output-file THIRD-PARTY-NOTICES.txt

deny:
    cargo deny --locked check
