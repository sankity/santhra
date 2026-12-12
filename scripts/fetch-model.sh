#!/usr/bin/env bash
# Download and SHA-256 verify the default English streaming Zipformer model via santhra-cli.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
exec cargo run --locked --manifest-path "$ROOT/Cargo.toml" -p santhra-cli -- models download zipformer-en-20m
