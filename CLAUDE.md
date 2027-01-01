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
`bridge-solver-service`.

**State (2026-10-08):** live at `https://rusty-seat.bridge-craftwork.com`
and **entered in the Brill dailies as "Rusty"** (Thorvald added us after
Rick's entry mail).
- First provisional standing: 4th of 11 engines at 57.5% MP, 8 boards.
- The first day's logs show every `/bid`, `/lead` and `/play` answered 200,
  with no errors.
- Nothing auto-updates on the droplet, so the live robot changes only when
  the image is pulled and the container restarted (the command is below).
- **BEN memory incident (2026-10-08):**
  - In Thorvald's round robin, BEN 0.8.7.7 was OOM-killed three times. That
    is what his "502 after 30 s" was, not a timeout. Later the droplet (2 GB,
    no swap) froze and needed a power cycle.
  - One heavy position, a long 2C slam auction, takes BEN from ~440 MB to
    ~1.25 GB. Concurrency doesn't drive it (BEN already serves requests one
    at a time), and neither does PIMC (off in `speed_TF2`) or the play
    sample count.
  - Fixes (platform PR #30):
    - BEN 0.8.8.7 with `MALLOC_ARENA_MAX=2` and single-threaded TensorFlow:
      peak 1.40-1.45 GB (was 1.55-1.71), held afterwards 590-690 MB (was
      850-960).
    - A 2 GB swapfile.
    - Grafana and LiveKit stopped.
  - Watch BEN's restart count, OOM kills and swap traffic (the platform
    CLAUDE.md, "Droplet memory"). The fallback is the 4 GB droplet plan
    ($24/mo).
  - A queue in front of BEN wouldn't help, and other clients
    (bridge-classroom) share it anyway.
- The container runs from `:main` (platform PR #29: compose, Caddy stanza,
  PORTS.md, Prometheus target).
  - Let's Encrypt cert, DNS-only A record.
  - Prometheus scrapes it (`up` = 1).
  - Start-up takes 726 ms. `/bid` takes 0.05-0.2 s; `/lead` and `/play`
    take 2-3 s (BEN, on `bridge-net`).
- `scripts/conformance.py` passes 4 boards (IMP and MP) against the public
  host, CORS and the pre-flight included.
- The droplet `.env` has `RUSTY_SEAT_SERVICE_TAG=main` and the dashboard
  secret (backup `.env.bak-2026-10-07`).
- A push to `main` builds a new `:main` image. Deploy it with `ssh
  bridge-droplet 'cd /opt/bridge-craftwork && docker compose pull
  rusty-seat-service && docker compose up -d --no-deps rusty-seat-service'`.
  Since we are entered in live events, pin a `vX.Y.Z` tag before changing
  anything that matters.

**What is running (2026-11-27, branch `version-tracking`).** `GET /version`
(public, and the same fields in `GET /`) names the service's commit
(`git_describe`, `git_sha`: Docker build args from CI, "unknown" in a
local `docker build` without them), the image tag (`IMAGE_TAG`, baked by
CI, set by compose), rusty-bidding-bot (`rbb_version`, `rbb_tag`,
`rbb_commit`) and convention-card (`convention_card_tag`/`_commit`), both
read from Cargo.lock by `build.rs`, the rule pack (`pack_id` =
`rbb_assets::PACK_ID`, `pack_source_commit` from pack.json), the card, and the
card player (`player_image`, `player_version`: env
`PLAYER_IMAGE`/`PLAYER_VERSION`, which the platform compose sets from the one
image reference the `ben` service runs, BEN or CardBot; neither exposes a
version, so it comes from the image tag). Until the release after the one
that renamed them (2026-12-07), the old names are aliases: `/version`, `/`
and `/deployments` also carry `ben_image`/`ben_version`, and `BEN_IMAGE`/
`BEN_VERSION` are read when the new variables are unset
(`version::LEGACY_ALIASES`; remove them together). The SQLite columns keep
the names `ben_image`/`ben_version`, so an older image can be rolled back to
on the same database. Each start-up
whose versions differ from the last row adds a row to the SQLite
`deployments` table (`src/db/deployments.rs`); `GET
/deployments?key=<DASHBOARD_SECRET>` returns them oldest first.
rusty-bidding-bot's `probes/tools/brill_deployments.py` reads that over ssh
into the Brill dashboard's `probes/brill-deployments.toml`. CI labels the
image `org.opencontainers.image.revision`/`version`.

**`scripts/conformance.py <base-url>`** runs §9 the way Brill drives a server:
every seat bid in turn with the opponents' `meanings`, every card of the play
checked (held, unplayed, follows suit, dummy asked of declarer), IMP and MP
boards, the repeat and malformed requests, CORS on every answer. Standard
library only; run it against the public host before handing over the URL.


**2026-12-31: the rule pack can be read at run time (branch `runtime-pack`).** `RBB_PACK=/path/pack.json` makes the service build its rules and stock cards from that snapshot (`src/pack.rs`), not the copy compiled in by `rbb-assets`; the Docker images set it to the pack pinned in `pack.ref` (commit of the pack's `published` branch plus sha256s, fetched and verified by `scripts/fetch_pack.py` at image build). A pack-only Brill release is therefore a `pack.ref` change and a seat tag, with no rbb release (docs/combined-image.md, "Pack-only release"). A set-but-unusable `RBB_PACK` (missing, wrong rule language, does not compile) stops the start-up: no silent fall-back. `/version`, `/` and the deployments table add `pack_origin` (`runtime`/`compiled-in`) and `pack_rules_number`; `pack_id` and `pack_source_commit` name the pack in force. Tests: `tests/runtime_pack.rs` (CI also loads the pinned pack through `RBB_PACK_FILE`). Keep `pack.ref` in step with the engine pin: move both when the engine moves.

**2026-10-16: plays the Brill card.** Pinned to rusty-bidding-bot v0.9.0 and convention-card v0.9.1. The default card is `Brill` (`RBB_CARD`, also set in the platform compose file): 21GF-GIB plus what Brill actually plays, measured with rusty-bidding-bot's `brill_probe.py`, so Rusty reads its Brill partner and opponents by Brill's own system. `Bidder::load_card` prefers a stock card's JSON (`rbb_assets::card_json`); `Brill.bbsa` can't carry `general.system = brill`. Rollback: tag `v0.1.0` (image `:v0.1.0`, rbb v0.5.0); the v0.7.0 build is commit 37e324b.

**2026-12-01: players and build.** `GET /` now says `"players": true`, so Brill sends `north` / `east` / `south` / `west` / `event` on every `/bid`, `/lead` and `/play` (seat-api §3, *Players*: free-text labels by compass seat). `BidQuery::players` reads them, and every `bid` event records them; the forwarded calls log them. They do not change a call yet. Later they will pick each opponent's doubling skill `p` by robot (several robots share one system name, so `theirSystem` can't). `GET /` also gives the host's `engine` ("Rusty"), `version` (rusty-bidding-bot's, which decides the calls) and `build` (rbb tag and commit, pack, this service's describe); the service's own Cargo version moved to `service_version` there (`/version` is unchanged). Nothing sends the opponents' versions yet: that would need Thorvald.

**2026-12-05: rusty-bidding-bot v0.20.0 (service v0.6.0).** Rules number 37: the bottom review and rebalance, the vulnerable preempt floor as `preempts.vul_one_honour` (on in the Brill card JSON), fourth-seat openings, step 5 doubles not over artificial calls (`last_artificial`). A Brill replay of our dailies 11-21..12-04 on the candidate: +0.24 ± 0.15 IMPs and +1.6 ± 1.0 MP points a board, no regression. Rollback: tag v0.5.0.

**2026-12-07: rusty-bidding-bot v0.21.0 (service v0.7.0).** Rules number 38 and rule language 3: the tuning layer (the Brill card plays the `brill` profile), numeric minimum suit lengths (card schema 3.2, bridge-card v0.62.0), game at 24 vulnerable at IMPs, the Brill card items from the 2026-12-06 review (strong jump shifts over an overcall, reverse Drury, Lawrence 2/1 rebids, no fit-showing jumps, specific kings), meanings' tuning values filled. Pinned to the tag v0.21.0. Conformance (4 boards, local, BEN public) passed. Rollback: tag v0.6.0.

**Service v0.7.0 also ships the combined image** (`:v0.7.0-combined`, `Dockerfile.combined`, PR #14): the seat service with BEN's CardBot (`ghcr.io/lorserker/ben-cardbot:0.9.0.7`) inside, on loopback, for Thorvald to host the Brill seat himself; he stops using our droplet. The card player's fields are `player_image`/`player_version` (PR #15; the `ben_*` names stay as aliases for this one release). Running it alone: `docs/combined-image.md`. The droplet BEN → CardBot swap (platform #36) now serves only bridge-classroom's tables.

**2026-12-09: rusty-bidding-bot v0.22.0 (service v0.8.0).** Rules number 39 (rule language 3, card schema 3, bridge-card v0.62.0 unchanged): the RKCB trump-queen ask after the 1430 answers with Rick's rulings (ten trumps count as the queen, the next king up, Kickback and Minorwood), the Stayman card fields (`slam_tries` with Reverse Baze, `invite_five_major`), minor-suit transfers `bba` renamed `two_s_three_c` (alias kept), the takeout doubler and the doubled weak two at the top, the two-suiter's game rebid, 4♠ over their 1♥-4♥ with a strong six-five, and the passed-force holes. Pinned to the tag v0.22.0. Rollback: tag v0.7.0.

**2026-12-10: CardBot 0.9.0.8 (service v0.8.1).** Same Rusty (v0.22.0). The combined image is built on `ghcr.io/lorserker/ben-cardbot:0.9.0.8` with its default config: the opening lead's card follows BEN's lead agreements (`lead_carding = True`: 2nd/4th best against notrump, 1st/3rd/5th against suits, top of a sequence), the server reads the scoring we forward (`tournament`), CardBot v3 models, and it scores IMPs/MPs when declaring but keeps its own pick on the lead and in defence (`own_pick_defending = True`, Thorvald's 399-board test found no gain from scoring there). Before it, 0.9.0.7's own-pick leads differed from BENCB's in the 12-09 defend-only daily. Rick approved 2026-12-10; Thorvald switches Rusty's Brill lead carding back to BEN-21GF once it is live.

**2026-12-12: rusty-bidding-bot v0.22.1 (service v0.8.2).** Rusty's memory climbed about 1 GB over 25 boards on the live seat: each opponent announcement of a convention name (Stayman, Jacoby, Flannery, ...) made a variant engine with its own compiled rule system, about 55 MB, kept up to 64. v0.22.1 is v0.22.0 plus the memory fix only (rusty-bidding-bot #148, backported; same rules number 39, same bids): variants are kept 4 at a time and share the side a name leaves unchanged, and the engine's caches are bounded. The combined image sets `MALLOC_ARENA_MAX=2`. Pinned to the tag v0.22.1 (Cargo.lock to be refreshed once the tag exists: `cargo update -p rbb-engine -p rbb-assets -p bidspec`). Rollback: tag v0.8.1.

**2026-12-13: rusty-bidding-bot v0.23.0 (service v0.9.0).** Rules number 41 (rule language 5, bridge-card v0.63.0 / crate 0.29.0): rules 40 is the bottom-review release (whole-branch check KEEP: 21GF-GIB +2,300 to +3,200 IMPs on each 100k set, halves agree; BEN 10k +0.025 a board); rules 41 adds the Precision fields and modules and `roman_keycard.self_correct` (the 2/1 cards bid identically). Engine: step answers, the slam terms (not read by rules 41), bounded caches as in v0.22.1. Release check (rusty-bidding-bot WORKFLOW 5b): the 3-card tripwire, 0 changed calls. The card stays `Brill`. Pinned to the tags v0.23.0 and convention-card v0.63.0. Rollback: tag v0.8.2.

**2026-12-13: rusty-bidding-bot v0.24.0 (service v0.10.0); the default card becomes `Brill-GIB-BBO`.** Rules number 42 (pack 2fde4de): the 1x-1M-4M slam change (18+ support points, responder's `worth_yes`), the keycard asker (`we.keycards_assume_high` through `roman_keycard.self_correct`), the family 1 refactor. Release check: compiled-in rules against pack 2fde4de on 21GF-DEFAULT, 21GF-GIB, Brill and Brill-GIB-BBO, 0 changed. Pinned to the tag v0.24.0. Rollback: tag v0.9.0. Rick 2026-12-13: Brill's two systems are two stock cards in rusty-bidding-bot. `Brill` is Brill's own default system (partner corrects an ambiguous keycard answer). `Brill-GIB-BBO` is Brill playing GIB-BBO, as on the dailies (`.51`, always GIB-BBO partners): for now `roman_keycard.self_correct = never` (Brill board 6, 2026-12-11), and the home for later GIB-BBO differences. With the image's default changed, the dailies get it without a change on Thorvald's side; `RBB_CARD=Brill` is the switch for a host whose Brill robots play Brill's default system. From that release on, the deployments rows record `card = Brill-GIB-BBO`. The setting has no .bbsa key: it lives in the card JSON, which the seat loads by name.

**2026-12-13: rusty-bidding-bot v0.25.0 (service v0.11.0).** Rules number 43 (pack e4d04e9, bridge-card v0.64.0): Mathe and CRASH fixes (they never loaded on a 2/1 card; advancer after their X/XX), two-suited overcalls read their 2C from their side, the strong-2C defence binds only the strong 2C (Benjamin 2D), Suction across contexts (off by default), `weak_nt_double = natural`, Precision 2D with 4315 on BBA Precision cards; engine: rbb main #157-#168 (`card check` prints conflicts, hand_quality default equals the pack's). Release check (WORKFLOW 5b tripwire, v0.24.0 against v0.25.0, 6,885 boards per card): 7 boards changed, 3 deals, all from engine changes already on main (#157-#163): on Brill-GIB-BBO, 1NT P 2H 3C 3S now competes 4C a round earlier (same contract), and their 5D is doubled. Default card stays `Brill-GIB-BBO`. Pinned to the tag v0.25.0. Rollback: tag v0.10.0.

**2026-12-15: rusty-bidding-bot v0.27.0 (service v0.12.0).** Two pack releases in one: rules 44 (pack c76f5f0, in rbb v0.26.0) and rules 46 (pack fbb2c7b; rules 45 plus the captaincy reading fix #326), bridge-card v0.65.0, rule language 8. Rules 44: weak jump shifts on 21GF-DEFAULT (Soloway opt-in; 21GF-GIB keeps Soloway), doubleton super-accepts, fast arrival, FSF/NMF continuations, the strong one-level slam route, the December round-robin fixes (strong takeout X, cue vs free major and the doubled cue, overcaller rebids, penalty X of their 1NT overcall), Precision P2-P4, standard-line convention names. Rules 46: captaincy gates (a limited hand never starts a slam move, but we always read partner's 4NT and control bids), splinter valuation, ACBL suit announcements, fast arrival by primitive. Engine: announcement texts per regulator, `forcing one round`, `minimum`/`maximum(tp)`, `hcp_in`, an unannounced runout after our penalty X of their 1NT overcall reads natural (#187; with seat #25, an absent `meanings` is an all-blank array), `likely_hcp`, captaincy state. Release checks (WORKFLOW 5b): v0.25.0 against v0.26.0 changed about 11% of corpus boards per card, all attributed to adopted PRs; v0.26.0 against v0.27.0 changed 12-13 calls at BBA positions per card (the intended limited-hand declines), after the reading fix restored 27 misread positions found by the first check. Default card stays `Brill-GIB-BBO`. Pinned to the tags v0.27.0 and convention-card v0.65.0. Rollback: tag v0.11.0.

**2026-12-18: service v0.12.5, on rusty-bidding-bot v0.30.0.** Rules number 51 (pack 88e9fe6), bridge-card v0.65.0 (unchanged), rule language 11. KK Relay's answer scheme moved from the engine into the pack (rbb #232, pack #364); its answer alerts now say what the answer showed (`KK Relay: 3 controls`). Bidding unchanged: 2,000 self-play deals with KK on, no auction differs. No service change. Pinned to the tags v0.30.0 and convention-card v0.65.0. Rollback: tag v0.12.4.

**2026-12-20: service v0.12.7, on rusty-bidding-bot v0.31.3.** Rules number 58 (pack 83f5c2a), bridge-card v0.65.0 (unchanged), rule language 12. Fixes the penalty double of nearly every game they reach after Stayman (pack #376: the stay-out pass was read as 19+ balanced; in the service since v0.12.0). Also the fixes of v0.31.1 and v0.31.2: matchpoint contract margins, sevens opposite a void, KK Relay sign-offs. No service change. Pinned to the tags v0.31.3 and convention-card v0.65.0. Rollback: tag v0.12.6.

**2026-12-30: service v0.12.11, the default card goes back to `Brill-GIB-BBO` after the 2026 Brill Cup.** Same engine as v0.12.9 and v0.12.10 (rusty-bidding-bot v0.33.0, rules 74); only `RBB_CARD`'s default changes. Brill's hosts pick it up at a 06:15 Copenhagen pull. The Cup itself (12-28) still played a 2/1 card, and the dailies switched to KK only afterwards, so the hosts' switch to a new image lagged the first pull. Rollback to KK: tag v0.12.10, or `RBB_CARD=Standard-Modern-Precision-KK`.

**2026-12-27: service v0.12.10, the default card becomes `Standard-Modern-Precision-KK` (the 2026 Brill Cup).** Thorvald (12-27): in the Cup each robot plays its default card, so the card is changed in the image rather than by `ourSystem`. Same engine as v0.12.9 (rusty-bidding-bot v0.33.0, rules 74); only `RBB_CARD`'s default changes. Brill's hosts pull it at the 12-28 06:15 Copenhagen pull, and the dailies on .51 play KK too until the default goes back after the Cup. Set `RBB_CARD=Brill-GIB-BBO` (or roll back to tag v0.12.9) for the previous card.

**2026-12-26: service v0.12.9, on rusty-bidding-bot v0.33.0 (the pre-Cup release).** Rules number 74 (pack 51e397a, PRs 389-392: opener's double of a raised overcall is takeout, weak jump shifts 2-3 HCP, the Cup gap fixes), bridge-card v0.65.0 (unchanged), rule language 12. Engine: counter slam odds and played make rates (#255), meaning-text parser fixes (#262), bounded engine memory (#263). Release check (WORKFLOW 5b tripwire): compiled-in rules against pack 51e397a, 0 of 6,885 boards changed. No service change; the default card stays `Brill-GIB-BBO`. Pinned to the tags v0.33.0 and convention-card v0.65.0. Rollback: tag v0.12.8.

**2026-12-20: service v0.12.8, on rusty-bidding-bot v0.32.0.** Rules number 60 (pack 9b52eef), bridge-card v0.65.0 (unchanged), rule language 12. Partner's strength and honours are read together (rbb #243), the board 37 fix (pack #377: opener's sign-off over a Kickback ask is passed), the trick counter's suit-slam prices and the relay's deeper look (rbb #247, #248; KK Relay only, which the Brill card does not play). On BBA's auctions with the Brill-GIB-BBO card against v0.31.3: no call newly unread; three small slams became grands, all making double dummy. No service change. Pinned to the tags v0.32.0 and convention-card v0.65.0. Rollback: tag v0.12.7.

**2026-12-19: service v0.12.6, on rusty-bidding-bot v0.31.0.** Rules number 54 (pack 792ef3f), bridge-card v0.65.0 (unchanged), the engine reads rule language 12 (the pack is still 11). KK Relay bids on through doubles (pack #367); the stock cards now come from the pack (pack #368, rbb #235), the same 26 cards byte for byte. No service change. Pinned to the tags v0.31.0 and convention-card v0.65.0. Rollback: tag v0.12.5.

**2026-12-18: service v0.12.4, on rusty-bidding-bot v0.29.0.** Rules number 49 (pack c8924cb), bridge-card v0.65.0 (unchanged), rule language 10. Rules: KK Relay slam stop (pack #360: relays continue only while a grand is possible, else the asker places). No service change. Pinned to the tags v0.29.0 and convention-card v0.65.0. Rollback: tag v0.12.3.

**2026-12-17: service v0.12.3, on rusty-bidding-bot v0.28.0.** Rules number 48 (pack 26e8c69), bridge-card v0.65.0 (unchanged), rule language 10. Rules: KK Relay, the common game-placement fallback (pack #354), Suction runouts, SMP 2/1 structure, the 6NT after 2C-2D-4NT read again (#357). Stock cards: the SMP + KK card, `21GF-GIB` plays GIB's doubleton super-accepts (rbb #180). Release check (WORKFLOW 5b, v0.27.0 against v0.28.0 at BBA's positions): every changed call attributed; newly unread calls accepted by Rick (4 on BBA's Precision card, #340; one 4NT on the Brill cards behind an already unread 4D, #331). Combined image: `DDS_MAX_THREADS=1` by default (CardBot 0.9.0.8 reads it; override with `-e DDS_MAX_THREADS=N`); CardBot publishes amd64 and arm64 under one tag since 0.9.0.8, our CI still builds amd64. Default card stays `Brill-GIB-BBO`; `RUSTY_EXPLANATIONS` default stays `standard`. Pinned to the tags v0.28.0 and convention-card v0.65.0. Rollback: tag v0.12.2.

**2026-12-16: service v0.12.2.** `RUSTY_EXPLANATIONS` defaults to `standard` (Rick: switch it on). Same rbb v0.27.0 and convention-card v0.65.0 pins as v0.12.1; only the service default changes. Brill's hosts get it at the 06:15 Copenhagen pull of `:latest-combined`. Rollback: tag v0.12.1, or `RUSTY_EXPLANATIONS=brill`.

**2026-12-15: service v0.12.1.** `/bid` explanations in the robot explanation standard behind `RUSTY_EXPLANATIONS` (default unset = `brill`, byte-identical to v0.12.0; see "Explanation format" below); `standard` waits for Rick's go and Thorvald's confirmation. Pinned to rbb v0.27.0 and convention-card v0.65.0, the same pins as v0.12.0. Rollback: tag v0.12.0.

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
  - Rusty can play any card. `card=` (a stock card name) is our extra in the
    §11 "per-engine bag" and the answer to §11.7: it sets the card of the
    side that is to call; the other side keeps `RBB_CARD`. An unknown name is
    a 400 listing the stock cards, never a silent fallback. One engine is
    kept per (N-S card, E-W card) pair (`src/bidder.rs`).
  - `meanings` is read (#6, 2026-11-20): `query::parse_meanings` keeps it
    aligned with `ctx` (padded, cut; unreadable is a warning, never a 400),
    and `Engine::bid_with` / `interpret_with` use it. A convention name the
    pack's `announced-names.toml` knows switches it on in the opponents'
    card; other text says what an otherwise unread call shows. The engine
    reads only the opponents' entries (`Meanings::heard_by`), so
    `partnerMeanings` is ignored. Answer §11.5 with that. An absent
    `meanings` (the host omits it when no entry has text) becomes an all-blank
    array, so rbb 0.26+ reads an unannounced runout as natural (rbb #187).
- **`/lead`, `/play`**: forward the query string to `BEN_URL`, and return
  BEN's status and JSON as they are, keeping `card` and dropping nothing.
  - **BEN up to 0.8.8.7 reads the scoring from `tournament` only** (checked
    2026-10-06: `matchtype=MP` leaves it on IMPs; `tournament=MP` switches it
    to `NN-MP`). So when the request has `matchtype` or `scoring` and no
    `tournament`, we append `tournament=MP|IMP`; nothing else in the query is
    touched. From 0.8.8.8 BEN reads all three names per request with
    `matchtype` first (its `parse_matchtype`), so the append is harmless
    there. Checked on 0.9.0.5 (2026-11-27): `matchtype=MP` and
    `tournament=MP` give BEN's MP lead (`who`: "Simulation (Tricks DD)"),
    IMP and no scoring give the IMP one ("make/set DD"), and a request with
    no scoring after an MP one is IMP again.
  - Up to 0.8.8.7, `tournament` also changed BEN's shared setting, so a
    request without it was scored as whatever the previous request set
    (bridge-table-service's bots send none, so they got MP after one of our
    MP boards). Fixed in 0.8.8.8.
  - BEN unreachable is a 502 with an `error`, never a substitute card.
  - **BEN** is `ghcr.io/lorserker/ben-play:0.9.0.5` since 2026-11-27
    (platform compose; 0.8.8.7 before, 0.8.8.8 never ran on the droplet),
    running `gameapi.py` with `Robots/speed_TF2.conf` and a systems.conf cut
    to `21GF-GIB` (memory). It serves the same contract, so forwarding is
    all it takes. Since 0.9.0.5 BEN refuses a malformed request with a 400
    and an `error` (a hand or dummy that is not 13 different cards, a
    missing seat/dealer/dummy, an unknown `vul`) and answers `boardOver`
    for a passed-out board; we pass those through as they are. Requests
    from `bridge-net` (private addresses) are exempt from its rate limits.
  - **On the droplet** it is the `ben` service on `bridge-net`
    (`127.0.0.1:8003` on the host). Its public hostname
    `ben.bridge-craftwork.com` is exposed and answers `/lead` and `/play`, so
    local runs can use `BEN_URL=https://ben.bridge-craftwork.com`.
  - **For local development**, run the image with Docker (see
    `bridge-craftwork-platform/droplet/docker-compose.yml`, service `ben`, for
    the exact command line and config).
- **Alerts** follow the WBF (`Engine::with_regulator(Regulator::Wbf)`,
  Rick 2026-11-20): artificial calls alerted, no announcements. The engine
  takes them from the pack's `alerts.toml`, falling back to the rule's flag.
- **Explanations** come from the engine: the step of our call in the auction
  re-read with it, as `step.announcement_for(Audience::Brill)` (lengths in
  digits, a transfer's suit named, no negated "forcing"; rusty-bidding-bot
  #98). It is the table's text, the one partner reads it by, so a pass no
  rule chose is explained as partner reads it ("No opening bid; 0-11 HCP").
  What follows describes the text it builds on:
- The rule's description, then `; ` and
  what the call showed that the description does not already say, e.g.
  "5+ spades; 10-21 HCP", "Stayman: asks for a 4-card major; artificial,
  forcing", "Jacoby 2NT: 4+ spades, game forcing; 13+ support points,
  artificial".
  - "What it showed" is the caller's knowledge after the call (the auction
    re-read with it) against before: HCP, suit lengths, balanced, support
    points when they say more than the HCP. A bound is stated only if this
    call narrowed it, it is not implied by the hand or the deck, and it is
    worth reading (HCP floor 6+, length floor 3+, length ceiling 6 or less):
    "5+ HCP" on a Jacoby 2NT would be read as the strength shown.
  - Flags: "artificial" from the rule; "forcing" / "game forcing" only when
    this call set the force.
  - Suit symbols become words ("3+ spades"), or letters after a level ("4S").
  - `alert` is true for the rule's `alert`, not for an announcement.
  - When no rule covers the hand, the engine passes and calls it "No rule
    applies". That's about the engine, not the hand, so we send "Pass" plus
    what the pass shows ("Pass; 0-11 HCP"). Each such pass is a rule gap for
    rusty-bidding-bot (e.g. ticket 2026-10-09/01).
  - Read §5 for what Brill parses.
- **Template parts**: keep `/healthz`, `/metrics`, the JSON logs and env-var
  config (the platform's service contract). The SQLite events table and the
  `/dashboard` are optional. Logging each decision there (board, seat, ctx,
  call, rule) would make a useful daily audit. `DASHBOARD_SECRET` is optional
  (since v0.5.0): unset, `/dashboard` and `/deployments` answer 401.
  - Each `/bid` is recorded as a `bid` event (board, seat, dealer, vul,
    scoring, ctx, card, bid, alert, explanation, rule, ms). `/lead` and
    `/play` log a `forwarded` line.
  - Start-up compiles the rules and makes the default engine before
    listening (`engine_ready` logs the time: 189 ms on a debug build), so the
    §11.2 cold start is the process start, and the first request is warm.
- **Spec erratum (for the entry mail):** §3's "spade void" example
  `.KQJ.AKQJ.AKQJT` has 12 cards; we reject it, as we should.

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

**Version pin:** `rbb-engine` / `rbb-assets` are pinned to rusty-bidding-bot
tag `v0.5.0` (systems on, convention batches 1 and 2; PR #50, merged
2026-10-06). Bump the tag (`tag = "vX.Y.Z"`) on every later engine release,
and refresh `Cargo.lock` with `./dev-build.sh --ci build`.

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

## Explanation format (RUSTY_EXPLANATIONS)

Since v0.12.2 (Rick, 2026-12-16) `/bid`'s `explanation` is the robot
explanation standard's line (`<ranges> :: <text>`,
`rbb_engine::explain::Audience::Standard`) by default: `RUSTY_EXPLANATIONS`
unset or `standard`. Brill's hosts run our image without setting it, so the
default is what the dailies get. `RUSTY_EXPLANATIONS=brill` and a container
restart is the rollback (the free text of before), no build needed; for
Brill's hosts the rollback is a release with the default back (or v0.12.1).
The bare line carries no `Infos.`/`Alert.` marker; `alert` stays the WBF
rule flag. Evidence before the switch: another entrant (Lia) had sent
standard lines in the Brill dailies every day since at least 12-10 with no
trouble. `Bidder::new` (the library default, and the tests) still writes the
Brill text.
