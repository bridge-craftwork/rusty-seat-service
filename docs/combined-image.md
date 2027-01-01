# The combined image: Rusty and CardBot in one container

`ghcr.io/bridge-craftwork/rusty-seat-service:vX.Y.Z-combined` is a complete
Brill seat robot in a single container: Rusty answers `/bid`, and BEN's
CardBot (`ghcr.io/lorserker/ben-cardbot:0.9.0.8`, inside the image) answers
`/lead` and `/play`. It needs nothing else: no BEN, no droplet, no other
service. It is public on GHCR; no login.

```sh
docker pull ghcr.io/bridge-craftwork/rusty-seat-service:v0.7.0-combined
docker run -d --name rusty-seat --restart unless-stopped -p 8006:8006 \
  ghcr.io/bridge-craftwork/rusty-seat-service:v0.7.0-combined
```

Then the seat API ([seat-api.txt](seat-api.txt)) is at `http://<host>:8006/`
(`/bid`, `/lead`, `/play`, and `GET /`). Put TLS in front of it as for any
other seat. `:latest-combined` follows the newest release;
`:main-combined` is our development build, not for events.

## Architecture

**linux/amd64.** CardBot has been published for linux/amd64 and linux/arm64
under one tag since 0.9.0.8, but our CI still builds this image for amd64
only (`platforms` in `.github/workflows/ci.yml`; an arm64 build of the seat
service under QEMU is slow, so it waits). On an Apple Silicon Mac it runs
under Rosetta or QEMU emulation, fine for a test, not for production.

**Solver threads.** CardBot's double-dummy solver sizes its threads from
the host's cores, which a container sees in full even under `--cpus`. The
image sets `DDS_MAX_THREADS=1` (CardBot 0.9.0.8 reads it); a host with
cores to spare raises it with `-e DDS_MAX_THREADS=N`.

## Ports and processes

- **8006** (`PORT`) is the only port to publish: the seat service.
- CardBot listens on **127.0.0.1:8085** inside the container and is never
  reached from outside; the seat service forwards `/lead` and `/play` to it
  with the query string as it came.
  `docker ps` lists `8085/tcp` because CardBot's base image declares it;
  nothing outside the container can reach it, so don't publish it.
- `scripts/combined-start.sh` (the image's `CMD`) starts CardBot, waits until
  it answers (about a second), then starts the seat service. If either
  process exits, the other is stopped and the container exits, so a restart
  policy (`--restart unless-stopped`, or your orchestrator's) brings both
  back together.

## Configuration

Everything has a default; `docker run -p 8006:8006 <image>` is the whole
configuration for the Brill seat.

| Env var | Default | What it does |
|---|---|---|
| `RBB_CARD` | `Brill-GIB-BBO` | The card every seat plays: Brill playing the GIB-BBO system, as on the Brill dailies (21GF-GIB plus what Brill plays, and GIB-BBO's differences: a partner who never corrects an ambiguous keycard answer). v0.12.10 made it Standard-Modern-Precision-KK for the 2026 Brill Cup (a robot plays its default card there); v0.12.11 restored Brill-GIB-BBO. `Brill` is Brill's own default system, for a host whose Brill robots play it. A request may name another stock card with `card=` (an unknown name is a 400 listing them). |
| `RBB_PACK` | `/app/pack/pack.json` (set in the image) | The rule pack the service bids with: the snapshot pinned in `pack.ref`, fetched at build. Unset, the service bids with the pack compiled into the binary (what a local `cargo run` does). A file that is missing, not a pack, or in a rule language the engine does not read stops the start-up with the reason; there is no fall-back to the compiled-in rules. See "Pack-only release". |
| `PORT` | `8006` | The seat service's port. |
| `LOG_LEVEL` | `info` | `debug` / `info` / `warn` / `error`. |
| `LOG_FORMAT` | `json` | One JSON line per event on stdout; `pretty` for reading by eye. |
| `DATABASE_PATH` | `/data/rusty-seat-service.db` | SQLite file: each `/bid` as an event, and the deployment history. Mount a volume on `/data` to keep it across containers; without one it lives and dies with the container, which is fine. |
| `DASHBOARD_SECRET` | unset | Unset, `/dashboard` and `/deployments` answer 401. Set it to read them with `?key=<secret>`. |
| `PLAYER_IMAGE`, `PLAYER_VERSION` | the CardBot image baked in, and its tag | Only what `/version` reports for the card player. Leave them alone. |
| `BEN_URL`, `CARDBOT_PORT` | `http://127.0.0.1:8085`, `8085` | Where CardBot listens and the seat service forwards. Change only `CARDBOT_PORT`, and only if 8085 clashes inside the container. |

Alerts follow the WBF (artificial calls alerted, no announcements); it is not
configurable. Scoring (`matchtype`) reaches Rusty's bidding; CardBot plays the
same way at IMPs and MP.

## Health

- `GET /healthz` is the seat service's liveness (200, `{"status": "ok", ...}`).
- `GET /` is the seat API's probe (200, with the engine, version and build).
- The image's own `HEALTHCHECK` checks both the seat service and CardBot every
  30 s, so `docker ps` shows `unhealthy` if either stops answering.
- `GET /metrics` is Prometheus text.

## Resources

- **Memory:** about 250 MB when idle after start-up, about 570 MB once
  CardBot has played a few boards; it settles there. 1 GB for the container
  is comfortable.
- **CPU:** one core is enough. `/bid` takes 0.05-0.2 s; a `/lead` or `/play`
  takes CardBot well under a second. Requests are served concurrently; the
  seat holds no state between requests.
- **Start-up:** a few seconds to the first answer (CardBot loads its models
  in about a second, Rusty compiles its rules in well under one).

## Which version is running

`GET /version` (public) names everything that decides a call or a card:

- `rbb_version`, `rbb_tag`, `rbb_commit`: Rusty (rusty-bidding-bot), which
  makes the calls;
- `pack_id`, `pack_rules_number`, `pack_source_commit`, `pack_origin`: the
  rule pack in force: its id (rules number and a hash of the text), rules
  number, the bridge-common-conventions commit it was built from, and where
  it came from (`runtime`: the file `RBB_PACK` names, which the image sets;
  `compiled-in`: the copy inside the binary). `rbb_*` is the engine; the
  rules are `pack_*`;
- `card`: the card in force (`RBB_CARD`);
- `player_image`, `player_version`: the card player, e.g.
  `ghcr.io/lorserker/ben-cardbot:0.9.0.8` and `0.9.0.8`;
- `git_describe`, `git_sha`, `image_tag`: this image (e.g. `v0.7.0`,
  `v0.7.0-combined`).

`GET /` carries the same fields. `docker inspect` shows the OCI labels
`org.opencontainers.image.version` and `.revision`.

## Pack-only release

The rules (bridge-common-conventions) are read when the service starts, from
the file `RBB_PACK` names, so a change to the rules alone reaches Brill with a
release of this repository and no rusty-bidding-bot release. The engine
(`rbb-engine`, pinned in `Cargo.toml`) is unchanged; the image's pack is the
one in `pack.ref`.

1. **Choose the pack.** The pack's CI publishes a snapshot to its `published`
   branch only when every check and every `.test` case passed. Take a commit
   of that branch (its head, or an earlier one). Read its `manifest.json`:
   `rule_language_version` must be one this engine reads
   (`rbb_engine::LANGUAGE_VERSION`, 12 in rbb v0.33.0; the service refuses
   to start otherwise), and `checked_with` shows the engine the pack's CI
   ran. **The engine must match:** `scripts/fetch_pack.py` (and CI, and the
   image build) refuse a pack whose `checked_with` rbb version is not the
   `rbb-engine` tag in `Cargo.toml`, because the pack's `.test` cases passed
   on that engine only. A pack checked with a newer engine is an engine
   release, not a pack-only one. The only way past it is explicit:
   `allow_engine_mismatch = true` with a `mismatch_reason` in `pack.ref`
   (the current pin uses it: rules 74 is byte-identical to what rbb v0.33.0
   compiles in, though its CI ran rbb 0.32.0). Prefer re-pinning to a pack
   checked with our engine.
2. **Pin it.** `python3 scripts/fetch_pack.py --pin <published commit>` prints
   the new `pack.ref` (commit, the sha256 of `pack.json` and `manifest.json`,
   rules number, source commit). Paste it over `pack.ref`.
3. **Check it here.** `python3 scripts/fetch_pack.py --out /tmp/pack.json`
   fetches and verifies it; CI does the same on the pull request and then
   loads it with `cargo test` (`RBB_PACK_FILE`), which is the
   "engine reads this pack" check. Locally:
   `RBB_PACK_FILE=/tmp/pack.json cargo test --test runtime_pack`.
4. **Pull request, merge.** Title it "Pack: rules N". Nothing else changes, so
   the diff is `pack.ref` only.
5. **Tag** `vX.Y.Z` on main (see the repo's release notes for the numbering).
   The tag builds `:latest-combined`; Thorvald's hosts pull it at 06:15
   Copenhagen.
6. **Check it after the hosts pull:** `GET /version` shows `pack_origin:
   runtime`, the new `pack_id`, `pack_rules_number` and `pack_source_commit`
   with `rbb_tag` unchanged from the last release. That is what a pack-only
   release looks like in the deployment history (`/deployments`): a new row
   with the same `rbb_*` fields and a new `pack_*`.

To go back, tag the previous release again (its image has the previous
`pack.ref`), or pin the old pack commit and release.

Every rbb release (a move of the `rbb-*` tags) also re-pins `pack.ref`. A release that moves the `rbb-*` tags in `Cargo.toml` is an engine release and
should also re-pin `pack.ref` to a pack checked with that engine; the
compiled-in pack (whatever rbb's `pack/pack.json` held at that tag) is then
only the fallback for a build that sets no `RBB_PACK`, such as `cargo run`.

## Building it yourself

```sh
docker build --platform linux/amd64 -f Dockerfile.combined -t rusty-seat-combined .
```

`--build-arg CARDBOT_IMAGE=ghcr.io/lorserker/ben-cardbot:<tag>` builds it on
another CardBot release. CI builds and pushes it on every push to `main`
(`:main-combined`) and every `v*` tag (`:vX.Y.Z-combined`, `:latest-combined`),
next to the plain image (`:vX.Y.Z`, which needs a card player at `BEN_URL`).
