# SQL and types

BoxDB executes SQL with its bundled SQLite engine. Familiar joins, indexes,
constraints and transactions work alongside validated logical columns.
Create and alter schemas through BoxDB so its metadata stays consistent.

## A practical schema

```sql
CREATE TABLE tasks (
    id INT64 PRIMARY KEY,
    title VARCHAR(200) NOT NULL,
    status ENUM('todo','doing','done') NOT NULL DEFAULT 'todo',
    budget DECIMAL(12,2),
    due_at INSTANT,
    tags TEXT[]
);
CREATE INDEX tasks_status ON tasks(status);
```

Ordinary tables are STRICT by default. Declare each column's type explicitly,
including generated columns and columns added with ALTER TABLE. `INT64 PRIMARY
KEY` behaves as SQLite's INTEGER rowid alias. Use `ANY` when preserving SQLite
storage classes is intentional.

## Choose a type

| Data | Declaration | Practical rule |
| --- | --- | --- |
| Signed integer | `INT8`, `INT16`, `INT32`, `INT64`, `INTEGER` | Explicit widths validate ranges; INTEGER is 64-bit |
| Unsigned integer | `UINT8`, `UINT16`, `UINT32`, `UINT64` | Full unsigned range; arithmetic checks overflow |
| Approximate number | `REAL`, `DOUBLE` | Use for floating-point measurements |
| Exact amount | `DECIMAL`, `DECIMAL(p,s)` | Bind strings; choose precision and scale deliberately |
| Text | `TEXT`, `VARCHAR(n)` | VARCHAR enforces a maximum length |
| Fixed labels | `ENUM('todo','done')` | String values; BINARY text ordering |
| Boolean | `BOOLEAN`, `BOOL` | Validates 0/1 |
| Bytes | `BLOB`, `BYTEA` | Bind bytes through the client |
| Identifier | `UUID` | Canonical UUID values |
| Point in time | `INSTANT` | Offset input; UTC output with microsecond precision |
| Calendar values | `DATE`, `TIME`, `DATETIME` | TIME and DATETIME have no time zone |
| Duration | `INTERVAL` | Separate months, days and microseconds |
| Typed collection | `TEXT[]`, `INT64[][]` | Complete arrays, serialized as JSON where required |
| Opaque document | `JSON` | Validate the document; inspect it in application code |

For declaration details and physical representations, see
[storage and extended types](storage.md). For arithmetic, read
[decimals](native-decimal.md) and [temporal values](temporal.md).

## Read-only columns

Add `READONLY` to a column that is set on insert and never changed:

```sql
CREATE TABLE invoices (
    id INT64 PRIMARY KEY READONLY,
    tenant_id UUID NOT NULL READONLY,
    amount DECIMAL(12,2)
);
```

INSERT and DELETE stay available. Every UPDATE that assigns the column fails
with `BOXDB_CONSTRAINT_READONLY`, including `SET tenant_id = tenant_id`, UPSERT
`DO UPDATE` and `UPDATE OR REPLACE`. A read-only rowid alias also rejects
assignments through `rowid`, `oid` and `_rowid_`. `INSERT OR REPLACE` and
`ON CONFLICT REPLACE` delete the conflicting row and insert a new one, so they
can store a different value; use UPSERT when a row must keep its value.

`READONLY` works in CREATE TABLE and ALTER TABLE ADD COLUMN on main-database
tables. Generated columns and foreign keys with `ON UPDATE CASCADE`, `SET NULL`
or `SET DEFAULT` cannot be read-only. Renaming keeps the protection; dropping the
column or table removes it. To make an existing column writable, rebuild the
table in a migration. Leave a column writable when an ORM writes complete rows.

## Bind values

SQL literals are useful for a first example. Application data must use bound
parameters. TypeScript's tagged queries bind interpolated values automatically:

```ts
await db.query`INSERT INTO tasks(title, budget) VALUES(${"Ship the docs"}, ${"12.50"})`;
```

Do not put SQL quotes around interpolations. Use `db.identifier()` for dynamic
identifiers and `db.fragment` for composable SQL. Other clients accept positional
and named bindings; see the matching client guide.

## Build JSON in queries

SQL can assemble JSON documents but cannot read or edit them. BoxDB provides
SQLite's construction functions with SQLite's names and rules:

| Function | Result |
| --- | --- |
| `json_object(label, value, ...)` | Object with members in argument order; labels must be TEXT |
| `json_array(value, ...)` | Array |
| `json_group_array(value)` | Aggregate array; `[]` for no rows |
| `json_group_object(label, value)` | Aggregate object; labels convert to text, NULL labels skip the row, `{}` for no rows |
| `json(text)` | Validated, minified document that nests as JSON |
| `json_quote(value)` | One value as JSON |

```sql
SELECT json_object(
  'id', u.id,
  'profile', json(u.profile),
  'posts', (SELECT json_group_array(json_object('id', p.id, 'price', p.price))
            FROM posts AS p WHERE p.author_id = u.id)
) FROM users AS u;
```

A document from these functions nests as JSON when passed directly to another
of them, including through a scalar subquery. Stored values, CTEs and subqueries
in `FROM` lose that mark and nest as strings: wrap JSON and typed array columns
in `json(column)` to nest their documents.

Values use the typed array encoding. INTEGER, REAL and unsigned values are
numbers, and non-finite REAL values are errors. DECIMAL values are normalized
strings, such as `"12.5"`, which keeps them exact. UUID and temporal values are
canonical strings, and BYTEA is a hex string. BOOLEAN values are `0` or `1`,
because functions do not know column types; use
`json(CASE WHEN active THEN 'true' ELSE 'false' END)` for JSON booleans.
Results are TEXT, and the Rust client returns them as `Value::Text`.

Window forms of the aggregates, JSONB, `->`, `->>`, `json_extract`, `json_set`,
`json_each` and other functions that inspect or edit documents are unavailable.

## Differences to watch

- `INT`, `SMALLINT`, `BIGINT`, `FLOAT`, `DOUBLE PRECISION`, `CHARACTER VARYING`
  and `NUMERIC` declarations are unsupported. Use the explicit types above.
- Bind decimal strings; casting a REAL value to DECIMAL preserves its existing
  binary approximation. `/` and `AVG` require terminating exact results; use
  `decimal_div` with an explicit scale and rounding mode otherwise.
- Enum order is text order, not declaration order. To change enum labels, rebuild
  the table in a migration. Named enum types and SQL casts to ENUM are unsupported.
- JSON is an opaque document. SQL can [build documents](#build-json-in-queries)
  but has no JSONB, JSON operators or document queries.
- `DOUBLE[]` stores a typed array; sqlite-vec uses its own packed vectors.
- Reserve `__boxdb_` names and avoid column names ending in `?`, which marks
  nullable fields in YAML schema exports.
- Non-native logical types require main-database tables. Native scalar types
  also support TEMP and attached tables.

Each client has its own value mapping: TypeScript integer results are `bigint`;
Go can scan unsigned results into `uint64`; Rust exposes typed `Value` variants.
Read the client guide before converting values.
