---
name: boxdb-effect
description: Use Effect SQL on BoxDB through @boxdb/effect-adapter. Read before providing SqlClient, writing Effect SQL queries, transactions, error handling or migrations on a BoxDB database.
---

# Use Effect SQL on BoxDB

Read the `boxdb` skill first: it holds BoxDB's SQL types, value mappings and
transaction contracts. This skill covers what the Effect SQL client adds. The
full guide with examples is this package's README, installed at
`node_modules/@boxdb/effect-adapter/README.md`.

## Provide the client

- `layer({ client })` provides `SqlClient` and `BoxDBSqlClient`, whose `client`
  field is the borrowed BoxDB connection. Own the client's lifetime yourself,
  for example with `Effect.acquireRelease` around `BoxDB.open` and `close`.
- `make(config)` builds the client without a layer and requires `Reactivity`.
  `transformQueryNames`, `transformResultNames` and `spanAttributes` work as in
  other Effect SQL drivers.
- Integer cells are always `bigint`; `SqlClient.SafeIntegers` has no effect.
- `stream` reads the complete result before emitting rows. `updateValues` is
  unsupported.
- Interrupting a fiber cancels its queued statement or interrupts running SQL.

## Transactions

Use `sql.withTransaction`: top-level calls begin a BoxDB transaction and nested
calls create savepoints. Set the mode, `readOnly` or `timeoutMs` by providing
`TransactionOptions`, imported from `@boxdb/effect-adapter`, for the top-level
call:

```ts
sql.withTransaction(work).pipe(Effect.provideService(TransactionOptions, { mode: "immediate" }));
```

`SqlClient.BeginTransaction` is ignored, and transaction-control SQL is rejected.

## Errors and migrations

- Failures are `SqlError` values; `findBoxDBError(error)` returns the original
  `BoxDBError`. Unique violations map to `UniqueViolation`, other constraint
  failures to `ConstraintError`, busy or locked databases to `LockTimeoutError`,
  transaction timeouts to `StatementTimeoutError` and closed connections to
  `ConnectionError`.
- Run migrations with `Migrator` from `effect/sql` or with BoxDB's `MigrationSet`
  on the borrowed client.
