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
