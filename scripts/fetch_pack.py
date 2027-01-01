#!/usr/bin/env python3
"""Fetch the pinned rule pack for the image (pack.ref) and write the file the
service loads at run time (RBB_PACK).

    python3 scripts/fetch_pack.py [--ref pack.ref] [--out pack/pack.json]
    python3 scripts/fetch_pack.py --pin COMMIT      # print the pack.ref lines for a commit
    python3 scripts/fetch_pack.py --from-dir DIR    # use DIR/pack.json + manifest.json (tests)

Fetches only from raw.githubusercontent.com/<repo>/<commit>/ of the pack's
own repository (bridge-craftwork/bridge-common-conventions), by commit, so
the bytes cannot change; both files are checked against the sha256 in
pack.ref. Then the same transformation rbb's scripts/sync_pack.py applies to
the compiled-in copy: drop the test and notes files, record `source_commit`
and `rules_number` from the manifest. So a pack fetched at the commit the
compiled-in copy came from is byte-identical to it.
"""
import argparse
import hashlib
import json
import pathlib
import re
import sys
import tomllib
import urllib.request

def seat_rbb_tag(cargo_toml: str = "Cargo.toml") -> str:
    """The rbb tag the seat's engine is pinned to (rbb-engine in Cargo.toml)."""
    for line in pathlib.Path(cargo_toml).read_text().splitlines():
        if line.startswith("rbb-engine"):
            m = re.search(r'tag\s*=\s*"v?([^"]+)"', line)
            if m:
                return m.group(1)
    sys.exit(f"{cargo_toml}: no rbb-engine tag")


def check_engine(manifest: dict, ref: dict, cargo_toml: str, allow: bool) -> None:
    """The pack's CI checked it with an rbb; it must be the seat's engine
    (`checked_with` is "rbb X.Y.Z (rule language N)"), unless pack.ref says
    `allow_engine_mismatch` (with `mismatch_reason`) or --allow-engine-mismatch
    is given for this run."""
    want = seat_rbb_tag(cargo_toml)
    m = re.match(r"rbb (\S+)", manifest.get("checked_with", ""))
    got = m.group(1) if m else None
    if got == want:
        return
    msg = (f"the pack was checked with rbb {got or manifest.get('checked_with')!r}, "
           f"but the seat's engine is rbb {want} (Cargo.toml)")
    if ref.get("allow_engine_mismatch") or allow:
        why = ref.get("mismatch_reason", "(no reason recorded)")
        print(f"warning: {msg}; allowed by pack.ref/flag: {why}", file=sys.stderr)
        return
    sys.exit(f"pack.ref: {msg}. Pin a pack checked with this engine, or accept it "
             "explicitly: allow_engine_mismatch = true and mismatch_reason = \"...\" "
             "in pack.ref (or --allow-engine-mismatch for one run).")


ALLOWED_REPO = "bridge-craftwork/bridge-common-conventions"
KEPT = (".bid", ".toml")


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def fetch(repo: str, commit: str, name: str) -> bytes:
    url = f"https://raw.githubusercontent.com/{repo}/{commit}/{name}"
    with urllib.request.urlopen(url, timeout=120) as r:
        return r.read()


def transform(pack_raw: bytes, manifest_raw: bytes) -> str:
    pack = json.loads(pack_raw)
    manifest = json.loads(manifest_raw)
    if not pack.get("stock_cards"):
        sys.exit("this snapshot has no stock_cards")
    files = {n: t for n, t in pack.pop("files").items() if n.endswith(KEPT)}
    out = {
        "generated_from": "bridge-common-conventions pack.json (do not edit: python3 scripts/sync_pack.py)",
        "source_commit": manifest["source_commit"],
        "rules_number": manifest["rules_number"],
        **pack,
        "files": files,
    }
    return json.dumps(out, indent=1, ensure_ascii=False) + "\n"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ref", default="pack.ref")
    ap.add_argument("--out", default="pack/pack.json")
    ap.add_argument("--pin", metavar="COMMIT")
    ap.add_argument("--cargo-toml", default="Cargo.toml")
    ap.add_argument("--allow-engine-mismatch", action="store_true",
                    help="accept a pack checked with another rbb than the seat's (say why in pack.ref)")
    ap.add_argument("--from-dir", metavar="DIR")
    a = ap.parse_args()

    ref = tomllib.loads(pathlib.Path(a.ref).read_text()) if not a.pin else {}
    repo = ref.get("repo", ALLOWED_REPO)
    if repo != ALLOWED_REPO:
        sys.exit(f"pack.ref: repo must be {ALLOWED_REPO}, not {repo}")
    commit = a.pin or ref["commit"]
    if len(commit) != 40 or any(c not in "0123456789abcdef" for c in commit):
        sys.exit("pack.ref: commit must be a full 40-character commit hash")

    if a.from_dir:
        d = pathlib.Path(a.from_dir)
        pack_raw, manifest_raw = (d / "pack.json").read_bytes(), (d / "manifest.json").read_bytes()
    else:
        pack_raw, manifest_raw = fetch(repo, commit, "pack.json"), fetch(repo, commit, "manifest.json")
    got = {"pack_sha256": sha256(pack_raw), "manifest_sha256": sha256(manifest_raw)}
    manifest = json.loads(manifest_raw)

    if a.pin:
        m = re.match(r"rbb (\S+)", manifest.get("checked_with", ""))
        if (m.group(1) if m else None) != seat_rbb_tag(a.cargo_toml):
            print(f"# checked with {manifest.get('checked_with')!r}, not the seat's rbb {seat_rbb_tag(a.cargo_toml)}:\n"
                  "# add allow_engine_mismatch = true and mismatch_reason = \"...\" below, or pin another pack", file=sys.stderr)
        print(f'repo = "{repo}"\ncommit = "{commit}"')
        print(f'pack_sha256 = "{got["pack_sha256"]}"\nmanifest_sha256 = "{got["manifest_sha256"]}"')
        print(f'source_commit = "{manifest["source_commit"]}"\nrules_number = {manifest["rules_number"]}')
        return

    bad = [k for k, v in got.items() if ref.get(k) != v]
    if not a.from_dir and bad:
        sys.exit(f"pack.ref: checksum mismatch for {', '.join(bad)} at {commit} "
                 f"(pack.ref says {[ref.get(k) for k in bad]}, fetched {[got[k] for k in bad]})")
    if (manifest["source_commit"], manifest["rules_number"]) != (ref.get("source_commit"), ref.get("rules_number")) and not a.from_dir:
        sys.exit("pack.ref: source_commit / rules_number do not match the fetched manifest")

    check_engine(manifest, ref, a.cargo_toml, a.allow_engine_mismatch)
    text = transform(pack_raw, manifest_raw)
    out = pathlib.Path(a.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(text)
    print(f"{out}: rules number {manifest['rules_number']}, from {manifest['source_commit']} "
          f"(published {commit[:12]}), sha256 {sha256(text.encode())[:16]}")


if __name__ == "__main__":
    main()
