---
name: boxdb-db0
description: Use db0 on BoxDB through @boxdb/db0-adapter, for example in Nitro or Nuxt. Read before writing db0 queries or transactions on a BoxDB database.
---

# Use db0 on BoxDB

Read the `boxdb` skill first: it holds BoxDB's SQL types, value mappings and
transaction contracts. This skill covers what the db0 connector adds. The full
guide with an example is this package's README, installed at
`node_modules/@boxdb/db0-adapter/README.md`.

- Create the database with `createDatabase(db0Connector(client))`. The connector
  borrows the client: `dispose` neither closes nor commits it.
- `prepare` returns a synchronous descriptor; `all`, `get` and `run` execute
  asynchronously. Each `bind` returns an independent binding, and `undefined`
  binds as SQL NULL.
- Integer row cells, `changes` and `lastInsertRowid` are `bigint`.
- For a transaction or cancellation, pass a BoxDB transaction handle to
  `db0Connector` and commit through that handle. Transaction-control SQL such
  as `BEGIN` is rejected.
