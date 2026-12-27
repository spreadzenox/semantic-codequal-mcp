import re, numpy as np
from tokenizers import Tokenizer
A = re.compile(r'([a-z0-9])([A-Z])'); B = re.compile(r'([A-Z]+)([A-Z][a-z])')
def camel(t): return B.sub(r'\1 \2', A.sub(r'\1 \2', t)).replace('_', ' ')
class Tok:
    def __init__(s, path='/v/blink/tokenizer.json', pre=camel):
        s.t = Tokenizer.from_file(path); s.t.no_truncation(); s.t.no_padding(); s.unk = s.t.token_to_id('[UNK]'); s.pre = pre; s.n = s.t.get_vocab_size()
    def __call__(s, texts, most=4000):
        """flat ids, offsets"""
        flat, off = [], [0]
        for a in range(0, len(texts), 5000):
            for e in s.t.encode_batch([s.pre(t[:most]) for t in texts[a:a + 5000]], add_special_tokens=False):
                i = np.array(e.ids, 'i4'); i = i[i != s.unk]; flat.append(i); off.append(off[-1] + len(i))
        return np.concatenate(flat) if flat else np.zeros(0, 'i4'), np.array(off, 'i8')
