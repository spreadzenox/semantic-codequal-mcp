"""Questions people asked and what the answers they kept point to. Public anonymous API, one request at a time."""
import gzip, json, os, time, urllib.parse, urllib.request
F = '!6VCr6trM6Do4eViZRoHmA1iYL'
SUB = {'python': 'list string dictionary datetime file', 'javascript': 'arrays string object date node.js', 'typescript': '', 'go': 'string slice', 'rust': 'string vector iterator', 'c': 'string arrays file', 'c++': 'string stl vector algorithm c++11', 'c#': 'linq string collections file datetime', 'ruby': 'arrays string hash', 'php': 'arrays string date'}
jobs = [(t, p) for p in range(1, 26) for t in SUB if p <= 20] + [(f'{t};{s}', p) for p in range(1, 4) for t, v in SUB.items() for s in v.split()]
for tag, page in jobs:
    path = f'{tag.replace("#", "sharp").replace(";", "+").replace(" ", "")}-{page}.json.gz'
    if os.path.exists(path): continue
    q = urllib.parse.urlencode(dict(order='desc', sort='votes', tagged=tag, site='stackoverflow', pagesize=100, page=page, filter=F))
    try:
        r = urllib.request.urlopen(urllib.request.Request('https://api.stackexchange.com/2.3/questions?' + q, headers={'User-Agent': 'generic-client', 'Accept-Encoding': 'gzip'}), timeout=60)
        d = json.loads(gzip.decompress(r.read()))
    except Exception as e:
        print(tag, page, e, getattr(e, 'read', lambda: b'')()[:300], flush=True); time.sleep(30); continue
    keep = []
    for x in d['items']:
        a = sorted(x.get('answers', []), key=lambda a: (-a['is_accepted'], -a['score']))
        top = a[:1] + sorted(a[1:], key=lambda a: -a['score'])[:2]
        keep.append(dict(id=x['question_id'], title=x['title'], body=x['body'], tags=x['tags'], score=x['score'], answers=[dict(ok=a['is_accepted'], score=a['score'], body=a['body']) for a in top]))
    with gzip.open(path, 'wt') as f: json.dump(keep, f)
    print(tag, page, len(keep), d['quota_remaining'], flush=True)
    if d['quota_remaining'] < 3: break
    time.sleep(1.5 + d.get('backoff', 0))
