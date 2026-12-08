Use TDD.

Package publishing scripts are exempt from TDD. Do not add or maintain automated
tests for package publishing scripts.

This library is in development. Backward compatibility is not required; update
APIs, storage contracts, and callers directly without compatibility layers.
Keep SQLite's standard binary page and record encoding.

Keep JSON as opaque validated documents. SQL JSON/JSONB inspection and editing
are out of scope.

Keep user documentation and the usage skills in sync with public API and
behavior changes: the core BoxDB skill (`.agents/skills/boxdb/SKILL.md`) and
each adapter's skill (`packages/*/skills/*/SKILL.md`). Adapter skills cover only
what the adapter adds and point to the core skill.

Mechanism over policy: add a core capability only when it cannot be built on
the public API, and keep application policy in user code or optional packages.

Patch the SQLite engine only at value, expression and record boundaries through
the checked anchors in `vendor/libsqlite3-sys/boxdb.rs`. Transactions, metadata,
SQL preprocessing and hooks live in Rust.

Keep `sqlite_schema` standard SQLite SQL. BoxDB-only objects live in
`__boxdb_*` metadata tables, parsed and executed by Rust.

BoxDB guarantees hold for writes through BoxDB connections; external SQLite
writers bypass validation. Logical metadata features cover the `main` database.

`packages/effect-adapter` uses Effect. Before writing Effect code, read
`packages/effect-adapter/node_modules/effect/AGENTS.md` completely and follow its
links when required; search `node_modules/effect/src` there for APIs it omits.
