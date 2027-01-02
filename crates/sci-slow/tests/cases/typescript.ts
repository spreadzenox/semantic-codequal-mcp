interface User { id: string; name: string }
interface Order { userId: string; total: number }

export function yesJoin(orders: Order[], users: User[]) {
  const out = [];
  for (const order of orders) {
    const user = users.find((u) => u.id === order.userId);
    out.push({ order, user });
  }
  return out;
}

export function yesIncludes(users: User[], blockedIds: string[]) {
  return users.filter((u) => !blockedIds.includes(u.id));
}

export function yesSpread(users: User[]) {
  return users.reduce((acc, user) => ({ ...acc, [user.id]: user.name }), {});
}

export function yesSpreadLoop(rows: number[]) {
  let out: number[] = [];
  for (const row of rows) {
    out = [...out, row * 2];
  }
  return out;
}

export function yesGroup(users: User[], orders: Order[]) {
  return users.map((user) => orders.filter((o) => o.userId === user.id));
}

// Three states, written here.
export function noConstant(users: User[]) {
  return users.filter((u) => !['a', 'b', 'c'].includes(u.id));
}

// A text, not a list.
export function noText(users: User[], query: string) {
  return users.filter((u) => query.includes(u.id));
}

// The search is not in a loop.
export function noLoop(users: User[], id: string) {
  return users.find((u) => u.id === id);
}

// Each copy is shown to somebody.
export function noShown(rows: number[], show: (r: number[]) => void) {
  let out: number[] = [];
  for (const row of rows) {
    out = [...out, row];
    show(out);
  }
  return out;
}

// The keys of an object with known fields.
export function noFields(columns: string[], hiddenColumns: string[]) {
  return columns.filter((c) => !hiddenColumns.includes(c));
}

function fewWinners(scores: number[]): number[] {
  const winners = scores;
  return winners.length > 2 ? [] : winners;
}

function cutWinners(scores: number[]): number[] {
  if (scores.length > 2) return [];
  return scores;
}

function threeWinners(): number[] {
  return [1, 2, 3];
}

function twentyWinners(): number[] {
  return [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19];
}

function allWinners(scores: number[]): number[] {
  return scores;
}

// The winners are few by construction: a set is not worth a line.
export function noFewWinners(users: User[], scores: number[]) {
  const top = fewWinners(scores);
  return users.map((_u, i) => top.includes(i));
}

export function noCutWinners(users: User[], scores: number[]) {
  const top = cutWinners(scores);
  return users.map((_u, i) => top.includes(i));
}

export function noThreeWinners(users: User[]) {
  const top = threeWinners();
  return users.map((_u, i) => top.includes(i));
}

export function noSlicedWinners(users: User[], scores: number[]) {
  const top = scores.slice(0, 3);
  return users.map((_u, i) => top.includes(i));
}

export function yesAllWinners(users: User[], scores: number[]) {
  const top = [...allWinners(scores)];
  return users.map((_u, i) => top.includes(i));
}

export function yesTwentyWinners(users: User[]) {
  const top = [...twentyWinners()];
  return users.map((_u, i) => top.includes(i));
}

export function yesUnslicedWinners(users: User[], scores: number[]) {
  const top = scores.slice(2);
  return users.map((_u, i) => top.includes(i));
}

function yesFormat(value: number) {
  return new Intl.NumberFormat("en-US").format(value);
}

export function formatRows(rows: number[]) {
  return rows.map((row) => yesFormat(row));
}

export async function yesPrisma(posts: Post[]) {
  const out = [];
  for (const post of posts) {
    const author = await prisma.user.findUnique({ where: { id: post.authorId } });
    out.push(author);
  }
  return out;
}

export async function yesWait(urls: string[]) {
  for (const url of urls) {
    await fetch(url, { method: "POST" });
  }
}

// Cloudflare D1: prepared, bound and asked in one line.
export async function yesPreparedFirst(env: Env, ids: string[]) {
  const out = [];
  for (const id of ids) {
    out.push(await env.DB.prepare(`SELECT name FROM users WHERE id = ?`).bind(id).first<{ name: string }>());
  }
  return out;
}

// Each request needs the answer of the one before.
export async function noWait(urls: string[]) {
  let token = "";
  for (const url of urls) {
    const answer = await fetch(url + token);
    token = await answer.text();
  }
  return token;
}

// The rows come from a file.
export function job(text: string) {
  const data = JSON.parse(text);
  yesJoin(data, data);
  yesIncludes(data, data);
  yesSpread(data);
  yesSpreadLoop(data);
  yesGroup(data, data);
  noConstant(data);
  noText(data, text);
  noLoop(data, text);
  noShown(data, console.log);
  formatRows(data);
}
