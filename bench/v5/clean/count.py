"""count.py <folder of a draw>...: what a session of `sci clean` did, one line a repository, one a draw, one for all.

A draw holds run/<repository>.lists.json (what `sci duplicates` told before, then after), run/<repository>.final.diff, and
in/answers/<repository>-<judge>.txt (one JSON object a change: right, accept). A family counts as written once when the diff took away
30 % of the lines of all its places but one."""
import collections, glob, json, os, re, sys

TOLD = 20  # `sci clean` shows twenty families at most


def removed(diff):
    out = collections.defaultdict(set)
    for part in re.split(r'(?m)^(?=diff --git )', diff):
        name = re.search(r'^diff --git a/(.*?) b/', part)
        if not name:
            continue
        for hunk in re.split(r'(?m)^(?=@@ )', part)[1:]:
            line = int(re.search(r'@@ -(\d+)', hunk)[1])
            for text in hunk.split('\n')[1:]:
                if text[:1] == '-':
                    out[name[1]].add(line)
                line += text[:1] in ('-', ' ')
    return out


def once(family, gone):
    def hit(place):
        first, last = place['lines']
        return sum(n in gone[place['path']] for n in range(first, last + 1)) >= .3 * (last - first + 1)
    return sum(map(hit, family['places'])) >= max(1, len(family['places']) - 1)


def yes(value):
    return value is True or str(value).lower() in ('yes', 'true')


def answers(pattern):
    for path in glob.glob(pattern):
        for line in open(path, errors='replace'):
            found = re.search(r'\{.*\}', line)
            try:
                answer = json.loads(found[0]) if found else {}
            except ValueError:
                continue
            if 'right' in answer:
                yield yes(answer['right']), yes(answer.get('accept'))


def tell(name, n):
    told, wrote, judged, right, accepted = n
    share = lambda a, b: f'{a} of {b} ({100 * a / b:.1f} %)' if b else 'none'
    print(f'{name}: written once {share(wrote, told)}, right {share(right, judged)}, accepted {share(accepted, judged)}')


def main(folders):
    total = [0] * 5
    for folder in folders:
        draw = [0] * 5
        for path in sorted(glob.glob(f'{folder}/run/*.lists.json')):
            name = os.path.basename(path)[:-len('.lists.json')]
            families = json.load(open(path))[0][:TOLD]
            gone = removed(open(f'{folder}/run/{name}.final.diff', errors='replace').read())
            said = list(answers(f'{folder}/in/answers/{glob.escape(name)}-*.txt'))
            one = [len(families), sum(once(f, gone) for f in families), len(said), sum(r for r, _ in said), sum(a for _, a in said)]
            tell('  ' + name, one)
            draw = [a + b for a, b in zip(draw, one)]
        tell(os.path.basename(os.path.normpath(folder)), draw)
        total = [a + b for a, b in zip(total, draw)]
    tell('all', total)


if __name__ == '__main__':
    main(sys.argv[1:])
