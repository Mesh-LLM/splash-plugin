#!/bin/bash
# Pin the latest Splash release; bump plugin patch version. Prints new tag or nothing.
set -euo pipefail
cd "$(dirname "$0")/.."
latest=$(gh release view -R incoai/splash --json tagName -q .tagName)
current=$(sed -n 's/^const SPLASH_VERSION: &str = "\(.*\)";/\1/p' src/main.rs)
[[ $latest == "$current" ]] && exit 0
asset="splash-$latest-arm64-macos26.tar.gz"
sha=$(curl -fsSL "https://github.com/incoai/splash/releases/download/$latest/$asset.sha256" | awk '{print $1}')
[[ $sha =~ ^[0-9a-f]{64}$ ]]
sed -i.bak -e "s/^const SPLASH_VERSION: &str = .*/const SPLASH_VERSION: \&str = \"$latest\";/" \
  -e "s/^const SPLASH_ASSET: &str = .*/const SPLASH_ASSET: \&str = \"$asset\";/" \
  -e "s/^const SPLASH_SHA256: &str = .*/const SPLASH_SHA256: \&str = \"$sha\";/" src/main.rs
v=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
new="${v%.*}.$(( ${v##*.} + 1 ))"
perl -0pi -e "s/^version = \"\Q$v\E\"/version = \"$new\"/m" Cargo.toml
sed -i.bak "s/^version = \"$v\"/version = \"$new\"/" plugin.toml
sed -i.bak "s/Splash [0-9.]*\([ ,(]\)/Splash $latest\1/g; s/splash-[0-9.]*\`/splash-$latest\`/g" README.md
rm -f ./*.bak src/*.bak
cargo update -p splash-plugin --offline >/dev/null 2>&1 || cargo update -p splash-plugin >/dev/null
echo "v$new splash $latest"
