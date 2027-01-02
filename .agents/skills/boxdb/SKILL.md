---
name: boxdb
description: Use BoxDB from TypeScript, Go, Rust or the CLI. Read before writing BoxDB schemas, queries, transactions or migrations, and to diagnose or recover BoxDB files. Covers application usage rather than BoxDB engine development.
---

# Use BoxDB

BoxDB is an experimental SQLite client with extended logical types, a patched
SQLite engine and optional readable YAML storage. Read the guide for the chosen
client before writing integration code; APIs and storage contracts may change
during version 0.

Prebuilt CLI, npm client and Go libraries support 64-bit Raspberry Pi OS
Bookworm+ (ARM64, glibc 2.35+). Choose `linux-arm64` for npm and Go binaries,
or `aarch64-unknown-linux-gnu` for the standalone CLI archive.
Follow the client guide for installation.

The [documentation index](https://github.com/lebedev-nikita/boxdb/blob/main/docs/index.md)
routes first-time users to the quickstart, SQL overview and deployment guide.
The same guides are published at https://lebedev-nikita.github.io/boxdb/.

## Choose the client guide

The links point to the BoxDB repository at this skill's version. When a BoxDB
checkout is available, read the same paths locally. Read only the guides
relevant to the task.

- TypeScript on Node.js or Bun: [packages/typescript/README.md](https://github.com/lebedev-nikita/boxdb/blob/main/packages/typescript/README.md).
  Use this for installation, bound queries, transaction handles, cancellation,
  connection ownership and bigint values. Queries execute asynchronously.
- Go: [packages/go/README.md](https://github.com/lebedev-nikita/boxdb/blob/main/packages/go/README.md).
  Use this for the cgo build, `database/sql`, connection pooling, contexts and
  Scanner/Valuer types. Use a prebuilt native library matching the Go module
  version, or build it from a checkout.
- Rust: [docs/rust.md](https://github.com/lebedev-nikita/boxdb/blob/main/docs/rust.md)
  and the example and public API in [src/lib.rs](https://github.com/lebedev-nikita/boxdb/blob/main/src/lib.rs).
  In a checkout, use `cargo doc --no-deps --open` for the API reference.
- CLI: [packages/cli/README.md](https://github.com/lebedev-nikita/boxdb/blob/main/packages/cli/README.md).
  Install with `brew install lebedev-nikita/tap/boxdb` for a standalone CLI
  without Node.js, or `npm install -g @boxdb/cli` for the npm distribution.
  Use `boxdb --help` for options and `.help` inside the interactive shell.
- Drizzle, Better Auth, db0 and Effect SQL: each adapter package ships its own
  skill, `boxdb-drizzle`, `boxdb-better-auth`, `boxdb-db0` or `boxdb-effect`,
  covering what the adapter adds to this one. Read it alongside this skill;
  without it, read the adapter's README in `node_modules/@boxdb/<adapter>/`.

## Apply BoxDB contracts

- Bind application values separately from SQL. In TypeScript, use tagged
  queries and `identifier()` for dynamic identifiers. Use the client's documented
  parameter forms when executing raw SQL.
- Validate TypeScript query results with a runtime schema, for example Zod,
  before accessing row fields. Results are `unknown[]`; `get()` returns
  `unknown`. Derive application types from validated data. Query APIs accept
  no result-type generic; see the TypeScript guide for validation examples.
- Follow the selected client's value mappings. TypeScript integer results use
  bigint; Go UINT64 results above INT64_MAX use decimal strings that can be
  scanned into uint64.
- Execute transaction work through its transaction handle. TypeScript root
  requests wait for the active transaction; finish it before awaiting root work.
  Adapters borrow the client, so its owner closes it.
- Choose binary storage for concurrent connections or virtual tables. Readable
  YAML executes in memory, has one writer per file and is a log: one line per
  transaction, replayed when the file is opened. VACUUM rewrites it as a compact
  log. Branches merge with `merge=union` in `.gitattributes`; changes that no
  longer apply fail with `BOXDB_CONFLICT` and their line. See [storage](https://github.com/lebedev-nikita/boxdb/blob/main/docs/storage.md).
  YAML files of BoxDB 0.8 and earlier fail with `BOXDB_FORMAT`; convert them to
  binary with BoxDB 0.8, then back to readable.
- Keep `sqlite_schema` compatibility distinct from query/write compatibility:
  binary files keep standard SQLite `STRICT` schemas readable by unmodified
  `sqlite3` and Litestream, while native values, indexes and typed writes
  require BoxDB's patched engine. Use BoxDB's conversion or SQLite backup
  facilities for live binary databases, accounting for the WAL. Pre-0.12.0
  database files are not automatically migrated: old `DECIMAL(p,s)` CHECKs can
  fail on writes and old schemas can still fail Litestream; keep backups and
  export with the previous version before rebuilding.

## SQL differences from SQLite

Read [storage and type declarations](https://github.com/lebedev-nikita/boxdb/blob/main/docs/storage.md#extended-schema)
before writing schemas or migrations. Create and alter typed schemas through
BoxDB so logical metadata stays consistent.

- Declare every column's type explicitly, including generated columns and
  ALTER TABLE additions. Use explicit `ANY` to preserve storage classes.
  Ordinary tables are STRICT by default; lossless conversions such as `'42'`
  to INTEGER remain allowed. CREATE TABLE AS SELECT infers physical types,
  using ANY where necessary, but does not infer extended logical metadata.
- Use `INTEGER` or `INT8/16/32/64`, and `UINT8/16/32/64` for unsigned integers.
  `INT`, `SMALLINT` and `BIGINT` declarations are rejected. `INT64` and `SERIAL`
  map to SQLite INTEGER, including rowid aliases with PRIMARY KEY. Use
  `REAL`/`DOUBLE`, `VARCHAR(n)` and `DECIMAL(p,s)`; `FLOAT`, `DOUBLE PRECISION`,
  `CHARACTER VARYING` and `NUMERIC` are unsupported. Integer widths, VARCHAR
  length, BOOLEAN's 0/1 values and decimal precision/scale are enforced.
- Declare enums inline as `ENUM('todo','doing','done')`, optionally with NOT NULL
  and DEFAULT. Labels must be unique string literals; comparison and ordering
  use BINARY text order, not declaration order. Other collations, named enum
  types, ALTER TYPE and SQL casts to ENUM are unsupported. Rebuild the table
  to change labels. Typed arrays use declarations such as `TEXT[]`, `INT64[][]`
  and `ENUM('todo','done')[]`; serialize complete arrays as JSON in clients that
  bind strings. `DOUBLE[]` is distinct from sqlite-vec's packed vectors.
- Mark columns that are set on insert and never updated with `READONLY`, for
  example `tenant_id UUID NOT NULL READONLY`. Any UPDATE assigning one fails
  with `BOXDB_CONSTRAINT_READONLY`, even with an unchanged value; INSERT OR
  REPLACE still replaces the row. Leave columns writable when an ORM updates
  complete rows. See [read-only columns](https://github.com/lebedev-nikita/boxdb/blob/main/docs/sql.md#read-only-columns).
- Cast expressions explicitly, for example `CAST(? AS DECIMAL)` or
  `CAST(? AS INSTANT)`. Native decimal, UUID, temporal and unsigned casts are
  supported. SQL CAST does not cover every logical column type; see the
  storage guide before adding extended casts.
- Use typed columns and related tables by default. Do not create JSON columns
  unless the developer explicitly requests them. JSON is an opaque validated
  document: serialize and parse in the client.
  SQL can build documents with `json_object`, `json_array`,
  `json_group_array`, `json_group_object`, `json` and `json_quote`; wrap JSON
  and typed array columns in `json(column)` to nest them as documents. DECIMAL
  values become strings and BOOLEAN values `0`/`1`. JSONB, `->`, `->>`,
  `json_extract` and other functions that read or edit documents are
  unavailable. See
  [Build JSON in queries](https://github.com/lebedev-nikita/boxdb/blob/main/docs/sql.md#build-json-in-queries).
- For exact amounts, bind decimal strings and use `CAST('0.1' AS DECIMAL)` in
  expressions; casting the REAL literal `0.1` preserves its binary approximation.
  Read
  [native decimals](https://github.com/lebedev-nikita/boxdb/blob/main/docs/native-decimal.md)
  before arithmetic: REAL mixing requires explicit conversion, `/` and AVG
  reject nonterminating decimal results, and assignments reject excess scale
  without rounding. Use `decimal_div` and `decimal_round` for explicit rounding.
  Unsigned arithmetic preserves width and rejects negative or overflowing
  results; REAL arithmetic also requires explicit conversion.
- Read [temporal types](https://github.com/lebedev-nikita/boxdb/blob/main/docs/temporal.md)
  before temporal queries. INSTANT accepts an offset and normalizes to UTC;
  DATETIME has no zone. TIME is a time of day without a date or zone: bind
  `HH:MM:SS` with an optional fraction; results use `HH:MM:SS.ffffff`.
  Use Rust `Type::Time` / `Value::Time`, Go `boxdb.Time` and ordinary strings
  in TypeScript. Preserve canonical strings for
  microsecond precision. TIME supports comparison, indexing and explicit
  casts from DATETIME/INSTANT; temporal arithmetic and functions such as
  `extract` and `date_trunc` do not accept TIME.
  For other temporal types, use native casts for arithmetic and calls such as
  `extract('year', value)`, `date_trunc('day', value)` and `make_interval(0,1)`.
  SQLite's `date()`, `datetime()` and `strftime()` retain their text contracts.
- Reserve `__boxdb_` names and avoid column names ending in `?` (reserved for
  nullable YAML schema fields). Non-native logical types require main-database
  tables; native scalar types also support TEMP and attached tables.

```sql
CREATE TABLE tasks (
    id INTEGER PRIMARY KEY,
    status ENUM('todo','doing','done') NOT NULL DEFAULT 'todo',
    budget DECIMAL(12,2),
    due_at INSTANT,
    tags TEXT[]
);
```

## Migrations and schema export

Use `db/migrations` for SQL migrations and `db/schema.yaml` for the YAML schema
dump, relative to the project root, unless the project specifies other paths.
After applying schema changes, refresh the dump from the project root, replacing
`database.yaml` with the actual database path:

```sh
mkdir -p db
boxdb schema dump database.yaml --format yaml > db/schema.yaml
```

Format new SQL files and migrations with `boxdb fmt` (use `--check` in CI and
`--stdin --stdin-path {buffer_path}` for editor format-on-save). Do not
reformat migrations already applied to existing databases, because SHA-256
checksums are verified.

Lint SQL files and migrations with `boxdb lint` (pass `--check-down` and
`--format readable` for migration directories when applicable, `--schema` with
a `.sql` file, migration directory or `db/schema.yaml` for standalone queries,
and `--json` for structured output). Warnings exit 0; contract, syntax and
migration errors exit 1.

Read [migrations](https://github.com/lebedev-nikita/boxdb/blob/main/docs/migrations.md)
for migration commands and schema export details.

## Diagnose and recover files

For corruption, invalid stored values or a failed restore, read
[diagnostics and recovery](https://github.com/lebedev-nikita/boxdb/blob/main/docs/recovery.md)
and [client errors](https://github.com/lebedev-nikita/boxdb/blob/main/docs/client-errors.md).
Use the matching client's file-maintenance API or the CLI:

```sh
boxdb check data.db --full --json
boxdb repair data.db repaired.db --rebuild-indexes --json
boxdb recover damaged.db recovered.db --json
```

- Check an existing source; maintenance does not create a missing database.
  Inspect both report `status` and `complete`, even when the API returns no error.
  `incomplete` means checks could not finish, not proven corruption.
- Repair rebuilds indexes from readable tables into a new binary file. Recovery
  salvages available SQLite or YAML data and always reports possible loss.
  Inspect output validation and warnings before using it. Keep rejected YAML
  fragments in the reported `.rejected` file; they contain source data.
- Use new destinations and preserve the source with its SQLite sidecars. Stop
  writers before recovery. Native values require BoxDB's engine; do not assume
  an ordinary `sqlite3` export/import preserves them.
- Branch on error codes rather than message text. Physical corruption invalidates
  the connection; close it and diagnose the file. An `unknown` operation outcome
  can include applied writes, so do not blindly retry. Keep cleanup failures with
  the original error.
- Use Litestream for binary replication and restoration, then check the restored
  file with BoxDB. Readable YAML needs a separate file-backup strategy.

## Further references

For full-text, vector, Unicode or regexp queries, read
[extensions](https://github.com/lebedev-nikita/boxdb/blob/main/docs/extensions.md).
