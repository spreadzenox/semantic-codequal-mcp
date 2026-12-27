// Our answers against those of the TypeScript compiler, call by call.
//
//     unshare -rn node oracle_typescript.mjs TYPESCRIPT PROJECT answers.jsonl [shown]
//
// TYPESCRIPT is an unpacked `typescript` 5.9 package, PROJECT a copy of the
// repository whose node_modules holds the declarations we were given, and
// answers.jsonl what `resolve_bench --dump` wrote for it. The project is only read: its
// configuration is not followed, no script of it runs.
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { createRequire } from 'node:module'
import path from 'node:path'

const [typescript, project, answers, shown = '0'] = process.argv.slice(2)
const ts = createRequire(import.meta.url)(path.resolve(typescript, 'lib/typescript.js'))
const root = path.resolve(project)

const files = []
const walk = (dir) => {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (['node_modules', '.git', 'vendor'].includes(entry.name) || entry.isSymbolicLink()) continue
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) walk(full)
    else if (/\.[cm]?[jt]sx?$/.test(entry.name) && statSync(full).size < 2e6) files.push(full)
  }
}
walk(root)

// `@/x` and workspaces: the paths of the root configuration, nothing else.
const config = ['tsconfig.json', 'jsconfig.json'].map((f) => path.join(root, f)).find((f) => ts.sys.fileExists(f))
const own = config ? (ts.readConfigFile(config, ts.sys.readFile).config?.compilerOptions ?? {}) : {}
const program = ts.createProgram(files, {
  allowJs: true,
  checkJs: false,
  noEmit: true,
  strict: true,
  noImplicitAny: false,
  skipLibCheck: true,
  esModuleInterop: true,
  resolveJsonModule: true,
  target: ts.ScriptTarget.ESNext,
  module: ts.ModuleKind.ESNext,
  moduleResolution: ts.ModuleResolutionKind.Bundler,
  jsx: ts.JsxEmit.Preserve,
  experimentalDecorators: own.experimentalDecorators,
  maxNodeModuleJsDepth: 0,
  baseUrl: own.baseUrl && path.join(root, own.baseUrl),
  paths: own.paths,
  pathsBasePath: root,
})
const checker = program.getTypeChecker()

const ours = new Map()
for (const line of readFileSync(answers, 'utf8').split('\n')) {
  if (!line) continue
  const { path: file, span, bytes: at, callee, targets, why, observed } = JSON.parse(line)
  const one = targets.length === 1 ? targets[0] : {}
  const kind = targets.length > 1 ? 'one-of' : why ? 'unknown' : observed ? 'seen' : one.library ? 'library' : 'repo'
  const name = targets.map((t) => t.name).join(' | ')
  const key = `${file}\t${at[0]}\t${span[0]}\t${[...callee].slice(-70).join('').replace(/[\n\t\r]/g, ' ')}`
  if (!ours.has(key)) ours.set(key, [])
  ours.get(key).push({ kind, why, name, target: one.file ?? '', from: one.line, to: one.last })
}

/** Positions of the compiler count UTF-16 units, ours count bytes. */
const bytes = new Map()
const byteOf = (source, pos) => {
  if (!bytes.has(source)) {
    const at = new Uint32Array(source.text.length + 1)
    for (let i = 0, n = 0; i < source.text.length; i++) {
      const c = source.text.charCodeAt(i)
      at[i + 1] = n += c < 0x80 ? 1 : c < 0x800 ? 2 : c >= 0xd800 && c < 0xe000 ? 2 : 3
    }
    bytes.set(source, at)
  }
  return bytes.get(source)[pos]
}
const lineOf = (source, pos) => source.getLineAndCharacterOfPosition(pos).line + 1
const inside = (file) => !file.includes('/node_modules/') && !path.relative(root, file).startsWith('..')

/** What the compiler says is called. */
const target = (call) => {
  const declaration = checker.getResolvedSignature(call)?.declaration
  if (!declaration || ts.isJSDocSignature(declaration)) return { kind: 'unknown' }
  const source = declaration.getSourceFile()
  // A function type says that something can be called, not what.
  const literal = ts.isFunctionTypeNode(declaration) || ts.isConstructorTypeNode(declaration)
  let symbol = declaration.symbol
  let named = declaration
  if (literal || ts.isCallSignatureDeclaration(declaration) || ts.isConstructSignatureDeclaration(declaration)) {
    const callee = call.expression ?? call.tagName ?? call.tag
    symbol = checker.getSymbolAtLocation(callee.name ?? callee)
    if (symbol && symbol.flags & ts.SymbolFlags.Alias) symbol = checker.getAliasedSymbol(symbol)
    named = symbol?.valueDeclaration
    if (inside(source.fileName)) return { kind: 'value', text: symbol?.name }
  }
  if (!inside(source.fileName)) {
    if (named && inside(named.getSourceFile().fileName)) return { kind: 'value', text: symbol?.name }
    return { kind: 'library', name: symbol?.name ?? '' }
  }
  const places = [declaration, ...(symbol?.declarations ?? [])].map((d) => {
    const s = d.getSourceFile()
    return { file: path.relative(root, s.fileName), from: lineOf(s, d.getStart()), to: lineOf(s, d.end) }
  })
  return { kind: 'repo', name: symbol?.name ?? '', places }
}

const count = {}
const add = (what) => (count[what] = (count[what] ?? 0) + 1)
const wrong = []
const seen = new Map()
const check = (call, source, file) => {
  const callee = call.expression ?? call.tagName ?? call.tag
  const text = [...callee.getText(source)].slice(-70).join('').replace(/[\n\t\r]/g, ' ')
  const at = call.getStart(source)
  const key = `${file}\t${byteOf(source, at)}\t${lineOf(source, at)}\t${text}`
  const list = ours.get(key)
  add('calls')
  if (!list) return add('not joined')
  const n = seen.get(key) ?? 0
  seen.set(key, n + 1)
  const mine = list[Math.min(n, list.length - 1)]
  const theirs = target(call)
  const sure = mine.kind === 'repo' || mine.kind === 'library'
  const known = theirs.kind === 'repo' || theirs.kind === 'library'
  if (known) add('theirs')
  if (sure) add('ours')
  if (!known || !(sure || mine.kind === 'seen')) return add(`they ${theirs.kind}, we ${mine.kind}`)
  const last = mine.name.split('.').pop()
  // `new` of a parent, of a class without a constructor: the class is enough.
  const built = ['constructor', '__constructor', 'new()', '__new', '()', '__call'].includes(last)
  const same = theirs.kind === 'repo'
    ? theirs.places.some((p) => p.file === mine.target && p.from <= mine.to && mine.from - 1 <= p.to)
    : (mine.kind === 'library' || mine.target.startsWith('lib')) && (built || last === theirs.name || theirs.name.startsWith('__'))
  const group = sure ? 'both' : 'observed'
  add(group)
  if (same) add(`${group}, same`)
  else wrong.push({ key, theirs, mine, group })
}

for (const source of program.getSourceFiles()) {
  const file = path.relative(root, source.fileName)
  if (!inside(source.fileName)) continue
  const visit = (node) => {
    if (ts.isCallExpression(node) || ts.isNewExpression(node)) check(node, source, file)
    ts.forEachChild(node, visit)
  }
  visit(source)
}

for (const [what, n] of Object.entries(count).sort((a, b) => b[1] - a[1])) console.log(String(n).padStart(8), what)
console.log(`agreement ${((100 * (count['both, same'] ?? 0)) / (count.both ?? 1)).toFixed(2)} %`)
const step = Math.max(1, Math.floor(wrong.length / +shown))
wrong.filter((_, i) => +shown && i % step === 0).forEach((w) => console.log(w.group, w.key, '\n   they', JSON.stringify(w.theirs), '\n   we', JSON.stringify(w.mine)))
