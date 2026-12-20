#!/bin/bash
# Real inference check on an Apple Silicon Mac (macOS 26): install the built
# archive into a throwaway Mesh HOME, serve Inkling 2 Mini, run acceptance and
# require >= MIN_TPS decode. Reuses ~/Library/Application Support/Splash weights.
set -euo pipefail
cd "$(dirname "$0")/.."; root=$PWD; min=${MIN_TPS:-100}; model=unsloth/Inkling-2-Mini-GGUF:UD-Q4_K_M
scripts/package.sh >/dev/null
t=$(mktemp -d); export HOME=$t MESH_LLM_OWNER_PASSPHRASE=e2e-only
mkdir -p "$t/Library/Application Support" "$t/.mesh-llm"
ln -s "$(eval echo ~"$USER")/Library/Application Support/Splash" "$t/Library/Application Support/Splash"
mesh-llm plugins install --archive "$root/dist/splash-aarch64-apple-darwin.tar.gz" --name splash >/dev/null
printf '[runtime]\nmode = "on_demand"\n\n[[plugin]]\nname = "splash"\nargs = ["serve"]\n' > "$t/.mesh-llm/config.toml"
mesh-llm serve --port 9457 --console 3157 >"$t/host.log" 2>&1 </dev/null & host=$!
trap 'kill $host; wait $host 2>/dev/null; rm -rf "$t"' EXIT
for _ in $(seq 3600); do curl -sf localhost:9457/v1/models | grep -q Inkling && break; sleep 1; done
python3 scripts/acceptance.py --base-url http://127.0.0.1:9457/v1 --model "$model"
python3 - "$model" "$min" <<'P'
import json,sys,time,urllib.request
model,mn=sys.argv[1],float(sys.argv[2]); best=0
for p in ["Write a Rust function that parses an INI file into a HashMap, with unit tests.","Explain how TCP congestion control works, in about 400 words."]:
    b=json.dumps(dict(model=model,messages=[{"role":"user","content":p}],max_tokens=600,temperature=0,stream=True,stream_options={"include_usage":True})).encode()
    first=None;n=0
    with urllib.request.urlopen(urllib.request.Request("http://127.0.0.1:9457/v1/chat/completions",b,{"Content-Type":"application/json"}),timeout=300) as r:
        for l in r:
            l=l.decode().strip()
            if not l.startswith("data: {"): continue
            c=json.loads(l[6:]); first=first or (time.time() if c.get("choices") else None)
            n=c.get("usage",{}).get("completion_tokens",n) if c.get("usage") else n
    tps=(n-1)/(time.time()-first); best=max(best,tps); print(f"{tps:.1f} tok/s")
assert best>=mn, f"decode {best:.1f} < {mn} tok/s"
print("e2e PASS")
P
