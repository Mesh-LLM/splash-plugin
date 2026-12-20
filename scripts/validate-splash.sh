#!/bin/bash
# Check the pinned Splash release still fits this plugin: checksum, layout,
# the `splash serve` flags we pass, and Inkling support. No weights needed.
set -euo pipefail
cd "$(dirname "$0")/.."
v=$(sed -n 's/^const SPLASH_VERSION: &str = "\(.*\)";/\1/p' src/main.rs)
asset=$(sed -n 's/^const SPLASH_ASSET: &str = "\(.*\)";/\1/p' src/main.rs)
sha=$(sed -n 's/^const SPLASH_SHA256: &str = "\(.*\)";/\1/p' src/main.rs)
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
curl -fsSL -o "$t/s.tgz" "https://github.com/incoai/splash/releases/download/$v/$asset"
echo "$sha  $t/s.tgz" | shasum -a 256 -c -
mkdir "$t/s"; tar -xzf "$t/s.tgz" -C "$t/s" --strip-components=1
for f in install/launcher.py python/bin/python3 engine/splash; do test -e "$t/s/$f" || { echo "missing $f"; exit 1; }; done
help=$(cd "$t/s" && PYTHONPATH=. python/bin/python3 install/launcher.py serve --help)
for flag in --model --host --port --no-webui --max-context; do
  grep -q -- "$flag" <<<"$help" || { echo "splash serve lost $flag"; exit 1; }
done
grep -qi inkling "$t/s/install/families.py" "$t/s/install/suggested-models.tsv" || { echo "no Inkling support"; exit 1; }
echo "Splash $v validated"
