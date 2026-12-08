---
name: boxdb-better-auth
description: Use Better Auth on BoxDB through @boxdb/better-auth-adapter. Read before configuring Better Auth's database, generating its schema or adding auth plugins on a BoxDB database.
---

# Use Better Auth on BoxDB

Read the `boxdb` skill first: it holds BoxDB's SQL types, value mappings and
transaction contracts. This skill covers what the Better Auth adapter adds. The
full guide with examples is this package's README, installed at
`node_modules/@boxdb/better-auth-adapter/README.md`.

- Pass `betterAuthAdapter(client)` as Better Auth's `database`. Set `usePlural`
  or `debugLogs` in its second argument. The adapter borrows the client; close
  it when the application shuts down.
- The adapter maps models, fields, IDs, dates, booleans, JSON and arrays through
  Better Auth's adapter factory. Generated string IDs and serial numeric IDs
  both work.
- Create the schema once, with Better Auth's schema generation command or
  `adapter.createSchema(options)` followed by `client.exec(schema.code)`.
  Generation creates an initial schema only: for plugin or schema changes, write
  a reviewed BoxDB migration for the difference.
- Keep integer numeric fields within JavaScript's safe integer range.
- Better Auth transactions use explicit BoxDB transactions, and `consumeOne` and
  `incrementOne` run as single atomic statements under concurrent requests.
