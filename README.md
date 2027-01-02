# rusty-seat-service

Rusty Bidding Bot as a seat robot for the Brill daily events: a stateless BEN-compatible seat API (/bid from Rusty, /lead and /play from BEN).

This service follows the [bridge-craftwork service contract](../../docs/bridge-craftwork-plan.md#23-the-service-contract): JSON logs, `/healthz`, `/metrics`, gated `/dashboard`, env-var config.

**Hosting the seat yourself:** the combined image (Rusty plus BEN's CardBot in one container), [docs/combined-image.md](docs/combined-image.md).

## Local development

Rust testing happens directly in cargo on the host — no container needed:

```sh
cp .env.example .env             # then edit
just dev                          # cargo run, listens on localhost:8006
cargo test
```

> **About the `justfile`:** it's organized into three audience-scoped sections. *Universal* recipes (`dev`, `test`, `check`, `release`) work on any platform. *Apple Silicon Mac* recipes (`build`, `push`) drive a Colima/Rosetta cross-build pipeline for the maintainer's amd64 droplet. *Maintainer droplet* recipes (`deploy`, `logs`, `shell`, …) ssh to a local SSH alias (`bridge-droplet`) defined in the maintainer's personal `~/.ssh/config`. If you're forking this service, you can ignore sections 2 and 3 — `docker build .` works directly, [`.github/workflows/ci.yml`](.github/workflows/ci.yml) is platform-agnostic and produces images on GitHub's amd64 runners.

Endpoints once running:

- `http://localhost:8006/` — the seat API's health probe
- `http://localhost:8006/bid?...`, `/lead?...`, `/play?...` — the seat API ([docs/seat-api.txt](docs/seat-api.txt))
- `http://localhost:8006/healthz`
- `http://localhost:8006/metrics`
- `http://localhost:8006/dashboard?key=<DASHBOARD_SECRET>`

## Deploy

The Docker pipeline exists to build droplet-bound images; there is no native-arch build. Every `just build` produces a linux/amd64 image suitable for the droplet.

```sh
just deploy           # build amd64, push :dev to ghcr.io, restart on droplet
just logs             # tail droplet logs
```

For tagged releases:

```sh
just release v0.1.0
# wait for CI (.github/workflows/ci.yml) to build and push
just deploy-version v0.1.0
```

### Apple Silicon prereq

`just build` cross-compiles to linux/amd64. On Apple Silicon Macs, this needs Rosetta-via-VZ enabled in colima:

```sh
colima stop && colima start --vz-rosetta   # one-time; persists across reboots
```

Without `--vz-rosetta`, buildx falls back to QEMU which segfaults running rustc. See the comment block above `build:` in the justfile for detail.

If you need to verify the built image actually runs (rare — `cargo test` covers most concerns), `docker run` it locally; Rosetta will execute the amd64 image on Apple Silicon.

## Configuration

| Env var | Default | Purpose |
|---|---|---|
| `PORT` | `8006` | HTTP listen port |
| `LOG_LEVEL` | `info` | `debug` / `info` / `warn` / `error` |
| `LOG_FORMAT` | `json` | `json` for prod, `pretty` for local dev |
| `DATABASE_PATH` | `./data/rusty-seat-service.db` | SQLite file path |
| `RBB_PACK` | *unset* | Rule pack snapshot file (see below); unset: the compiled-in pack |
| `DASHBOARD_SECRET` | *unset* | Gate for `/dashboard?key=…` and `/deployments?key=…`; unset or empty turns both off (401) |

`RBB_PACK` (optional) is a rule pack snapshot file to bid with instead of the
pack compiled into the binary; the Docker images set it to the pack pinned in
`pack.ref`. If it is set and the file cannot be used (missing, not a pack, a
rule language the engine does not read, rules that do not compile) the service
does not start: it never falls back silently. `/version` reports `pack_id`,
`pack_rules_number`, `pack_source_commit` and `pack_origin` (`runtime` or
`compiled-in`). A rules-only release is a change to `pack.ref` and a tag:
docs/combined-image.md, "Pack-only release".

## ABRA (Thorvald's bridge-robot-arena)

`GET /` also answers ABRA's "Say who you are"
(https://github.com/ThorvaldAagaard/bridge-robot-arena, docs/SeatRobotApi.md),
with the query forms ABRA uses (`?eventType=match&...`) answering the same:

- `engine` "Rusty"; `version` is `<seat service> (rbb <engine>)`, so it changes
  when either does; `build` and `players: true` as before.
- `playsSystems`: exactly `["Rusty", "Rusty-21GF", "Rusty-Precision"]`
  (Seat Robot API §3, Several cards), `defaults.ourSystem` `"Rusty"`. The
  published names map to the internal stock cards: Rusty = Brill-GIB-BBO,
  Rusty-21GF = 21GF-DEFAULT, Rusty-Precision = Standard-Modern-Precision-KK.
  21GF-GIB is no longer offered. `RBB_CARD` still sets the default (shown
  under its public name; a card with none is listed first as itself).
- `nearest`: Rusty `["GIB-BBO", "21GF"]`, Rusty-21GF `["21GF", "GIB-BBO"]`,
  Rusty-Precision `["PRECISION"]`. `genericSystems` (our own extra, not in
  the spec) tags each card: GIB-BBO, 21GF, PRECISION.
- Flags, all stated: `players` true, `cc` true; `manualAlerts`,
  `dummyProgress`, `match`, `carding`, `samples`, `readings` false (not
  implemented). Left out: `readsSystems`, `cardings` (CardBot has no named
  carding), `preferred`.
- `GET /cc?system=<name>` answers that card's `.bbsa` from the bundled pack's
  stock cards (`text/plain`; the default's when `system` is missing, any
  case); an unknown name is a 404 with the list. The Brill-GIB-BBO and
  Precision cards also play from card JSON, which carries more than a `.bbsa`.

`/bid?ourSystem=<name>` plays that card (it wins over our own `card` extra).
The old internal names (Brill-GIB-BBO, 21GF-DEFAULT, 21GF-GIB,
Standard-Modern-Precision-KK) are still accepted for compatibility, never
listed; any other name is a 400 naming the list. `theirSystem` and the
carding parameters are ignored (we list none, so ABRA does not send them).
Requests without `ourSystem`, Brill's included, behave as before. Every
`/bid` answer carries `explanation` and `alert` (required since 2026-12-29).

## Service-specific routes

Add new routes in [`src/routes/`](src/routes/) and wire them up in [`src/main.rs`](src/main.rs).

## Service-specific runtime packages

If your service shells out to anything Debian-packaged (`mdbtools`, `ffmpeg`, `postgresql-client`, …), add it to `RUNTIME_PACKAGES` in the [Dockerfile](Dockerfile). Either edit the `ARG RUNTIME_PACKAGES=""` default or pass `--build-arg RUNTIME_PACKAGES="…"` at build time. The packages are installed in the runtime stage only — they don't bloat the builder.

Use [`record_event()`](src/observability/events.rs) for any domain-significant event — it writes to the SQLite `events` table *and* emits a JSON log line, so it shows up in both the dashboard and ops tooling.

## Sibling crate path-deps

If this service depends on another crate maintained as a sibling repo (e.g. `bridge-parsers`, `bridge-types`) and you want to keep editing both locally without round-tripping through git push/pull, use the buildx multi-context pattern. The container layout mirrors the developer-Mac layout — siblings live as sister directories of the service — so a single `[patch]` path works in both native cargo and inside Docker.

**Adding a sibling**, in four places:

1. **`Cargo.toml`** — declare the git source plus a `[patch]` override with a `../<name>` path:

   ```toml
   [dependencies]
   bridge-parsers = { git = "https://github.com/bridge-craftwork/bridge-parsers.git" }

   [patch."https://github.com/bridge-craftwork/bridge-parsers.git"]
   bridge-parsers = { path = "../bridge-parsers" }
   ```

2. **`justfile`** — add to `SIBLING_CONTEXTS`:

   ```
   SIBLING_CONTEXTS := "--build-context bridge-parsers=../bridge-parsers"
   ```

3. **`Dockerfile`** — uncomment / add the matching `COPY --from`:

   ```
   COPY --from=bridge-parsers . ./bridge-parsers/
   ```

4. **`.github/workflows/ci.yml`** — add the checkout step (in *both* jobs) and the `build-contexts:` entry in `build-and-push`. The action's `path:` value must match the directory the Dockerfile expects.

Why a single relative path works in both: Docker's `WORKDIR /workspace` plus `--build-context bridge-parsers=../bridge-parsers` puts the sibling at `/workspace/bridge-parsers/` and the service at `/workspace/<service>/`. The relative path between them is `../bridge-parsers`, identical to the developer-Mac layout where both repos live in `/Volumes/Express2T/Development/GitHub/`.

Layer ordering in the Dockerfile puts sibling COPYs *before* the service's source, so editing service code leaves the sibling layers cached. Combined with `cache-from: type=gha` in CI, sibling compilation reuses across builds whenever sibling source is unchanged.
