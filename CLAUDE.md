# rusty-seat-service

Rusty Bidding Bot as a **seat robot** in the Brill daily events
(https://brill.aalborgdata.dk/). It is a stateless HTTP service implementing the
**BEN-compatible seat API**:
- `/bid` comes from Rusty: `rbb-engine` with its embedded rules and stock cards.
- `/lead` and `/play` are forwarded to **BEN**, which already runs on the droplet.

Planned prod: `rusty-seat.bridge-craftwork.com`, port **8006**, image
`ghcr.io/bridge-craftwork/rusty-seat-service`. The repo was scaffolded on
2026-10-06 from `bridge-craftwork-platform/templates/service-rust`, with the
infra (git-dep Dockerfile, CI, dev-build.sh, justfile) from
`bridge-solver-service`. **Nothing is implemented yet.** This file is the brief
for the session that builds it.

## Why

Thorvald Aagaard (Brill's author; maintainer of BEN; netbridge.dk) posted to
bridge-dev on 2026-10-04 asking for more engines in the daily events:
- There are four eight-board events a day, scored in cross-IMPs or MP. They open
  at 12:00 and close at 06:00 Danish time.
- Eight robots play now: Brill, BEN, Lia, RoboBridge, BBO Ben, WBridge5, BBA and
  Pidgin.
- A robot entrant sits **South**, with **three Brill robots** in the other seats.
  Brill plays the **2/1 GIB plays on BBO**.
- Each morning the author gets a mail with the engine's placings and **the whole
  field's PBN**.

Rick wants to enter Rusty with BEN playing the cards. For rusty-bidding-bot,
this is a daily outside benchmark that needs no BBA runs: eight engines plus
humans on the same boards. It also tests whether we read a partner's system
correctly. Thorvald plans to let users choose their robot partner "and with it
the system", and that is rusty-bidding-bot's goal: a bot that plays *your*
convention card.

## The contract

**`docs/seat-api.txt` is the specification**, copied verbatim on 2026-10-06 from
https://brill.aalborgdata.dk/seat-api.txt (the HTML page loads that file). The
spec asks to be copied as it stands, so **never edit it**. Re-fetch it to update
(`curl -sL https://brill.aalborgdata.dk/seat-api.txt -o docs/seat-api.txt`) and
read the diff. Read all of it before writing code. The essentials:
- Three GETs, `/bid`, `/lead` and `/play`, plus `GET /` returning 200. Every
  request carries the whole position, so the server keeps no state (§6).
- Encodings (§3):
  - `hand` is `S.H.D.C`, always the original 13 cards, even during the play.
  - `ctx` is two-character tokens from the dealer: `1S`, `1N`, `--` pass, `Db`
    double, `Rd` redouble.
  - `vul` is `None`/`NS`/`EW`/`All`; also accept `Both` and an empty value.
  - `matchtype` (also called `tournament` or `scoring`) is `IMP` by default or
    `MP`.
  - `meanings` is a JSON array of the opponents' alerts, index-aligned with
    `ctx`.
  - `board` (also called `dealno`) is opaque.
- The `/bid` response is `{"bid": "2S", "alert": false, "explanation": "..."}`.
  **Explain every call, not only alerts (§5)**: Brill parses suit lengths, HCP
  ranges, artificiality and forcing status from that text, and its own bidding
  and card sampling depend on it.
- CORS: send `Access-Control-Allow-Origin: *`. The site calls us from the
  browser, so this is the one thing that works from `curl` and fails from
  their page (§4).
- Errors (§6): **never** fabricate a legal-but-arbitrary call or card to avoid
  an error. Return the error.
- The dummy convention, and `declaresForPartner` (§4, `/play`): the requested
  seat may be N, with N's hand.
- Run the §9 conformance checklist before handing over a URL. §11 lists what to
  tell Thorvald.

## Architecture

```
browser (Brill site) --GET /bid---> rusty-seat-service --> rbb_engine (in-process, embedded rules)
                    --GET /lead--->        |  forward query string unchanged
                    --GET /play--->        +--> BEN gameapi.py (prod: http://ben:8085 on bridge-net)
```

- **`/bid`**: parse the query, build the auction from `ctx` and `dealer`, ask
  the engine for this seat's call, and answer with `bid`, `alert` and
  `explanation`.
  - **Card:** both sides play Brill's 2/1, so use the stock card `21GF-GIB` for
    all four seats (env `RBB_CARD`, default `21GF-GIB`).
  - Rusty can play any card. Offer a `card=` query parameter (a stock card name)
    as an extra in the §11 "per-engine bag". Answering §11.7 that way is a
    feature Thorvald asked about.
  - `meanings`: ignore it at first, and say so in §11.5. Using it later means
    adjusting how we read the opponents' calls, which is engine work in
    rusty-bidding-bot.
- **`/lead`, `/play`**: forward the query string unchanged to `BEN_URL`, and
  return BEN's JSON as it is, keeping `card` and dropping nothing.
  - **BEN** is `ghcr.io/lorserker/ben-play:0.8.7.7`, running `gameapi.py`. It
    serves the same contract, so forwarding is all it takes.
  - **On the droplet** it is the `ben` service on `bridge-net`
    (`127.0.0.1:8003` on the host). Its public hostname is
    `ben.bridge-craftwork.com`; check whether that is exposed before relying on
    it for local tests.
  - **For local development**, run the image with Docker (see
    `bridge-craftwork-platform/droplet/docker-compose.yml`, service `ben`, for
    the exact command line and config).
- **Explanations**: the engine already knows each call's meaning: the rule's
  description, what it `shows` (lengths, HCP, balanced) and its flags (alert,
  artificial, forcing).
  - Turn that into short text in the style of the spec's examples ("5+ spades,
    12-21 HCP", "3-card support, 6-9 HCP"), plus "artificial" / "forcing" where
    they apply.
  - Read §5 for what Brill parses.
- **Template parts**: keep `/healthz`, `/metrics`, the JSON logs and env-var
  config (the platform's service contract). The SQLite events table and the
  `/dashboard` are optional. Logging each decision there (board, seat, ctx,
  call, rule) would make a useful daily audit. `DASHBOARD_SECRET` is required
  by `config.rs` as the template stands.

### Where to look in rusty-bidding-bot (`../rusty-bidding-bot`)

- `crates/assets/src/lib.rs`: `RULE_FILES`, `MANIFEST`, `FIELDS`, `BBSA_MAP`,
  `card(name)`. These are the embedded rules and stock `.bbsa` cards, compiled
  with `rbb_engine::compile_rules(MANIFEST, FIELDS, BBSA_MAP, RULE_FILES)`. The
  release `rbb` and the WASM build bid this way; nothing is read from disk.
- `crates/wasm/src/api.rs`: `create_engine`, `bid`, `meaning` and `auction`.
  **This is the model for the handler**: a stateless JSON request (card,
  auction, hand) to a call with its meaning and alert. Reuse its logic, not its
  JSON shape. If code worth sharing lives only in the WASM crate, the right
  place for it is `rbb-engine`, which means a pull request in rusty-bidding-bot.
- `crates/engine/src/engine.rs`: `Engine`, `Decision`, `Choice`,
  `CandidateTrace`, and `bid_deal` (around line 880). The latter bids a deal
  call by call, keeping each call's reading (what it shows, its alert, its
  rule).
- `docs/WASM.md` describes the WASM API; `docs/CONTRACT.md` and
  `docs/LANGUAGE.md` explain what a rule's meaning holds.
- `rbb call <S.H.D.C> -a "1NT Pass" -d S -c <card>` (in that repo) shows the
  engine's call with its candidates. It is handy for checking `/bid` answers by
  hand.

**Version pin:** `Cargo.lock` pins rusty-bidding-bot's `main` on GitHub as of
scaffolding (engine 0.4.x). The current work (engine 0.5.0: systems on, the
convention batches) is in rusty-bidding-bot PR #50. Once that is merged and
tagged, pin `rbb-engine` / `rbb-assets` to the tag
(`tag = "vX.Y.Z"`), and do the same on every later engine release.

## Building

- **Use `./dev-build.sh`**, the same as the other bridge-craftwork Rust repos.
  - The gitignored `.cargo/config.toml` patches `rbb-engine`, `rbb-assets` and
    the bridge crates to `../` checkouts. The script keeps that from rewriting
    `Cargo.lock`.
  - `./dev-build.sh --ci <cmd>` builds against the committed lock's git pins,
    as CI does.
  - Both modes were checked to build on 2026-10-06.
- On Rick's Mac, wrap heavy builds in `../rusty-bidding-bot/cpu-gate.sh`. It
  keeps two cores free and serialises with rusty-bidding-bot's agents.
- CI (`.github/workflows/ci.yml`) runs fmt, clippy `-D warnings` and tests. On a
  push to `main` or a `v*` tag it builds the linux/amd64 image and pushes it to
  GHCR.
- Tests:
  - unit tests for parsing: `ctx` tokens, `hand` (voids, `_`), `vul` synonyms,
    the `matchtype` aliases;
  - the seat/dealer agreement check;
  - a few known bids (1NT openings, a Stayman answer) checked against
    `rbb call`;
  - an integration test of the router that walks the §8 worked example;
  - a CORS header test.

## Deploying: ask Rick before each outward step

Model every step on `bridge-solver-service` (its CLAUDE.md, "Deploying is the
point of this repo").

1. **Platform repo** (`../bridge-craftwork-platform`, deploy-affecting):
   - **compose entry** (`droplet/docker-compose.yml`):
     - copy the solver block;
     - image `ghcr.io/bridge-craftwork/rusty-seat-service:${RUSTY_SEAT_SERVICE_TAG:-main}`;
     - `127.0.0.1:8006:8006`, network `bridge-net`;
     - `BEN_URL=http://ben:8085`;
     - `depends_on: ben`.
   - **`edge/Caddyfile`:** a stanza for `rusty-seat.bridge-craftwork.com`
     pointing at `localhost:8006`.
   - **`edge/PORTS.md`:** a row and an allocation-log line for 8006.
   - **A Prometheus target.**
   - Then `./mac/scripts/sync.sh`, and on the droplet `compose up -d` plus an edge
     reload (platform CLAUDE.md, "Deploying platform changes").
   - **The droplet is shared** (LiveKit, bba-server, edge Caddy). Never touch the
     other workloads.
2. **DNS:** a Cloudflare record for `rusty-seat.bridge-craftwork.com` pointing
   at the droplet.
3. **Verify from the public host:**
   - `/healthz`;
   - the §9 checklist with `curl`;
   - the CORS preflight;
   - a whole board through `/bid`, `/lead` and `/play`.
4. **Entry mail:** draft it for Rick to send to brill@snippen.dk (§0, §11):
   - the engine name and a one-paragraph description (rule-based, Rust, plays a
     convention card; BEN plays the cards);
   - the base URL;
   - answers to §11.1–8 (stateless; cold start, which should be well under a
     second; one process, concurrent; an `explanation` on every call; whether
     `meanings` are read; `matchtype` reaching play through BEN; system
     selection with `card=`; HTTPS with no token);
   - a results address.

   **Rick sends it.** Never mail or post on his behalf.

## Rules

- **Clean room** (rusty-bidding-bot's hard rule): never read decompiled BBA or
  EPBot source. BBA, Brill and BEN are black boxes behind their APIs.
- Commit and push only when Rick asks. Branch for pull requests. End commit
  messages and PR bodies with the attribution lines the session supplies.
- Engine changes belong in rusty-bidding-bot (pull requests there), not as
  copies here.
- Keep this file current as decisions are made: the card, the explanation
  format, the deploy state.

## Related repos (`../<repo>`)

- `rusty-bidding-bot`: the engine (see its CLAUDE.md).
- `bridge-craftwork-platform`: droplet compose, edge Caddy, PORTS.md, the
  service template.
- `bridge-solver-service`: the model for infra and deploy.
- `bridge-rulebot`: our own card-play bot. A possible later replacement for BEN
  on `/lead` and `/play`.
