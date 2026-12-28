# Splash for Mesh

Run [Splash](https://github.com/incoai/splash), a fast Metal inference
engine, behind Mesh's OpenAI-compatible API. **Apple Silicon Macs only**
(macOS 26).

The plugin downloads a pinned Splash release (1.9.0, checksum-verified)
on first start, then runs `splash serve` on a private loopback port. Mesh
starts and stops it. Default model: **Inkling 2 Mini**
(`unsloth/Inkling-2-Mini-GGUF:UD-Q4_K_M`) with its DFlash2 draft, which
decodes at 110–165 tok/s on an M5 Max.

## Install

```sh
mesh-llm plugins install Mesh-LLM/splash-plugin
```

Add to `~/.mesh-llm/config.toml`:

```toml
[runtime]
mode = "on_demand"   # don't also load a built-in model

[[plugin]]
name = "splash"
args = ["serve"]
```

Run `mesh-llm serve`. The first start downloads Splash 1.9.2(~120 MB) and the
model (~18 GB incl. draft); later starts reuse them. Once loaded, the model
is listed in `curl http://127.0.0.1:9337/v1/models`.

## Options

- `--model OWNER/REPO[:VARIANT]`: any model Splash supports
  (`args = ["serve", "--model", "unsloth/Qwen3.6-35B-A3B-GGUF:UD-Q4_K_M"]`).
- `--context N`: max context tokens (Splash picks from memory by default).
- Anything after `--` goes to `splash serve` verbatim, e.g.
  `args = ["serve", "--", "--kv-format", "bf16"]`.
- `--runtime DIR`: use an already-unpacked Splash release.
- Splash runtime: `~/.mesh-llm/runtimes/splash-1.9.2`. Weights:
  `~/Library/Application Support/Splash/models`. Both survive plugin
  uninstall. `HF_TOKEN` is honoured.

Mesh routes to Splash as one local endpoint; it does not split the model
across nodes. Splash is Apache-2.0; model weights carry their own licenses.

## Development

`cargo test`, `cargo clippy --all-targets -- -D warnings`,
`scripts/package.sh` builds `dist/splash-aarch64-apple-darwin.tar.gz`.
`python3 scripts/acceptance.py --base-url http://127.0.0.1:9337/v1`
checks chat, tool calls and streaming against a running Mesh.

## Measured through Mesh (M5 Max, 0.1.0)

Streaming via Mesh's API, 600 completion tokens, temperature 0:

| prompt | TTFT | decode |
|---|---|---|
| Rust parser + tests | 0.05 s | 168–170 tok/s |
| TCP explainer | 0.06 s | 103–107 tok/s |
| short story | 0.07 s | 93–117 tok/s |

Same as hitting Splash directly (169 / 101 / 102). Speed comes from the
DFlash2 draft, so it varies with how predictable the text is.

## Releases and Splash updates

CI (`ci.yml`) runs fmt, clippy, tests and packaging on every PR and push.
`splash-update.yml` checks Splash's GitHub releases weekly (Splash
offers no webhook) and opens a PR pinning the new version and checksum
with a patch bump. CI validates the new Splash 1.9.2(checksum, layout, the serve
flags we use, Inkling support); `scripts/e2e-local.sh` on an Apple Silicon Mac
checks real inference through Mesh at >= 100 tok/s. Merge it, then `git tag vX.Y.Z <merge-sha> && git push
origin vX.Y.Z`; `release.yml` builds and publishes the archive.
