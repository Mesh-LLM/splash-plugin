#!/bin/bash
set -euo pipefail
[[ $(uname -s) == Darwin && $(uname -m) == arm64 ]]
cd "$(dirname "$0")/.."
cargo build --locked --release
rm -rf dist && mkdir -p dist/splash
cp target/release/splash plugin.toml README.md LICENSE dist/splash/
codesign --force --sign - dist/splash/splash
dist/splash/splash serve --help >/dev/null
a=splash-aarch64-apple-darwin.tar.gz
tar -czf dist/$a -C dist splash
(cd dist && shasum -a 256 $a > $a.sha256)
echo dist/$a
