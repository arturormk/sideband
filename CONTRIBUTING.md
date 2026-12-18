# Contributing

Sideband is in early development, ahead of its first trial. Issues and pull requests are
welcome, but the design is still settling: for anything larger than a fix, open an issue
to discuss it first.

Security problems go through [SECURITY.md](SECURITY.md), never a public issue.

## Before you start

- [docs/BLUEPRINT.md](docs/BLUEPRINT.md) is the design. Its indexes
  ([BLUEPRINT_INDEX.md](docs/BLUEPRINT_INDEX.md), [BLUEPRINT_TOPICS.md](docs/BLUEPRINT_TOPICS.md))
  find the right section.
- [docs/BLUEPRINT_REQUIREMENTS.md](docs/BLUEPRINT_REQUIREMENTS.md) lists the hard constraints
  (C1–C42) and the decision log (D1–D12). A change must keep to them: in particular, Sideband
  distributes information and never orchestrates (no task assignment, workflow enforcement or
  completion tracking: C5, C37).
- [docs/PLAN.md](docs/PLAN.md) is the plan, and the owner's direction where it differs from
  the blueprint.

## Checks

What CI runs, from the repository root:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets
cargo test --workspace
(cd web && npm ci && npm run build && npm run lint)
```

The server's integration tests run against a real `vaultdb serve` and skip when `vaultdb`
isn't on PATH. Install [VaultDB](https://github.com/arturormk/vaultdb) to run them (see the
README). CI runs them, and `web/e2e/run.sh`, in its `integration` job, against the VaultDB
commit in `VAULTDB_REV` (`.github/workflows/ci.yml`); move it forward by hand. For a change to the web
client, also run `web/e2e/run.sh --stop` (Chrome, end to end; see [web/README.md](web/README.md)).

## Conventions

- Rust 2024, minimum Rust 1.89 (CI checks it).
- VaultDB only through `vaultdb serve`'s JSON API, never as a library (D1); values in queries
  go in `params`.
- When the blueprint changes, update its indexes in the same change; when an open decision
  is made, add it to the decision log.
- By contributing you agree that your contribution is licensed under the [MIT License](LICENSE).
