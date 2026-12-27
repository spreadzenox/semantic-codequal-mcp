#!/usr/bin/env python3
"""The declarations of JavaScript, the browser, Node and common packages.

    typescript.py <out dir> [directory with the archives]

Reads published npm archives and writes them reduced: the first line of each
documentation comment is kept. Layout: `lib/` is global everywhere, `node/X.d.ts`
is the module `X` of Node, `npm/P/` is the package `P`.

    typescript     Apache-2.0  Microsoft
    @types/*       MIT         DefinitelyTyped
"""
import hashlib
import io
import json
import re
import sys
import tarfile
import urllib.request
from pathlib import Path

REGISTRY = "https://registry.npmjs.org"
PACKAGES = [
    # name, version, licence, sha256 of the archive
    ("typescript", "5.9.3", "Apache-2.0", "10e108c9cf7d5f2879053dff18515fb405abf2ccef63eaaf017d9c571687a1d3"),
    ("@types/node", "26.6.12", "MIT", "6f95258fb2191ed1bd8b5c4e5408e90493e21d33458e14223328612bb2dd7cc2"),
    # Test libraries: half of the calls of a test file, and their names are global.
    ("@types/jest", "30.0.0", "MIT", "09a03abb94c276684a5609ff2226066633f46894c2e1500fd5ac8195e99ec53a"),
    ("@types/mocha", "10.0.10", "MIT", "d68e73035d26211722e9259b06eba260859c8349cee8175cc1543b2232488a1a"),
    ("@types/chai", "5.2.3", "MIT", "5f0c52e34238e17d2d9a2d6e9b85530765afae645f265e0e14263ebeecdd7f94"),
    ("@types/deep-eql", "4.0.2", "MIT", "b63d185ff2cd2223bd6962b12b10342df4c5a4c25fd20017d2d9f335c35f3607"),
    ("@types/sinon", "22.0.2", "MIT", "3e8f2081289d9d712e02cdbdf0b2e8ae3b682e70b47f8ce2d7eae8eb286c12e7"),
    ("@types/supertest", "7.2.1", "MIT", "7b4b0997b7410ac767d20d81373bbeaed48a5637a085b85311593ebcc5d58b0f"),
    ("@types/superagent", "8.1.11", "MIT", "2e36bb1125e5b237d0d344f0a53a00a42cab0592d8c184b17cdfeabd270b669a"),
    ("vitest", "5.1.2", "MIT", "21246a7d0ab49662b155a18908f844fd7e69c88c010a839c2b777737e479123c"),
    ("expect-type", "1.4.0", "Apache-2.0", "c44b3fea7bcae8a4ce328b457da171e8debf553cbeb6a049817975b8e050e3a1"),
    ("@types/react", "19.3.4", "MIT", "861a18d5dfde39cfa5b0c8bc184b856f17f328a51845d614e3ce784a8bedbd0a"),
    # What the most used packages say of themselves.
    ("zod", "4.6.7", "MIT", "84efd155bed93270286e793fc951be270b536cbd5b0eeb111f0fa3967201d698"),
    ("@types/react-dom", "19.3.0", "MIT", "0782e1cd4af4a6a030843235a48e55dc690c36f9428b0b672dc53350806dcf21"),
    ("@types/express", "5.0.6", "MIT", "c88bbca1dc366bb28fc6da3af746c14529c303f7eb13330705f92cb190c0e8bc"),
    ("@types/express-serve-static-core", "5.1.5", "MIT", "88a4a2dbe9f617048f3a50ebc32a26125e6f9c6170f3900b699f435e13da9a33"),
    ("@types/serve-static", "2.2.0", "MIT", "5bda46e7ff5ed20273da6d640219a18fe05e426c38dd7fb2716a37c463e87f23"),
    ("@types/body-parser", "2.2.0", "MIT", "689567e54f2c09c2b3128c25a726b7e23c3fe54d94aa178a296ddf6ea1c68d20"),
    ("@types/connect", "3.4.38", "MIT", "87b4950375c16d097bc4609fde1d3b5a891227f06675be8221251e63b6ce2b08"),
    ("@types/qs", "6.15.1", "MIT", "eaa6226f03b9046e4825f2627be3bd857e91dce9f105d953f94c5795322f1e4c"),
    ("@types/send", "1.2.1", "MIT", "71e1a0370bc9e996ad13cee06506bad037818f5618e5377bd9912df8d97ab26e"),
    ("@types/range-parser", "1.2.7", "MIT", "c2fc511ff7741008fed196c91d9b95254dcd27c12eedf4c29c160f90118b72fb"),
    ("@types/http-errors", "2.0.5", "MIT", "b50ad978126972cee037841ca7f5147af3bb6e74105f6a14d8c7e0af34dbd740"),
    ("@types/lodash", "4.17.28", "MIT", "e508d38dd9a64bc02c50dd2f5a9c3029ec43bc55f220307ddf95be38af9d3475"),
    ("@types/lodash-es", "4.17.12", "MIT", "40866e90d4accef642c87704e8eae99724fe7cd7454f4d38f1757e793ee8462a"),
    ("axios", "1.23.0", "MIT", "0ef8a27e646936f4acf1fec79461543b81dd879699b18ec89c2cd1c0f26a0bfd"),
    ("rxjs", "7.8.2", "Apache-2.0", "2312f8ffd9726ffd7bd53ea12c5f13663d09a3dc3326f448c70b88f5ef6fac82"),
    ("commander", "15.1.0", "MIT", "308f16a324f6d0c889c1a388858868d84e1b4eb4e2bf856caa001f01c1c55bdf"),
    ("chalk", "6.0.1", "MIT", "22a5b05d62a304c950f24dedb466ea07fb4b458e58bb37b2fe2c69ed2c9ba6c3"),
    ("@testing-library/react", "16.3.3", "MIT", "a34993ab7ff75ff4492655a71b14a8a0d4634148a0e2f128a82cb34fc1308a4e"),
    ("@testing-library/dom", "10.4.2", "MIT", "6a45d85a68c45ab36768f4b58875081903f47daf1313b4d7433c380f706d9c54"),
    ("@testing-library/jest-dom", "8.0.0", "MIT", "b536cd3c8948801438a7f741b6c0f7e3f99969a9e17e30758d7f022177912cdb"),
    ("@testing-library/user-event", "14.6.15", "MIT", "176e7c7aafee0510a16ddf079ba07a9a7beb44dc77f1a9165efa852ca0807bd1"),
    ("@types/aria-query", "5.0.4", "MIT", "d454704bef5203e528f79d2f231b08baf415b151cbdb1ed70fb07a29b14ba6c8"),
    ("@types/jquery", "4.0.1", "MIT", "7e19933c94489d38974e9899e38aaa96f6f8c1b93fc55a6dae1a822b983289fd"),
    ("@types/sizzle", "2.3.10", "MIT", "303d725e7ec881e49547bc95e3460f901e2d5133c2c3ba3f1a1baccd1b1f4cf6"),
    ("@types/yargs", "17.0.35", "MIT", "8ca571949467db8741f33f9c8658cc1ede25f1b036b25f7841aa3bd21dd87910"),
    ("@types/yargs-parser", "21.0.3", "MIT", "db762df1f459d7a9401ace02649c22d9edb52614d48d73ed3173fb1d8b4f5bc0"),
    ("@types/fs-extra", "11.0.4", "MIT", "041020fee9eff18022e20c1e17a7375901dedffe0e5a5b4a03e45216bbdde9a3"),
    ("@types/jsonfile", "6.1.4", "MIT", "47330a918f60bf6771bbbd8961a57c2a43203866c909973a9fe00581c8fc529a"),
    ("@types/semver", "7.8.0", "MIT", "0f63d46ba01bcfd915a9df03502107bc97b09864dafea2c618742b4e8e6987e8"),
    ("@types/ws", "8.18.2", "MIT", "9d774304de5397f58da47b31f68b69cf0ff84ef7b1087cf4fea27729f8db83fe"),
    ("uuid", "14.0.3", "MIT", "4750af69abb91dae4c49e4c71c96fd6a3bd0613900f18429b955ad6fb8099977"),
    ("@types/debug", "4.1.13", "MIT", "19bb8d72e15e4fd407fb1d416aba3c42dde61fc9d50cdfdd313b85d351e56388"),
    ("@types/js-yaml", "4.0.9", "MIT", "8c9a234188f42e35d0a4f9256c8ff2972b3215558c05b42fe96b8ac85d6094fd"),
    ("@types/minimist", "1.2.5", "MIT", "f9645cc8d2c0770e49d4aad09968f21f697ed0b8d525304826d24f44860fb441"),
    ("@types/estree", "1.0.11", "MIT", "7a36d18f2a13dec9bf6b2f51ddfdefc9f7e11478a9d651f08149277f74b76850"),
    ("@types/json-schema", "7.0.15", "MIT", "12dcb1dcff7099bff0663fc220551ba53fcf23c136a22375e323bb6626d95724"),
    ("vue", "3.5.48", "MIT", "2c712a9044916d182c210200db6d548ba487c602f6ebb186ef8bc2111aaf85a0"),
    ("@vue/runtime-core", "3.5.48", "MIT", "957b01722aa29941b2259a4940a608671204c2bcd52bd195f209a858934e0ba0"),
    ("@vue/runtime-dom", "3.5.48", "MIT", "a6b3d274cc607c2cf2826d9b00e8b31521abe6b1cd9c0465146f55517114178e"),
    ("@vue/reactivity", "3.5.48", "MIT", "cf28945ba19cc05439394e58d1587945cf5a8be0ad72fcc3d297a2fa2bb7e026"),
    ("@vue/shared", "3.5.48", "MIT", "5d4d85aa98d64d23c7336380959f06896b7ba1878cd1212deda38c251f206a80"),
    ("lit", "3.3.3", "BSD-3-Clause", "92f8d5bcd63e2d5efc41afd0a3d58a0a0f554ef826af9c8e368887c71949fd4d"),
    ("lit-element", "4.2.2", "BSD-3-Clause", "436004379d2f0ce912435c9cbcf9cabb28a3cfd9fb6823c7a7c6d686124b162e"),
    ("lit-html", "3.3.3", "BSD-3-Clause", "ae004138a6327c362fee8e48db2a8ee9619a6ca3014c802857395e6ac447a0eb"),
    ("@lit/reactive-element", "2.1.2", "BSD-3-Clause", "1fdaf29e5284fc7ffeab352c51edb3c017d73c4e98f0cd3dc53fb8dd555775e5"),
    ("redux", "5.0.1", "MIT", "adacd4f8a377e638a3feb568e45e8b8ff22c926516941db25b1acfc34d94398b"),
    ("@reduxjs/toolkit", "2.17.0", "MIT", "d074d076a95579804c5f653b457527b4aff6c404d2f5678f80b35286783e8730"),
    ("react-redux", "9.3.3", "MIT", "18d95186fb686bc6d30ee23a66b84a04c50dafb94f21d00ee9717cc09f959cb1"),
    ("react-router", "8.5.5", "MIT", "594d2ce4d6846c1b385b8309d01430778c412bf22cd782f836b9bc44d471522d"),
    ("react-router-dom", "7.18.8", "MIT", "dfaa8e398b480d2eefb22fa3acd63419416a5315ab160f4bf4a623284060c3cd"),
    ("i18next", "27.2.17", "MIT", "2425d52b4cec3815c1948283bd60f6b68bbf82ddf336311d06f61eb301c69444"),
    ("react-i18next", "18.0.5", "MIT", "904b9ef75438ae5a2db304e99f13f450ca8d9ccc36006c6325b4f72b9c88ffaa"),
    ("date-fns", "4.4.0", "MIT", "eb106d1e9276213d6144b221c103e4abb7d92186734f7505f5a3860427b41a06"),
    ("dayjs", "1.11.23", "MIT", "7da0ff55ddb6d4050b91ea0a11a8e9d92c048305155039387373f20be080e594"),
    ("ajv", "8.20.0", "MIT", "b2f0b3a893bbb8cc5efb6814f08b1499e19e31d5dd73683f5893382f48f6e7b3"),
    ("graphql", "17.1.0", "MIT", "ed185cae085a091b223b58c46d701e320c150cf79fc8aa413b130d6ed8668724"),
    ("prettier", "3.10.3", "MIT", "ffa3b7561988ecf005bf73684c2a04364470f11c8c12834224bc8915d797467c"),
    ("vite", "8.4.6", "MIT", "992480effc589ab2426e9826ca054eba13f23baa95fd41d49c833ba204c7187f"),
    ("rollup", "5.2.1", "MIT", "a57002ab036ef526ffd5871240d1abbb95e790d9c6ffca07ad174b55e4dd1158"),
    ("esbuild", "0.28.2", "MIT", "e045f94c235c7adc50e77ba2a579c7bec41b496b6b47c3a7845f7c1e19959a88"),
    ("playwright", "1.66.1", "Apache-2.0", "572dae9215ae554dcb8356ca57ca636766ca7968bf0acee666156c06dc2af1c2"),
    ("playwright-core", "1.66.1", "Apache-2.0", "278b23535e0c0047aba3e773dc6733320afcc029d045664ee56b6e0d272ec743"),
    ("@playwright/test", "1.66.1", "Apache-2.0", "73f5df3a085b9d23ec84a2aa659b7c103fbb0eb63c1f9d5bc994a3e27f48f726"),
    ("fastify", "5.12.10", "MIT", "ad908fe57e74704e46390f789e23a6f1526043cad76103b8afbcadd4d0df1131"),
    ("hono", "5.0.5", "MIT", "4e553465bdc191cf4b42650dd6266207aedff55651704d7a47dbdf2bd03d678c"),
    ("@types/koa", "3.0.6", "MIT", "cd99f837f4addbda8f3585a610e81d6c891cc31774ae407f9e6290780891ade1"),
    ("@grpc/grpc-js", "1.14.7", "Apache-2.0", "52492ad11afb972e428dc0ff5ae7b2a2dfa2119cf3cf0044f40916774631d649"),
    ("@grpc/proto-loader", "0.8.1", "Apache-2.0", "c2705546b20de630bf0d81545012ca4602302eef070f3c655bdf0bc55bab24f7"),
    ("winston", "3.19.0", "MIT", "4183f422c69153b58b8595d3ec06c523087ca1a978006e1a6db63e199c18748e"),
    ("pino", "10.4.0", "MIT", "f745d3dee0bddd39f11226335ee6dbbe3d49cc037168f2b31a8cdbe78f0e6216"),
    ("csstype", "3.2.4", "MIT", "398d2fefbbc0ccab66ae4d66b0398cc936f8c4647c06b7e6d423f0d2570e45fc"),
    ("@types/prop-types", "15.7.15", "MIT", "6a917895a313fc1d3c161c28fe39970c10bf2344cbb62e6eb7e9105c7ef43f62"),
    ("@types/cors", "2.8.19", "MIT", "dcd20000af612e7720b0fa7d5a91098d82bc1efbf9b9db83ab82fbe8a3ff0384"),
    ("@types/jsonwebtoken", "9.0.10", "MIT", "ba70d14832394c094607e2cbb98d126cf51352e3d810caf1e52e7bcc15177aae"),
    ("@types/bcrypt", "6.0.0", "MIT", "b12998f9e4fe9967ba3e9cb03ad7fb2420ef8de7f3dc88c7f1bcfcb2db14ce77"),
    ("@types/cookie-parser", "1.4.10", "MIT", "275bbb3fb5191cef112d1f0d2cce79bf51bfbdfd596fafc053849a83bb306524"),
    ("@types/morgan", "1.9.10", "MIT", "1887953565972ba24af85c2d3d78f46522b1bb71bee0bf6cc829b77e8eff541d"),
    ("@types/multer", "2.3.0", "MIT", "b754584a85b8e2a84b04f43a77bb46131174cdbf2aacc97e60e3e047b9dd5233"),
    ("@types/pg", "8.23.1", "MIT", "f8e5fab1d222a3475d6c481ae85446d165b28f24f2ce05b170e7edc880b34ddc"),
    ("pg-types", "4.1.1", "MIT", "660b1d7e121aab83093f275ed4ecb9dd9023a4c6489dee11d4e89932e2efa476"),
    ("pg-protocol", "1.16.1", "MIT", "e1315b9dc839a029109e3a521c1dd1d9c7265722fdbc50d27ff5f7274f70732f"),
    ("@types/d3-selection", "3.0.14", "MIT", "038a9d5abf5037cb3eb20374bd7ce649151898dff1b000b4596db4e6a5feba4e"),
    ("@types/d3-scale", "4.0.9", "MIT", "0b14f6c961064f7890e02991393f88bf35b804737f844da73083535dd0c5c13c"),
    ("solid-js", "2.0.6", "MIT", "15c30816bfbadb19cceef0ea400aa289dd812e65ef33481d48d0c3844412d82f"),
    ("svelte", "5.63.0", "MIT", "c9a56d5b41bd831d2977de8d704f75277f922e6a6f0c326bfa816a6c685116ad"),
    ("eventemitter3", "5.0.4", "MIT", "21d4a36175672b9e6640c39a68613af73f9a4c47a4a4da39993e8cd085564eb6"),
    ("nanoid", "6.0.2", "MIT", "91f1fbef0fc30de371dbf9dfe668942b317503477d267920c5a9ea9b994be569"),
    ("clsx", "2.1.1", "MIT", "6320104b491ca645120e8f99589ce663ff1fb337ba80066719a011bd95320303"),
    ("yaml", "2.9.1", "ISC", "4ef6c54cf559b8a207b7b518378230805a1c84af239b14960e8c67c7d59de5d3"),
    ("execa", "10.2.1", "MIT", "cc15a55389ab167c418e6f1249addfb55b20693f6c318161a752e04d474c02aa"),
    ("globby", "17.0.0", "MIT", "182659c1dc6e0f446fe3dd41fc6eed11509bcd38b631bcd32c4363dfa656146f"),
    ("ora", "10.0.0", "MIT", "515e665ee74b8ef571618842f757b605eaa54aff072dbbc3956a3157fac1d7bb"),
    ("inquirer", "16.0.3", "MIT", "0f46facc95e4d66c87f8827ca1cd246ef65889ab99d013f1500e5ef213b92f4f"),
    ("mongodb", "8.0.0", "Apache-2.0", "e46da0ad31573936c459ab17aa2c979f82fcd9b7d0339ea3716561ea2d6e0b46"),
    ("@tanstack/react-query", "5.108.10", "MIT", "6ea1784f4935376e6056e453f2f18d3ce9d79bdd4e0210c11af3c38593ae1edf"),
    ("@tanstack/query-core", "5.108.10", "MIT", "2e2d0dcea933d0bfc147ab4a604b9cbb371a34491b9d95df45f0223666d17bc4"),
    ("zustand", "5.1.1", "MIT", "92b336997de172af1365d6ddeb1b5fe8c0e553e5a3b27e06816ba7f3032aa9ea"),
    ("immer", "11.2.26", "MIT", "aac4b9c77a92fa6339e27f9b05852cec193384ff450d49b73aa510b511b4c4ec"),
    ("class-variance-authority", "0.7.1", "Apache-2.0", "a8bcf3309162b18c914f4f2440d0a5b176e3735e0787108b3be2d4ae7f470611"),
    ("tailwind-merge", "3.7.3", "MIT", "c57a257c8b3e583e33cd72447c3b09188614fa3a72be245d4ddc3a9e6dcd7313"),
    ("joi", "18.3.2", "BSD-3-Clause", "32e56f6aa607770c0f34cbe209e197b887c7815f9d31e8a03944f3cd54cc19b7"),
    ("yup", "1.7.1", "MIT", "296196395b10ac29d5a4173171bf1c6a42a99541f0a363fc3a82e9cfed2252fa"),
]
# Written here: two adapters that make names of other packages global.
OWN = {
    "npm/karma-chai/index.d.ts": """declare const expect: typeof import("chai").expect;
declare const assert: typeof import("chai").assert;
declare const should: ReturnType<typeof import("chai").should>;
""",
}
# The insides of the runner.
UNUSED = re.compile(r"dist/(?!index|chunks/).*|dist/chunks/plugin.*|(browser|node|config|worker|runtime)/.*")
# Another host (workers, Windows scripts), or a list of references.
SKIPPED = re.compile(r"lib\.(webworker|scripthost).*|lib\.d\.ts|lib\.es(6|\d{4})\.d\.ts|.*\.full\.d\.ts|lib\.esnext\.d\.ts")


def files(name, version, digest, cache):
    base = name.rsplit("/", 1)[-1]
    archive = f"{base}-{version}.tgz"
    local = cache and next(cache.glob(f"*{archive}"), None)
    if local:
        data = local.read_bytes()
    else:
        url = f"{REGISTRY}/{name}/-/{archive}"
        request = urllib.request.Request(url, headers={"User-Agent": "declarations/1"})
        data = urllib.request.urlopen(request, timeout=60).read()
    found = hashlib.sha256(data).hexdigest()
    if digest and found != digest:
        sys.exit(f"{archive}: unexpected content {found}")
    with tarfile.open(fileobj=io.BytesIO(data)) as tar:
        for member in tar:
            if member.isfile() and re.search(r"\.d\.[cm]?ts$|LICENSE|^[^/]+/package\.json$", member.name):
                yield member.name.split("/", 1)[1], tar.extractfile(member).read().decode()


TOKEN = re.compile(r"/\*.*?\*/|//[^\n]*|\"(?:\\.|[^\"\\\n])*\"|'(?:\\.|[^'\\\n])*'|`(?:\\.|[^`\\])*`", re.S)


def reduce(text):
    def one(match):
        found = match[0]
        if found.startswith("//"):
            return ""
        if not found.startswith("/*"):
            return found
        if not found.startswith("/**"):
            return ""
        lines = (line.strip().lstrip("*").strip() for line in found[3:-2].split("\n"))
        first = next((line for line in lines if line and not line.startswith("@")), "")
        return f"/** {first} */" if first else ""

    text = TOKEN.sub(one, text)
    return re.sub(r"[ \t]+\n|\n\s*\n+", "\n", text).lstrip()


def blocks(text):
    """`(module, content)` of each `declare module "x" { … }`, and the rest as `None`."""
    out, at = [], 0
    for head in re.finditer(r"^declare module [\"']([^\"']+)[\"'] \{", text, re.M):
        if head.start() < at:
            continue
        out.append((None, text[at : head.start()]))
        depth, end = 1, head.end()
        skip = {m.start(): m.end() for m in TOKEN.finditer(text, end)}
        while depth:
            if end in skip:
                end = skip[end]
                continue
            depth += {"{": 1, "}": -1}.get(text[end], 0)
            end += 1
        out.append((head[1], text[head.end() : end - 1]))
        at = end
    out.append((None, text[at:]))
    return out


def main():
    out = Path(sys.argv[1])
    cache = Path(sys.argv[2]) if len(sys.argv) > 2 else None
    texts, sources = {}, ""
    for name, version, licence, digest in PACKAGES:
        for path, text in files(name, version, digest, cache):
            if path.startswith("LICENSE"):
                texts[f"LICENSE-{name.replace('/', '-')}"] = [text]
            elif name == "typescript":
                base = path.removeprefix("lib/")
                if base.startswith("lib.") and not SKIPPED.fullmatch(base):
                    texts[f"lib/{base}"] = [reduce(text)]
            elif name == "@types/node":
                if path.startswith("ts5") or path == "index.d.ts":
                    continue
                for module, body in blocks(reduce(text)):
                    if module is None:
                        if body.strip():
                            texts.setdefault(f"node/globals/{path}", []).append(body)
                    else:
                        plain = module.removeprefix("node:")
                        if re.fullmatch(rf"""\s*(import \w+ = require\("(node:)?{plain}"\);\s*export = \w+;|export \* from "(node:)?{plain}";)\s*""", body):
                            continue  # another name of the same module
                        module = plain
                        body = re.sub(r"^    global \{", "    declare global {", body, flags=re.M)
                        texts.setdefault(f"node/{module}.d.ts", []).append(body)
            else:
                home = f"npm/{name.removeprefix('@types/')}"
                if path == "package.json":
                    kept = ("name", "version", "types", "typings", "main", "exports")
                    texts[f"{home}/{path}"] = [json.dumps({k: v for k, v in json.loads(text).items() if k in kept})]
                elif path.endswith(".d.ts") and not (name == "vitest" and UNUSED.fullmatch(path)) and not re.match(r"ts\d", path):
                    texts[f"{home}/{path}"] = [reduce(text)]
        sources += f"{name}\t{version}\t{licence}\t{REGISTRY}/{name}/-/{name.rsplit('/', 1)[-1]}-{version}.tgz\n"
    texts.update({path: [text] for path, text in OWN.items()})
    texts["SOURCES.tsv"] = [sources]
    for path, parts in texts.items():
        file = out / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text("\n".join(parts))
    print(f"{len(texts)} files, {sum(len(p) for t in texts.values() for p in t) >> 10} KiB")


main()
