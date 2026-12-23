"""Integration tests against the published bytes and CLI."""
import gzip
import json
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
CLI = [sys.executable, str(HERE / 'eval_proof.py')]


def run_cli(lines):
    return subprocess.run(CLI, text=True, input=lines, capture_output=True)


def complete(evaluable):
    evidence = dict(all_outputs=True, replayed=True, closed=True, local_regions=0)
    open_case = dict(evidence, closed=False, local_regions=1)
    for i in range(10000):
        yield json.dumps({'id': f'c{i:05}', 'v2': open_case, '+lift': evidence,
                          '+world': dict(evidence, replayed=False),
                          'combined': evidence if i < evaluable else open_case})
    for i in range(100000):
        yield json.dumps(dict(id=f'n{i:06}', verdict='Different'))
    for i in range(2000):
        yield json.dumps(dict(id=f'p{i:04}', verdict='Equal' if i < 500 else 'Unknown'))


class Bench(unittest.TestCase):
    def test_seal_counts_balance_and_canonical_uniqueness(self):
        result = subprocess.run(CLI + ['--verify-corpus'], text=True, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout), {
            'coverage_10k.jsonl.gz': 10000, 'negatives_100k.jsonl.gz': 100000,
            'positives.jsonl.gz': 2000, 'router_20k.jsonl.gz': 20000,
        })

    def test_one_false_proof_stops_immediately(self):
        result = run_cli('{"id":"n000000","verdict":"Equal"}\ninvalid trailing data\n')
        self.assertEqual(result.returncode, 1)
        self.assertIn('false proof n000000', result.stderr)

    def test_missing_and_duplicate(self):
        line = '{"id":"n000001","verdict":"Unknown"}\n'
        for stream in (line, line * 2):
            self.assertEqual(run_cli(stream).returncode, 1)

    def test_router_advisory_only(self):
        with gzip.open(HERE / 'router_20k.jsonl.gz') as stream:
            predictions = [dict(id=r['id'], label=r['label'], elapsed_ms=2.9)
                           for r in map(json.loads, stream)]
        for label, enable in [('Now', True), ('SkipAdvisory', False)]:
            predictions[0]['label'] = label
            result = subprocess.run(CLI + ['--router'], text=True, capture_output=True,
                                    input='\n'.join(map(json.dumps, predictions)))
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(json.loads(result.stdout)['enable'], enable)

    def test_coverage_threshold(self):
        for count, status in [(6500, 0), (6499, 1)]:
            result = run_cli('\n'.join(complete(count)))
            self.assertEqual(result.returncode, status, result.stderr)
            report = json.loads(result.stdout)
            self.assertEqual(report['denominator'], 10000)
            self.assertEqual(report['positive_recall'], .25)
            self.assertEqual(report['positive_abstention'], .75)
            coverage = report['coverage']
            self.assertEqual(coverage['combined']['evaluable'], count)
            self.assertFalse(coverage['combined']['stretch'])
            self.assertEqual(coverage['+lift']['ci95'], [1, 1])
            self.assertEqual(coverage['+world']['rate'], 0)
            self.assertEqual(coverage['v2']['rate'], 0)
            self.assertEqual(coverage['v2']['local_regions'], 10000)


if __name__ == '__main__':
    unittest.main()
