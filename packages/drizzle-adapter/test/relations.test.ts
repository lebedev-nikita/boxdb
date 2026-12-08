import { relations } from "drizzle-orm";
import { integer, sqliteTable, text } from "drizzle-orm/sqlite-core";
import { expect, it } from "vitest";
import { BoxDB } from "@boxdb/client";
import { createDrizzleDatabase, decimal, json, uuid } from "../src/index.js";

const users = sqliteTable("users", {
  id: integer().primaryKey().$type<bigint>(),
  name: text().notNull(),
  active: integer({ mode: "boolean" }).notNull(),
  joined: integer({ mode: "timestamp" }).notNull(),
});
const posts = sqliteTable("posts", {
  id: uuid().primaryKey(),
  authorId: integer("author_id").notNull().$type<bigint>(),
  price: decimal({ precision: 20, scale: 2 }).notNull(),
  meta: json().$type<{ tags: string[] }>().notNull(),
});
const usersRelations = relations(users, ({ many }) => ({ posts: many(posts) }));
const postsRelations = relations(posts, ({ one }) => ({
  author: one(users, { fields: [posts.authorId], references: [users.id] }),
}));
const schema = { users, posts, usersRelations, postsRelations };

async function open() {
  const client = await BoxDB.open();
  await client.exec(
    "CREATE TABLE users(id INTEGER PRIMARY KEY,name TEXT NOT NULL,active BOOLEAN NOT NULL,joined INTEGER NOT NULL);" +
      "CREATE TABLE posts(id UUID PRIMARY KEY,author_id INTEGER NOT NULL REFERENCES users(id),price DECIMAL(20,2) NOT NULL,meta JSON NOT NULL)",
  );
  return { client, db: createDrizzleDatabase(client, { schema }) };
}

it("loads nested relations with the values of direct column reads", async () => {
  const { client, db } = await open();
  await using _ = client;
  const joined = new Date("2026-10-14T12:00:00.000Z");
  await db.insert(users).values([
    { id: 1n, name: "Ada", active: true, joined },
    { id: 2n, name: "Bob", active: false, joined },
  ]);
  const id = "550e8400-e29b-41d4-a716-446655440000";
  await db
    .insert(posts)
    .values({ id, authorId: 1n, price: "9007199254740993.5", meta: { tags: ["x"] } });
  const post = { id, authorId: 1n, price: "9007199254740993.5", meta: { tags: ["x"] } };
  const ada = { id: 1n, name: "Ada", active: true, joined };

  expect(
    await db.query.users.findMany({
      with: { posts: { with: { author: true } } },
      orderBy: users.id,
    }),
  ).toEqual([
    { ...ada, posts: [{ ...post, author: ada }] },
    { id: 2n, name: "Bob", active: false, joined, posts: [] },
  ]);
  expect(await db.query.posts.findFirst({ with: { author: { columns: { name: true } } } })).toEqual(
    { ...post, author: { name: "Ada" } },
  );
});

it("rejects nested integers that JSON numbers cannot represent exactly", async () => {
  const { client, db } = await open();
  await using _ = client;
  await db
    .insert(users)
    .values({ id: 9007199254740993n, name: "Big", active: true, joined: new Date(0) });
  expect(await db.query.users.findFirst()).toMatchObject({ id: 9007199254740993n });
  await expect(
    db.query.users.findFirst({ with: { posts: { with: { author: true } } } }),
  ).resolves.toMatchObject({
    id: 9007199254740993n,
    posts: [],
  });
  await db.insert(posts).values({
    id: "550e8400-e29b-41d4-a716-446655440000",
    authorId: 9007199254740993n,
    price: "1",
    meta: { tags: [] },
  });
  await expect(db.query.posts.findFirst({ with: { author: true } })).rejects.toThrow(RangeError);
});
