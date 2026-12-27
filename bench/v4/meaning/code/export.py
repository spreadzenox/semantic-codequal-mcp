"""A trained model as the folder pack_meaning.py reads, without torch: export.py <x.pt> <tokenizer.json> <out dir>"""
import sys, os, shutil, zipfile, pickle, numpy as np
from safetensors.numpy import save_file
pt, tok, out = sys.argv[1:]; os.makedirs(out, exist_ok=True); z = zipfile.ZipFile(pt); top = z.namelist()[0].split("/")[0]
class U(pickle.Unpickler):
    def find_class(s, m, n):
        if n == "_rebuild_tensor_v2": return lambda st, off, size, stride, *r: np.lib.stride_tricks.as_strided(st[off:], size, [x * st.itemsize for x in stride]).copy()
        if n == "OrderedDict": import collections; return collections.OrderedDict
        if n.endswith("Storage"): return n
        raise ValueError((m, n))
    def persistent_load(s, p): assert p[1] == "FloatStorage", p; return np.frombuffer(z.read(f"{top}/data/{p[2]}"), "<f4")
s = U(z.open(f"{top}/data.pkl")).load()
print({k: tuple(v.shape) for k, v in s.items()}, "w", s["w"].tolist(), "alpha", s["alpha"].tolist())
save_file({("embeddings" if k == "e" else "parts" if k == "alpha" else k): v for k, v in s.items()}, f"{out}/model.safetensors"); shutil.copy(tok, f"{out}/tokenizer.json")
