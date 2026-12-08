<!-- active-globs: desktop/lean/FujiDesktop/*Pill*, desktop/lean/FujiDesktop/*Nav*, android/**/*Pill* -->
# `fuji-bridge` Roadmap & Non-Overlapping Contribution Targets

_Layer 3 — Local-First Fujifilm Camera Bridge (`fuji-core` + `lean-ui` + Android)_

This file maps **what is actively in flight** (so contributors do not collide with ongoing waves) and **self-contained targets that are safe to grab right now** via the fast-tracked `tier:mechanical-only` PR lane (see [`CONTRIBUTING.md`](CONTRIBUTING.md)).

---

## 1. Active Tracks (In-Flight — Avoid Overlapping Here)

PRs touching the active path globs below are automatically tagged `warn:active-overlap` by `.github/workflows/triage.yml`.

| Active Track | Active Path Globs | Current Scope |
| :--- | :--- | :--- |
| Floating Frosted Navigation Pill Bar (`#2`) | `desktop/lean/FujiDesktop/*Pill*`, `desktop/lean/FujiDesktop/*Nav*`, `android/**/*Pill*` | Floating frosted navigation bar matching Folio Photos across Linux & Android |

---

## 2. Open & Safe-to-Grab Contribution Targets (`tier:mechanical-only`)

These targets sit outside `[verify] protected_paths` in [`turbo-lean.toml`](turbo-lean.toml), so clean PRs get instant mechanical verification and fast-track review/merge:

| Target | Scope (Outside Protected Paths) | Local Verification | Win Metric |
| :--- | :--- | :--- | :--- |
| **PTP/IP & USB-C 512 B packet-realignment and `.part` resume tests** | `crates/fuji-core/**` | `cargo test` | Deterministic resume on interrupted RAF+JPEG transfers |
| **Fujifilm MakerNote film-simulation & recipe corpus vectors** | `crates/fuji-core/**` | `cargo test` | Complete recipe tag decoding across X100VI, X-T5, X-Pro3, and GFX |
| **`FujiDesktop` pure Lean state projection lemmas & helpers** | `desktop/lean/FujiDesktop/**` *(outside `Spec.lean` & active nav files)* | `turbo-lean --project-dir desktop/lean pr-verify` | Clean `0 sorryAx` transfer-queue state derivations |

### Claim Hygiene (No Permanent Locks)

- Comment on an existing issue (or open a short issue) linking your branch when starting a target.
- **Claims expire automatically after 7 days** without an open draft or ready PR so tasks never stay permanently locked.
