---
name: boxdb-drizzle
description: Use Drizzle ORM on BoxDB through @boxdb/drizzle-adapter. Read before writing Drizzle schemas, queries, relational queries, transactions or migrations for a BoxDB database.
---

# Use Drizzle on BoxDB

Read the `boxdb` skill first: it holds BoxDB's SQL types, value mappings and
transaction contracts. This skill covers what the Drizzle adapter adds. The full
guide with examples is this package's README, installed at
`node_modules/@boxdb/drizzle-adapter/README.md`.

## Connect

- Create the database with `createDrizzleDatabase(client, { schema })`, passing
  a `BoxDB` client or a BoxDB transaction handle. The adapter borrows the client:
  its owner closes it, for example with `await using`.
- For cancellation across Drizzle work, open a BoxDB transaction with a signal
  and create the Drizzle database from its handle.
- Drizzle transaction callbacks use BoxDB transaction handles; nested callbacks
  use savepoints. `batch` is atomic.
- Apply migrations with the adapter's `migrate(db, { migrationsFolder })`. It
  applies each migration's SQL and journal entry in one transaction.

## Declare columns

- Declare integer columns as `integer().$type<bigint>()`: BoxDB returns every
  integer cell as `bigint`. `integer({ mode: "boolean" })` maps to boolean and
  `integer({ mode: "timestamp" })` to `Date`.
- Declare BoxDB types with the adapter's builders: `decimal({ precision, scale })`,
  `uuid()`, `instant()`, `date()`, `time()`, `dateTime()`, `interval()` and
  `json()`. Their values are strings, keeping exact decimals and microseconds;
  `time()` uses `"09:30:00.000000"`, without a date or zone.
- `json()` serializes and parses complete documents. `$type<T>()` names the
  application type without validating it at runtime.
- Create the matching SQL columns through BoxDB migrations; builders expose the
  native declarations, such as `DECIMAL(20,2)`, for schema generation.

## Relational queries

`with` loads related rows as JSON documents. Related rows map like direct reads,
except:

- Related integers become `bigint` only within the safe integer range; a larger
  one throws `RangeError`. Select such columns directly or through a join.
- Related DECIMAL values are normalized: `12.50` arrives as `"12.5"`.
