# NEXORA PDV — Agent Guide

Point-of-sale system for counter retail, written in Rust with a Slint UI and
a local SQLite database. See `README.md` for what the product does today.

## Architecture

Single binary `nexora-app` (desktop, one executable):

- `src/domain/` — pure business rules, zero IO. Money = integer cents
  (`Money(i64)`), never float. Quantities = milli-units (`Qtd(i64)`).
- `src/app/` — application services: use cases, permissions, session,
  receipt, shortcut table, UI bridge.
- `src/infra/` — SQLite (WAL) store and migrations, audit log, outbox,
  ESC/POS print queue.
- `ui/*.slint` — Slint UI. No business rules.

Design rules the code relies on:

- Payments, items and events are separate collections of a sale.
- Per-station sale numbering `EE-SSSSSS` + UUID — no shared central counter.
- Installments split exactly (remainder in the first one).
- Cash closeout requires a physical count; the difference is audited.
- Returns are a first-class domain operation.
- Cash withdrawal and sale cancellation require manager authorization for
  the cashier profile.

## Build & test (Windows)

Toolchain pinned to `stable-x86_64-pc-windows-gnu` (`rust-toolchain.toml`).
A 64-bit MinGW-w64 (for example WinLibs) must come first in `PATH`; an old
32-bit MinGW breaks the link step.

```bash
cargo test
cargo build
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## Conventions

- Errors: `thiserror` enums per module, no panics on user paths.
- All domain structs `Serialize`/`Deserialize` for outbox/sync payloads.
- Tests: unit tests per module plus integration tests in `tests/` against a
  real SQLite file.
- Unvalidated decisions stay marked as proposals (`[proposta]`), not facts.
- Important decisions get an ADR in `docs/decisions/`.

## Permanent technical rules

- Money: integer cents only. No financial op may touch f32/f64.
- Atomic transactions; every operation carries a unique ID (station
  sequence + UUID); writes are idempotent.
- Layers: `domain/` → `app/` → `infra/` → `ui/`. Dependencies point inward
  only.
- Permissions are checked in the application layer, never in the UI.
- Logs never contain PII, passwords, card data or full sale contents.
- SQLite WAL is never shared over a network folder; replication is by
  outbox events only (ADR 0007).
- One language in the interface (pt-BR).

## Git and GitHub

- Remote `origin` = `https://github.com/imlucsz/NexoraPDV.git`; main branch
  is `main`.
- Commit messages: Conventional Commits, written in Brazilian Portuguese in
  plain language — `tipo(escopo): descrição`, type in English (`feat`,
  `fix`, `docs`, `refactor`, `test`, `perf`, `build`, `chore`), scope and
  description in Portuguese, present tense, lowercase, no final period, up
  to 72 characters.
- No force push, no history rewrite, no `--no-verify`.
