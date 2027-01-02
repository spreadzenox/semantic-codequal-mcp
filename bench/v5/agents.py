"""agents.py: public repositories written mostly by coding agents.

A repository qualifies when, of its last 100 commits that are neither merges nor made by a bot of
the forge, at least 60 % are signed by a coding agent (a trailer or the usual line), over at least
40 commits, and it has a licence. The draw is by language, over several bands of stars, in the order
of a hash of the name: nothing about the code is looked at. A third is sealed by the same hash.

  python3 agents.py search > pool.jsonl     candidates and their share of signed commits
  python3 agents.py draw pool.jsonl          corpus.json (open half) and sealed.json (kept apart)
"""
import collections, hashlib, json, os, re, subprocess, sys, time

LANGS = ['Python', 'TypeScript', 'JavaScript', 'Go', 'Rust', 'C', 'C++', 'C#', 'Ruby', 'PHP', 'Java', 'Kotlin', 'Swift']
SIGN = re.compile(r'co-authored-by:[^\n]*(claude|cursor|codex|copilot|aider|devin|opencode|gemini|jules|amp@|openhands|windsurf)|generated with[^\n]*claude|noreply@anthropic', re.I)
BOT = re.compile(r'dependabot|renovate|github-actions|release-please|semantic-release', re.I)
BANDS = ['1..9', '10..99', '100..999', '1000..200000']
h = lambda s: hashlib.sha256(('v5:' + s).encode()).hexdigest()

def gh(*a):
    for wait in (0, 20, 60, 60):
        time.sleep(wait)
        r = subprocess.run(['gh', 'api', *a], capture_output=True, text=True)
        if r.returncode == 0: return json.loads(r.stdout)
        if 'rate limit' not in (r.stderr + r.stdout).lower(): break
    sys.stderr.write(r.stderr[:200] + '\n')

def search():
    for lang in LANGS:
        for band in BANDS:
            names = {}
            for since, until in (('2026-01-15', '2026-05-01'), ('2026-05-02', '2026-10-15')):
                q = f'language:"{lang}" stars:{band} created:{since}..{until} pushed:>2026-10-15 size:300..80000 fork:false archived:false'
                for page in (1, 2):
                    d = gh('-X', 'GET', 'search/repositories', '-f', 'q=' + q, '-f', 'sort=updated', '-f', 'per_page=100', '-f', f'page={page}')
                    time.sleep(2.2)
                    for r in (d or {}).get('items', []):
                        if r.get('license') and r['license']['key'] != 'other': names[r['full_name']] = r
                    if not d or d['total_count'] <= 100: break
            todo = sorted(names, key=h)[:120]
            for i in range(0, len(todo), 15):
                part = todo[i:i + 15]
                q = 'query{' + ' '.join(
                    f'r{k}:repository(owner:"{n.split("/")[0]}",name:"{n.split("/")[1]}"){{defaultBranchRef{{target{{... on Commit{{oid history(first:100){{totalCount nodes{{message author{{name}} parents{{totalCount}}}}}}}}}}}}}}'
                    for k, n in enumerate(part)) + '}'
                d = gh('graphql', '-f', 'query=' + q)
                for k, n in enumerate(part):
                    try: t = d['data'][f'r{k}']['defaultBranchRef']['target']
                    except (TypeError, KeyError): continue
                    c = [x for x in t['history']['nodes'] if x['parents']['totalCount'] < 2 and not BOT.search((x['author'] or {}).get('name') or '')]
                    if len(c) < 40: continue
                    s = sum(bool(SIGN.search(x['message'])) for x in c) / len(c)
                    if s >= .6:
                        r = names[n]
                        print(json.dumps(dict(repo=n, lang=lang, band=band, commit=t['oid'], commits=t['history']['totalCount'], signed=round(s, 2), stars=r['stargazers_count'], kb=r['size'], license=r['license']['spdx_id'])), flush=True)
            sys.stderr.write(f'{lang} {band} {len(names)}\n')

def draw(pool, per=8, sealed_per=3):
    old = json.load(open(os.path.join(os.path.dirname(__file__), '../v4/corpus.json')))
    known = set(re.findall(r'[\w.-]+/[\w.-]+', json.dumps(old)))
    rows = {}
    for l in open(pool):
        r = json.loads(l)
        if r['repo'] not in known: rows[r['repo']] = r
    dev, sealed, owners = [], [], set()
    for lang in LANGS:
        by = collections.defaultdict(list)
        for r in sorted((r for r in rows.values() if r['lang'] == lang), key=lambda r: h(r['repo'])): by[r['band']].append(r)
        got = []
        while len(got) < per + sealed_per and any(by.values()):
            for b in BANDS:
                while by[b]:
                    r = by[b].pop(0)
                    o = r['repo'].split('/')[0]
                    if o in owners: continue
                    owners.add(o); got.append(r); break
        got = sorted(got[:per + sealed_per], key=lambda r: h('seal:' + r['repo']))
        sealed += got[:sealed_per]; dev += got[sealed_per:]
        print(lang, len(got), file=sys.stderr)
    json.dump(dev, open('corpus.json', 'w'), indent=1)
    out = os.path.abspath(os.environ.get('SEALED', 'sealed.json')); json.dump(sealed, open(out, 'w'), indent=1); os.chmod(out, 0o600)
    print(len(dev), 'open,', len(sealed), 'sealed, sha256', hashlib.sha256(open(out, 'rb').read()).hexdigest())

if __name__ == '__main__':
    search() if sys.argv[1] == 'search' else draw(sys.argv[2])
