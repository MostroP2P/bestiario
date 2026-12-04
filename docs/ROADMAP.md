# bestiario — Implementation Roadmap

Status: draft v0.1 (2026-08-25). Companion to `docs/SPEC.md`, which stays the
source of truth for formats, schema and metrics. This document only answers
*in what order do we build it, and what goes in each pull request*.

## Conventions

- **One PR = one row in the tables below.** A PR is mergeable on its own:
  it compiles, `cargo clippy -- -D warnings` is clean, its tests pass, and it
  does not break any command that already worked.
- Every PR that adds behaviour ships its tests **in the same PR** (TDD: test
  first, red, then green). Coverage target ≥ 80% is measured per phase, not
  per PR.
- Commit and PR titles follow conventional commits. The `Title` column is the
  literal PR title.
- **Size** is a rough budget, not a rule: `S` ≤ ~150 lines of diff, `M` ≤ ~400,
  `L` > 400. Anything trending past `L` should be split before opening it.
- **PR numbers are identifiers, not an order.** Merge order is given by the
  `Depends` column alone, and every row's dependencies are listed in full —
  including the ones a reader might assume from adjacency. The numbering is
  kept monotonic with dependencies wherever possible so the two rarely
  disagree, but a row that needs an earlier one has to say so; being the next
  number is not a dependency.
- `Depends` is transitive: listing a row implies everything that row depends
  on. A row therefore names the *ends* of the chains it needs, not every
  ancestor. PR 45, the last required row, names enough of them to reach every
  row before it — checked, not assumed, by the script in
  [Verifying the graph](#verifying-the-graph). Phase 6 comes after it and is
  therefore outside that guarantee — not because it is optional, it is not,
  but because PR 45 *raises* the CI gate and every row after it merges under
  the raised one. The pass that sets a floor cannot also be the pass that
  measures what comes later.
- `Depends` lists PRs that must be merged first. PRs with no shared dependency
  can be developed in parallel branches.
- Deliberate bundling: some rows group several trivial tasks (e.g. all four
  tag parsers of a kind) because splitting them would produce PRs that cannot
  be reviewed in isolation. Where a row groups tasks, they are listed as
  bullets under `Scope`.

## Phase map

| Phase | Goal | PRs | Exit criterion |
|---|---|---|---|
| 0 | Skeleton that builds, configures and stores | 01–06 | `bestiario --help` runs; migrations apply to an empty DB |
| 1 | Ingestion: relays → SQLite | 07–22 | `backfill` and `sync` populate the order, dev-fee, dispute and instance tables from a real relay; `rebuild` reproduces the projections |
| 2 | Observed statistics, reporting, and a tool someone else can run | 23–31 | `summary`, `instances`, `compare` and `stats orders\|dev-fees\|disputes` in table and JSON, covered end to end, plus a `README.md` |
| 3 | Valuation and inference | 32–38 | `stats volume --in USD`, inferred vs. observed volume with error margins |
| 4 | Discovery, series and market views | 39–44 | `series`, `market <FIAT>`, relay/instance discovery |
| 5 | Hardening | 45 | Coverage ≥ 95% overall and 100% across `crates/stats` and `ingest::parse` (SPEC §12) |
| 6 | Publication (Nostr) | 46–53 | `bestiario publish` puts a verifiable snapshot on the relays; a client renders it from a pubkey, not a host |
| 7 | Order outcomes | 54–55 | Every closed order reads as completed, untaken, not completed or unclassified, and the abandonment rate is gone from the documents |

Phases 0–2 produce the first genuinely useful release (`v0.1.0`): counts,
dev fees and disputes, all observed, no inference — and, in PR 31, the README
that makes it usable by someone who did not write it. Phase 3 is what makes
the numbers comparable across currencies. Phase 4 is breadth. Phase 5 raises
the coverage floor, once the metric catalog has stopped moving. Phase 6 is how
the figures leave the machine that computed them, and it is required: a
bestiario nobody can read from is a private notebook. It has a specification of
its own, [`docs/NOSTR-PUBLICATION.md`](NOSTR-PUBLICATION.md), which SPEC §13.5
points at.

There is no HTTP API. There was one planned, and phase 6 replaces it: signed
documents on a relay answer the same question — how does a reader get these
figures — without a host to trust, a certificate to renew or a server to keep
up. Two transports for one set of aggregations is one more contract than the
project needs.

---

## Phase 0 — Foundations

Nothing here talks to a relay. The point is to make every later PR small by
paying the setup cost once.

| # | Title | Size | Depends | Scope |
|---|---|---|---|---|
| 01 | `chore: add dependencies and module skeleton` | S | — | Add every crate from SPEC §11 to `Cargo.toml` at the pinned versions. Create the empty module tree of SPEC §8 (`config`, `nostr`, `ingest`, `db`, `report`, `commands`), each with a `mod.rs` and a doc comment stating its responsibility. Split the crate into a library plus a thin binary so integration tests can drive the CLI's own code paths. Put the aggregation layer in its own workspace crate, `bestiario-stats`, re-exported as `bestiario::stats`: its short dependency list is what makes the no-I/O rule of §8 a compile error rather than a convention. |
| 02 | `ci: build, lint, test and coverage workflow` | S | 01 | GitHub Actions: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`, `cargo llvm-cov` with a reported (not yet enforced) threshold. Cache the cargo registry. Add `scripts/check-stats-deps.sh`, which checks the dependency tables of `crates/stats` against an allowlist of computation-only crates — the one hole cargo cannot close by itself. |
| 03 | `feat(config): load and validate settings.toml` | M | 01 | <ul><li>`Settings` struct mirroring SPEC §9 with `serde`.</li><li>Layered load (file + `BESTIARIO_*` env) via `config`.</li><li>Validation at startup: relays are valid `wss://` URLs, instance pubkeys are 64 hex chars, `dev_fee_percentage` ∈ (0,1], `networks` non-empty, `reference_currency` is a 3-letter code.</li><li>`settings.toml.example` at the repo root, `settings.toml` in `.gitignore`.</li><li>Tests: a valid file parses; each validation rule has one failing-case test asserting the error message.</li></ul> |
| 04 | `feat(db): connection pool and migrations` | M | 01 | <ul><li>`migrations/0001_initial.sql` with the full schema of SPEC §4, indexes included, generated from the fenced block in the spec so the two cannot drift.</li><li>`db::connect(url: &str)` → `SqlitePool`, `WAL` mode, `foreign_keys = ON`, `synchronous = NORMAL`, `busy_timeout`. A URL rather than a `Settings` value, so persistence has no dependency on configuration.</li><li>`db::migrate(&pool)` running `sqlx::migrate!`.</li><li>Test: migrating an in-memory DB creates every expected table; migrating twice is a no-op.</li></ul> |
| 05 | `feat(cli): command skeleton and logging` | M | 03, 04 | <ul><li>`clap` derive tree for every command in SPEC §10; subcommands return `unimplemented` with a clear message.</li><li>Global flags: `--config`, `--json`, `--from`, `--until`, `--instance`, `--network`, `-v/--verbose`.</li><li>`tracing-subscriber` wired to `-v` and `RUST_LOG`.</li><li>`main` becomes `#[tokio::main]`, loads settings, opens the pool, runs migrations, dispatches.</li><li>Test: `--help` for every subcommand; `--from`/`--until` parse both unix ts and `YYYY-MM-DD`.</li></ul> |
| 06 | `feat(cli): time range and filter resolution` | S | 05 | A `Range { from, until }` resolved once from the global flags (default: last 30 days) plus an `InstanceFilter` resolving `--instance` against pubkey *or* name. Every later stats PR consumes these instead of re-parsing. Tests for the defaulting and the name→pubkey resolution. |

---

## Phase 1 — Ingestion

Order matters here: parsers before repositories before the pipeline, so each
PR can be tested with nothing but fixtures.

### 1a. Fixtures and parsers

| # | Title | Size | Depends | Scope |
|---|---|---|---|---|
| 07 | `test: capture real event fixtures per kind` | S | 01 | `tests/fixtures/{38383,8383,38386,38385,30078,10002}/*.json` with real signed events pulled from a public relay, plus a short `tests/fixtures/README.md` recording where and when each was captured. Include the awkward cases on purpose: a range order (`fa=[min,max]`), a market-price order (`amt=0`), an order with several `pm`, an event with a nameless `y` tag. |
| 08 | `feat(ingest): parse kind 38383 orders` | M | 07 | `parse::order::parse(&Event) -> Result<OrderVersion, ParseError>` per SPEC §2.1. Handles range vs. fixed `fa`, csv `pm`, missing optional tags, unknown `s` values (hard error, not silent default). Tests: one per fixture plus malformed-tag cases. |
| 09 | `feat(ingest): parse kind 8383 dev fees` | S | 07 | `parse::dev_fee::parse` per SPEC §2.2. `order-id`, `amount`, `hash`, `destination`, `network`. Tests including an event missing `destination`. |
| 10 | `feat(ingest): parse kinds 38386 and 38385` | M | 07 | Two parsers, bundled because each is small and they share no logic with anything else: `parse::dispute` (SPEC §2.3, note `created_at` tag ≠ event `created_at`) and `parse::info` (SPEC §2.4, csv `fiat_currencies_accepted`, `fee` as fraction, bond fields). Tests per fixture. |
| 11 | `feat(ingest): extract instance identity from the y tag` | S | 08, 09, 10 | Shared helper `parse::instance_name(&Event) -> Option<String>` reading the second value of `y`, used by all four parsers. Test: `y=["mostro"]` → `None`; `y=["mostro","lnp2pbot"]` → `Some`. |

### 1b. Repositories

Each repository is idempotent (`INSERT OR IGNORE` / upsert) and tested
against an in-memory SQLite created by the phase-0 migrations.

| # | Title | Size | Depends | Scope |
|---|---|---|---|---|
| 12 | `feat(db): events and instances repositories` | M | 04, 11 | `repo::events::insert_if_new -> bool` (the dedup gate of SPEC §8.1 step 6) and `repo::instances::upsert` maintaining `instances` + `instance_names` with the most-recent-name-wins rule of SPEC §3. Tests: same event twice → one row, second call returns `false`; a renamed instance keeps both names in history. |
| 13 | `feat(db): order versions and orders projection` | L | 12, 08 | `repo::orders::insert_version` plus `refresh_projection(order_id)` recomputing the `orders` row from `order_versions` (latest version wins; `success_at`/`canceled_at` from the first version reaching that status; `first_seen_at` from the earliest). Tests: out-of-order arrival still yields the correct projection; a `pending → canceled` order gets no `success_at`. |
| 14 | `feat(db): dev fees repository with duplicate detection` | M | 12, 09 | `repo::dev_fees::insert` flagging `is_duplicate = 1` when the same `order_id` already has a fee (daemon bug #620), keeping the earliest as canonical. No FK on `order_id` — orphans are legal. Tests: two fees for one order → one flagged; an orphan fee inserts cleanly. |
| 15 | `feat(db): disputes and instance info repositories` | M | 12, 10 | `repo::disputes` (versions + latest-state projection, same shape as 13) and `repo::instance_info::insert_version` keeping full `fee` history. Adds `repo::instance_info::fee_in_force(pubkey, at_ts)` — the lookup phase 3 needs. Tests: `fee_in_force` picks the version in force at a past timestamp, not the newest. |

### 1c. Pipeline and commands

| # | Title | Size | Depends | Scope |
|---|---|---|---|---|
| 16 | `feat(db): sync state cursor` | S | 04 | `repo::sync_state` get/advance per `(relay, kind)`. Test: advancing never moves the cursor backwards. |
| 17 | `feat(nostr): filter builders` | S | 01 | `nostr::filters` producing a `Filter` per kind with `authors`, `since`, `until`, `limit`. Pure functions, unit-tested against expected filter JSON — no network. |
| 18 | `feat(nostr): relay client with paginated fetch` | M | 03, 17 | Connect to configured relays, `subscribe`, and `fetch_window(filter)` for the backwards-walking backfill of SPEC §8.2. Handles per-relay failure without aborting the run (log and continue). Tested against the `nostr-sdk` local relay feature. |
| 19 | `feat(ingest): event pipeline` | L | 12–16, 18 | The eight steps of SPEC §8.1 in one place: verify signature → instance allow-list → `y[0] == "mostro"` platform filter on the kinds that carry `y` → `network` filter → dedup → parse by kind → persist version + refresh projection **in one transaction** → advance cursor. Returns an `IngestOutcome` enum (`Stored`, `Duplicate`, `Rejected(reason)`) so callers can report counts. Tests: an event with a tampered signature is rejected and stored nowhere; an unknown pubkey is rejected when `accept_unknown_instances = false`; an order from another platform (`tests/fixtures/38383/other_platform_*.json`) is rejected; a testnet order is skipped; a valid order lands in `events` + `order_versions` + `orders` + `instances`. |
| 20 | `feat(cmd): backfill` | M | 19 | Backwards windowed walk per relay and kind until `backfill_from` or an empty response; progress logged per window; final summary of stored/duplicate/rejected counts. `--from`, `--until`, `--kind`. Integration test against the local relay seeded with fixtures. |
| 21 | `feat(cmd): sync` | M | 19 | Live subscription with `since = cursor − resume_overlap_secs`, reconnect with backoff, graceful shutdown on SIGINT flushing the cursor. Integration test: publish to the local relay while `sync` runs, assert the row appears. |
| 22 | `feat(cmd): rebuild` | M | 12, 13, 15 | Regenerate **every** projection from `*_versions` — `orders`, `disputes`, and `instances`/`instance_names`, which SPEC §8.1 updates in the same step as the other two and which a rebuild would otherwise leave stale. Optionally (`--from-raw`) regenerate the version tables from `events.raw_json`. Test: wipe all four projections, rebuild, assert byte-identical to pre-wipe. |

---

## Phase 2 — Observed statistics, and a tool someone else can run

The `bestiario-stats` crate stays I/O-free (SPEC §8): each PR adds a loader in
`db/` returning plain structs, a pure aggregation in `crates/stats`, and a
renderer in `report/`.

| # | Title | Size | Depends | Scope |
|---|---|---|---|---|
| 23 | `feat(report): table and JSON output layer` | M | 06 | The `Metric { name, kind: Observed \| Inferred, value, error }` type of SPEC §5, the `{generated_at, range, metrics}` JSON envelope of SPEC §10, and a `comfy-table` renderer. `(inf)` marking is applied here, once, so no later PR reimplements it. Tests: a mixed observed/inferred set renders both formats as expected. |
| 24 | `feat(stats): activity metrics` | L | 23, 13 | SPEC §6.1: created, completed, canceled, completion rate, abandonment rate, open/in-progress now, Δ vs. previous period, hour-of-day and day-of-week histograms. Sliceable by every dimension of SPEC §6. Wired to `bestiario stats orders --by ...`. Tests over a hand-built dataset with hand-computed expected values. |
| 25 | `feat(stats): dev fee metrics` | M | 23, 14 | SPEC §6.6 minus the inferred volume row (that is PR 36): total, per instance/month, coverage ratio, payment latency p50/p90, duplicates, orphans. Wired to `stats dev-fees`. |
| 26 | `feat(stats): dispute metrics` | M | 23, 15 | SPEC §6.7: by status, by initiator, dispute rate, outcome split, resolution time, currently open with age. Wired to `stats disputes`. |
| 27 | `feat(cmd): instances — the bestiary` | M | 24, 15 | SPEC §6.5 profiles: name, pubkey, versions, fee, limits, accepted fiat, bond policy, first/last activity, silence detection. `bestiario instances` (list) and `bestiario instance <PUBKEY\|NAME>` (profile + that instance's numbers from §6.1/6.6/6.7 + market share). |
| 28 | `feat(cmd): summary` | M | 24, 25, 26 | View 1 of SPEC §6.10: created, completed, rate, sats volume, active instances, top fiat, top methods, open disputes, for the selected range. Table and JSON. |
| 29 | `feat(cmd): compare and orders <ID>` | M | 27, 28 | Bundled: view 3 (one row per instance: completed, volume, completion rate, fee, dev fee sent, dispute rate, version) and the single-order lifecycle view (every version in chronological order + its dev fee). Both are thin assemblies over aggregations that already exist. |
| 30 | `test: end-to-end backfill and stats against a local relay` | M | 02, 20, 28 | SPEC §12 E2E: start the local relay, publish the fixture set, run `backfill` then `summary --json`, compare against a committed expected JSON. Enforce the first of the two coverage gates of SPEC §12 — 80% — in CI from this PR onward; the second is PR 45. |
| 31 | `docs: README` | M | 29, 30 | The document that turns a working binary into a usable tool: what bestiario is, **what it cannot measure** (SPEC §6.9, stated up front rather than discovered later), install, configure, first backfill, and a worked example — real output, not a synopsis — of every command that exists by then. Deliberately at the end of phase 2 rather than with the rest of the documentation in PR 44: this is the first point at which someone who did not write it can run it, and a tool nobody else can run is not finished. Test: the commands in the README are executed by the E2E suite from PR 30, so a README that has drifted fails CI rather than misleading a reader. |

---

## Phase 3 — Valuation and inference

Where the observed/inferred distinction of SPEC §5 starts earning its keep.

| # | Title | Size | Depends | Scope |
|---|---|---|---|---|
| 32 | `feat(ingest): parse and store kind 30078 rates` | M | 19, 20, 21 | Parser per SPEC §2.5, `repo::rates`, wired into the pipeline and into the backfill/sync kind lists. Tests per fixture including a malformed `content`. |
| 33 | `feat(stats): rate lookup with age reporting` | M | 32 | `rate_at(pubkey, fiat, at_ts) -> Option<RateQuote>` picking the newest snapshot at or before `at_ts`. `RateQuote { rate, age_secs, source: RateSource }`, where `RateSource` is `Instance` or `Fallback { pubkey }` — the fallback has to be a field, not a footnote, because §5 requires every inferred figure to carry the provenance that qualifies it, and a caller cannot re-derive it from a bare pair. This is the single dependency of every converted figure. Tests: exact hit, stale hit with correct age, fallback names the instance it came from, no rate at all. |
| 34 | `feat(stats): observed volume metrics` | L | 24, 33 | SPEC §6.2 observed rows: sats volume, fiat volume per currency, average/p50/p90 ticket, size-distribution buckets, largest order, volume by kind. `stats volume --by ...`. |
| 35 | `feat(stats): volume in a reference currency` | M | 34 | The inferred conversion row: `amount_sats × rate(fiat, ≤ success_at)`, reported with `rate_age_secs` in the `error` field. `stats volume --in USD`. Tests asserting the error column is populated and the metric is marked `inferred`. |
| 36 | `feat(stats): volume inferred from dev fees` | M | 35, 15, 25 | `dev_fee / (fee_in_force × dev_fee_pct)` per SPEC §5, with the ±1-sat rounding error amplified by `1/(fee×pct)` propagated into `error`, and the implied-vs-observed comparison of SPEC §6.6. Uses `fee_in_force` from PR 15 and the per-instance `dev_fee_percentage` assumption from config. Tests with hand-computed inverses and error bounds. |
| 37 | `feat(stats): market structure metrics` | L | 34 | SPEC §6.3: buy/sell pressure by count and volume, premium average/p50 by fiat and kind, premium spread, market-vs-fixed split, range orders and average width, fiat ranking with top-3 concentration and HHI, payment-method ranking, first sightings. `stats market --by ...`. |
| 38 | `feat(stats): timing and funnel metrics` | L | 24 | SPEC §6.4 and §7: time to fill, time to complete, full cycle, time to cancel (p50/p90 by fiat, method, kind), book age, and the `pending → in-progress` vs `pending → canceled` funnel. Reads `order_versions` directly — this is the payoff for persisting every version. `stats timing --by ...`. |

---

## Phase 4 — Discovery, series and views

| # | Title | Size | Depends | Scope |
|---|---|---|---|---|
| 39 | `feat(stats): exchange rate metrics` | M | 33 | SPEC §6.8: current rate per instance and fiat, cross-instance disparity (`max/min − 1` at the same instant), feed freshness and dead-feed detection. `stats rates --fiat F`. |
| 40 | `feat(nostr): relay discovery via kind 10002` | M | 17 | Parse NIP-65 relay lists for each configured instance, store in `relays` with `source = nip65:<pubkey>`, and add discovered relays to the connection set when `discover_relays = true`. Test: discovery off → relay set unchanged. |
| 41 | `feat(ingest): accept unknown instances` | S | 18 | Honour `accept_unknown_instances = true`: any pubkey publishing events with `y = ["mostro", …]` is indexed and auto-registered in `instances`. Test: an unknown pubkey is rejected with the flag off and stored with it on. |
| 42 | `feat(cmd): series` | L | 34, 24 | `bestiario series <metric> --by month\|week\|day --split instance\|kind\|fiat`, over any metric family from §6.1/6.2/6.6/6.7, with Δ per bucket. Needs a small metric-registry indirection so new metrics become series-able without touching this command. |
| 43 | `feat(cmd): market <FIAT>` | M | 37, 38 | View 5 of SPEC §6.10 for a single currency: buy/sell pressure, premium, methods, time to fill, and which instances trade it. |
| 44 | `docs: usage guide and metric glossary` | M | 31, 42 | Extends the README of PR 31 to cover what phases 3 and 4 added: a worked example of every remaining view, and — the part that matters — a glossary separating **observed**, **inferred** and **derived** per SPEC §5. From phase 3 onward some numbers carry an assumption, and a reader who cannot tell which will quote an inferred figure as a measurement. |

---

## Phase 5 — Hardening

One PR, deliberately placed here rather than enforced continuously. Hunting
uncovered branches is only worth doing once the metric catalog has stopped
moving; done earlier it means writing tests for code that is about to change.

| # | Title | Size | Depends | Scope |
|---|---|---|---|---|
| 45 | `test: raise coverage to the second gate` | L | 22, 36, 37, 38, 39, 40, 41, 42, 43, 44 | Raise the CI gate from the 80% of PR 30 to **≥ 95% overall, and 100% for `crates/stats` and `ingest::parse`** (SPEC §12). Those two layers are plain functions over plain data, so an uncovered line there is a case nobody thought about, not a case that is awkward to reach — which is why they are gated separately instead of averaged into one number that can hide them. Work: a per-crate coverage report in CI, then close the gaps, which in practice means the parser branches for malformed tags and the aggregation branches for empty and single-element inputs. The overall gate stops at 95% on purpose: the residue is I/O failure handling — a relay dropping mid-subscription, a full disk — where the test costs more than the line is worth, and that judgement is recorded here rather than left as an unexplained shortfall. |

---

## Phase 6 — Publication over Nostr

Specified in full in [`docs/NOSTR-PUBLICATION.md`](NOSTR-PUBLICATION.md), and
referenced from SPEC §13.5. Required, like everything before it: the figures
are worth computing because somebody reads them, and this is how they leave
the machine that computed them.

It follows PR 45 rather than interleaving with it because a published document
format is a promise to every client that ever parsed one — restating a figure
is specified (§8), changing the shape it arrives in is a `schema_version` bump
— and the promise is cheaper to make once the metric catalog has stopped
moving. Its rows merge under the coverage gate PR 45 raises.

Section references in the `Scope` column below are to
`docs/NOSTR-PUBLICATION.md` unless they say `SPEC`.

| # | Title | Size | Depends | Scope |
|---|---|---|---|---|
| 46 | `feat(publish): the document model` | M | 45 | The `d` grammar of §3 as a type that parses and renders, the tag set of §11, and `schema_version`. Pure functions over plain data, no relay and no database, so the grammar is testable as a grammar. A `d` value is the only thing a client constructs, so a typo must be a parse failure and never a fuzzy match — which is a property worth a test table rather than a code review. |
| 47 | `feat(publish): a snapshot in one pass` | L | 46 | Every document of a snapshot computed from one read of the archive, sharing one `snapshot_id` (§7): window documents carrying the SPEC §10 metric records verbatim, series partitions in the columnar form of §6.2. Both split a per-run envelope from the `payload` that holds the figures, and the payload serialises deterministically — the hash of §5 is taken over it, so the same figures must produce the same bytes or a closed partition is never cacheable. A series partition is a series, so it goes through the aggregation of PR 42 rather than a second implementation — computing it twice would be two answers under one heading. Absence follows §6.3: a bucket outside coverage is `null` in every column, counts included, which is the rule the daily reports already apply and the single most misleading thing this feature could get wrong. |
| 48 | `feat(publish): the index` | M | 47 | `d = index` (§5): what exists, what changed and what is current. Payload hash per document — never over the whole content, which carries a fresh `snapshot_id` every run — plus `revision`, `coverage` from the archive's real extent, and the `resolutions` a client picks from. Written to be shardable by year later without a client change (§5.1). |
| 49 | `feat(cmd): publish --dry-run` | M | 48 | The command, the `[publish]` configuration section, and the size gate of §9.1: NIP-11 `limitation.max_content_length` read per relay at startup, checked against the configured ceiling, and a document over it is an error naming the document rather than a silent relay rejection. `--dry-run` prints sizes and hashes; `--out` writes the files the site serves before its relay connection is live. Signs nothing, publishes nothing: the whole snapshot is reviewable before a key is involved. |
| 50 | `feat(publish): signing and relay publication` | M | 49 | The signing key from `[publish].nsec` or a file path, never from a flag, and publication to `[publish].relays` — configured separately from `[nostr].relays` because reading and writing are different trust decisions. The index goes last, so an index naming a snapshot implies its documents are already there (§7). |
| 51 | `feat(publish): restatement and --republish` | M | 50 | `revision`, `restated_at` and `restated_because` (§8), and the rule that an unchanged payload hash is not a revision and is not re-signed during an ordinary run. `--republish [--from] [--until]` regenerates a range from the archive alone, which is what makes "the relay is not the archive" (§1.1) true rather than aspirational: the recovery path for a pruned relay, a new relay or a schema migration. It overrides that skip — the documents a pruned relay is missing are mostly the unchanged ones, so a run that honoured the skip would send it nothing — and signs afresh rather than replaying stored events, because a cache of signed events is the state §1.1 says the daemon does not keep. |
| 52 | `feat(publish): per-instance orders documents` | M | 51 | `orders:<window>:i:<pubkey>` for every instance the archive knows (§6.1.1): that instance's §6.1 activity block, plus the same block per currency it traded. The cross of instance against currency exists in no other document — `instances` and `compare` carry one row per instance, `market` the network's concentration — and it is what a client needs to render "this instance trades ARS, USD and BRL, in these proportions". The currency blocks partition the instance's orders, so a client may sum them across currencies and across instances; the network-wide `orders` document deliberately carries none, because the network's currency list is unbounded and nine figures per code walks the largest document in the snapshot into the ceiling of §9.1. `docs/NOSTR-CLIENT.md` is the catalogue this makes worth writing: every address and every metric, for whoever builds the client. |
| 53 | `feat(publish): the network's orders by currency` | S | 52 | Four counts per currency on the network-wide `orders:<window>` — `created`, `completed`, `canceled`, `open_now` — so "how many successful ARS orders did the network do" is one document rather than a sum over every instance. Four and not the nine of PR 52's scoped blocks because the network's currency list has no ceiling and §9.1 does: at ~85 bytes a metric, nine figures over a hundred codes is ~76 KB and past the default limit, in the largest document of the snapshot, where the failure mode is a run that publishes nothing. The four are the ones that sum, so the per-instance documents still add up to this one — asserted, not described. Added in the snapshot rather than in `series::Family::Activity`, so the series gains no column per currency: a column per code per bucket is the same size problem in the shape that already repeats a row per day. |

---

## Phase 7 — Order outcomes

Splitting the canceled orders by how they closed, so a reader sees what became of the orders that did not complete instead of an abandonment rate that named them wrongly. Issue #106.

| # | Title | Size | Depends | Scope |
|---|---|---|---|---|
| 54 | `feat(stats): untaken and not-completed orders` | M | 53 | Issue #106. SPEC §6.1 splits `canceled` by the leg that closed the order — the latest version before the first cancel: `untaken` (from `pending`, a requeue included), `not_completed` (from `in-progress`) and `unclassified` (nothing archived before the cancel), with `untaken_rate` and `not_completed_rate` over `completed + canceled`, the completion rate's denominator, so the four add up to every order that closed. Dated by `canceled_at`, like the rest of §6.1. Published in every `orders` document and as series columns, not in the network's currency blocks (the size argument of row 53). `abandonment_rate` stays, deprecated, until the frontend reads the new figures. |
| 55 | `refactor(stats)!: drop the abandonment rate` | S | 54 | Issue #106, once bestiario-fe#48 ships. Removes `abandonment_rate` from `Activity`, the documents, the series columns and the docs; breaking for any other client, which `docs/NOSTR-CLIENT.md` states. |

---

## Verifying the graph

Two properties are worth checking mechanically rather than by reading, because
both failed review at least once:

1. Numbering is contiguous, and every `Depends` entry names a row that exists
   and precedes it.
2. **Every row before PR 45 is reachable from it.** The hardening pass
   measures coverage of the finished project, so anything earlier that it does
   not transitively depend on could legitimately land after it — which would
   make the coverage figure a measurement of an incomplete tree. Phase 6 comes
   afterwards by design and is excluded: its rows merge under the gate PR 45
   raises, rather than being measured by the run that raises it.
3. **The detailed tables match the phase map.** The map is the declared
   contents of the plan; checking the tables against their own length would
   let a whole phase be deleted without complaint.

```bash
python3 scripts/check-roadmap.py
```

## Sequencing notes

- **Parallelisable clusters.** Within phase 1, PRs 08–11 (parsers) are
  independent of 12–15 (repositories) once 07 lands. Within phase 2, PRs
  24/25/26 are independent of each other once 23 lands. Within phase 3, PRs 37
  and 38 do not depend on each other.
- **The critical path** is 01 → 03 → 04 → 05 → 06 → 12 → 16 → 19 → 20 → 23 →
  24 → 28. Anything
  blocking one of those blocks the first useful release.
- **Do not start phase 3 before PR 30.** The E2E test is what makes it safe to
  add inference on top: without it, an inferred number that is wrong for the
  boring reason (bad ingestion) is indistinguishable from one that is wrong for
  the interesting reason (bad assumption).
- **Open questions from SPEC §14** are deliberately not scheduled. The `rating`
  tag stays in `raw_json`; the upstream `order-id`-on-38386 proposal is an
  issue against `MostroP2P/mostro`, not a PR here; instance aliases become a
  config addition to PR 03 only if a nameless instance actually shows up in
  phase 1.
