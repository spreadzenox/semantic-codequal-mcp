import numpy as np, scipy.sparse as sp
def matrix(ts):
    vocab = {}; row, col, val = [], [], []
    for i, t in enumerate(ts):
        for k, c in zip(t[:, 0].tolist(), t[:, 2].tolist()): row.append(i); col.append(vocab.setdefault(k, len(vocab))); val.append(c)
    return vocab, sp.csr_matrix((np.array(val, 'f4'), (row, col)), shape=(len(ts), max(len(vocab), 1)))
def lex(docs, queries, k1=1.6, b=.8):
    vocab, D = matrix(docs); n = len(docs); L = np.array([t[:, 2].sum() for t in docs], 'f4'); avg = max(L.mean(), 1); df = np.bincount(D.indices, minlength=D.shape[1])
    idf = np.log(1 + (n - df + .5) / (df + .5)).astype('f4'); nr = k1 * (1 - b + b * L / avg)
    D.data = D.data * (k1 + 1) / (D.data + np.repeat(nr, np.diff(D.indptr)))
    out = np.zeros((len(queries), n), 'f4')
    for i, q in enumerate(queries):
        m = np.array([(vocab[t], c) for t, c in zip(q[:, 0].tolist(), q[:, 2].tolist()) if t in vocab], 'f4').reshape(-1, 2)
        if not len(m): continue
        j = m[:, 0].astype(int); g = idf[j] * np.sqrt(np.minimum(m[:, 1], 3)); norm = k1 * (1 - b + b * q[:, 2].sum() / avg)
        most = (g * m[:, 1] * (k1 + 1) / (m[:, 1] + norm)).sum()
        v = np.zeros(D.shape[1], 'f4'); np.add.at(v, j, g); out[i] = np.minimum(D @ v / max(most, 1e-9), 1)
    return out.astype('f2')
