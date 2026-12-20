#!/bin/bash
set -euo pipefail
[[ $(uname -s) == Darwin && $(uname -m) == arm64 ]]
cd "$(dirname "$0")/.."
cargo build --locked --release
rm -rf dist && mkdir -p dist/splash-plugin
cp target/release/splash-plugin plugin.toml README.md LICENSE dist/splash-plugin/
codesign --force --sign - dist/splash-plugin/splash-plugin
dist/splash-plugin/splash-plugin serve --help >/dev/null
a=splash-plugin-aarch64-apple-darwin.tar.gz
tar -czf dist/$a -C dist splash-plugin
(cd dist && shasum -a 256 $a > $a.sha256)
echo dist/$a
