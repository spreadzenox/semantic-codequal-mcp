//! Small projects, one trap each: the target of the last call of `main.py`.
use sci_resolve::{read, rules, Project};
use std::collections::HashSet;

fn last_call(files: &[(&str, &str)]) -> String {
    let all: HashSet<&str> = files.iter().map(|f| f.0).collect();
    let units = files
        .iter()
        .map(|(path, source)| {
            let tree = sci_langs::read(path, source).expect("an adapter");
            let module = (rules::of(tree.lang).module_of)(path, &all);
            read(&tree, source, path, &module, false)
        })
        .collect();
    let mut p = Project::new(units);
    let answers = p.resolve();
    said(&p, &answers, files)
}

fn said(p: &Project, answers: &[Vec<sci_resolve::Answer>], files: &[(&str, &str)]) -> String {
    let main = files.iter().position(|f| f.0.ends_with("main.py")).expect("main.py");
    let calls = &p.units[main].calls;
    let last = (0..calls.len()).max_by_key(|i| (calls[*i].span.1, std::cmp::Reverse(calls[*i].span.0))).expect("a call");
    p.name(&answers[main][last].target)
}

#[test]
fn targets_across_files() {
    let shapes = ("shapes.py", "class Shape:\n    def area(self): return 0\n    def twin(self): return self\nclass Square(Shape):\n    def area(self): return 1\ndef make() -> 'Square': ...\n");
    for (main, expected) in [
        ("import shapes\nshapes.make()", "shapes.make"),
        ("import shapes as s\ns.make().area()", "shapes.Square.area"),
        ("from shapes import Square\nSquare().twin().area()", "shapes.Square.area"),
        ("from shapes import *\nx = make()\nx.twin()", "shapes.Shape.twin"),
        ("import requests\nrequests.get('u')", "requests.get"),
        ("import os.path as p\np.join('a')", "os.path.join"),
        // Rebinding: the last assignment that always runs is the one that counts.
        ("from shapes import *\nx = 3\nx = Square()\nx.area()", "shapes.Square.area"),
        // Nobody says what `x` is.
        ("def f(x):\n    x.area()", "? Parameter"),
        // Said by the test, by the caller.
        ("from shapes import *\ndef f(x):\n    if isinstance(x, Shape):\n        x.area()", "shapes.Shape.area"),
        ("from shapes import *\nf(Square())\ndef f(x):\n    x.area()", "shapes.Square.area"),
        ("from shapes import *\ndef first[T](xs: list[T]) -> T: ...\nys = [Square()]\nfirst(ys).area()", "shapes.Square.area"),
        ("from shapes import *\nfor a, b in [(1, Square())]:\n    b.area()", "shapes.Square.area"),
    ] {
        assert_eq!(last_call(&[shapes, ("main.py", main)]), expected, "{main}");
    }
}

#[test]
fn enumerate_types_its_second_name() {
    let shapes = ("shapes.py", "class Shape:\n    def area(self): return 0\nclass Square(Shape):\n    def area(self): return 1\n");
    assert_eq!(
        last_call(&[shapes, ("main.py", "from shapes import *\ndef f(ys: list[Square]):\n    for i, s in enumerate(ys):\n        s.area()")]),
        "shapes.Square.area"
    );
    let found = last_call(&[shapes, ("main.py", "from shapes import *\ndef f(ys: list[int]):\n    for i, s in enumerate(ys):\n        s.area()")]);
    assert!(found.starts_with('?'), "{found}");
}

#[test]
fn packages_and_relative_imports() {
    let files = [
        ("src/app/__init__.py", "from .core import run"),
        ("src/app/core.py", "def run(): ..."),
        ("src/app/sub/__init__.py", ""),
        ("src/app/sub/main.py", "from .. import run\nrun()"),
    ];
    assert_eq!(last_call(&files), "app.core.run");
}

#[test]
fn folders_without_init_and_scripts_run_from_the_top() {
    let slug = "def slug(t): ...\n";
    let cases: [(&[(&str, &str)], &str); 12] = [
        (&[("lib/text.py", slug), ("main.py", "from lib.text import slug\nslug('A')")], "text.slug"),
        (&[("lib/text.py", slug), ("main.py", "import lib.text as t\nt.slug('A')")], "text.slug"),
        (&[("lib/text.py", slug), ("main.py", "import lib.text\nlib.text.slug('A')")], "text.slug"),
        (&[("lib/text.py", slug), ("main.py", "from lib import text\ntext.slug('A')")], "text.slug"),
        (&[("lib/text.py", slug), ("lib/main.py", "from . import text\ntext.slug('A')")], "text.slug"),
        (&[("lib/text.py", slug), ("lib/main.py", "from .text import slug\nslug('A')")], "text.slug"),
        (&[("lib/text.py", slug), ("tools/deep/main.py", "from lib.text import slug\nslug('A')")], "text.slug"),
        (&[("api/lib/text.py", slug), ("api/main.py", "from lib.text import slug\nslug('A')")], "text.slug"),
        // A package, called from above its folder.
        (&[("src/app/__init__.py", ""), ("src/app/core.py", slug), ("main.py", "from src.app.core import slug\nslug('A')")], "app.core.slug"),
        // The file next to it, not another of that name.
        (&[("a/util.py", "def slug(): ..."), ("b/util.py", "def slug(x): ..."), ("b/main.py", "from util import slug\nslug(1)")], "util.slug"),
        // A folder named after a library is not the library.
        (&[("redis/setup.py", slug), ("main.py", "import redis\nredis.connect()")], "redis.connect"),
        (&[("lib/text.py", slug), ("main.py", "from other.text import slug\nslug('A')")], "other.text.slug"),
    ];
    for (files, expected) in cases {
        assert_eq!(last_call(files), expected, "{files:?}");
    }
}

/// A little of the standard library, as typeshed writes it.
const LIBRARY: [(&str, &str); 4] = [
    ("builtins.pyi", "class object: ...\nclass type: ...\nclass str:\n    def upper(self) -> str: ...\n    def split(self) -> list[str]: ...\n    def __mod__(self, x) -> str: ...\nclass int:\n    def bit_length(self) -> int: ...\n    def __add__(self, x: int) -> int: ...\nclass bytes:\n    def hex(self) -> str: ...\nclass tuple[T]:\n    def count(self, x) -> int: ...\nclass list[T]:\n    def append(self, x: T) -> None: ...\nclass dict[K, V]:\n    def get(self, k: K) -> V: ...\n    def items(self): ...\ndef open(p) -> int: ...\n"),
    ("functools.pyi", "class partial[T]: ...\ndef wraps(f): ...\n"),
    ("typing.pyi", "class TypeVar: ...\n"),
    ("sub.pyi", "from typing import overload, Literal\n@overload\ndef run(*, text: Literal[True]) -> str: ...\n@overload\ndef run(*, text: bool = ...) -> bytes: ...\n"),
];

fn with_library(main: &str) -> String {
    let files = [("main.py", main)];
    let mut units: Vec<_> = vec![unit("main.py", main, "main", false)];
    units.extend(LIBRARY.map(|(path, text)| unit(path, text, path.trim_end_matches(".pyi"), true)));
    let mut p = Project::new(units);
    let answers = p.resolve();
    said(&p, &answers, &files)
}

fn unit(path: &str, text: &str, module: &str, library: bool) -> sci_resolve::unit::Unit {
    let tree = sci_langs::read(path, text).expect("an adapter");
    read(&tree, text, path, module, library)
}

/// Each case was a wrong answer against the traces of real test suites
/// (`bench/v4/trace_python.py`), or a call without an answer.
#[test]
fn traps() {
    for (main, expected) in [
        // A name of `typing` taken by the project.
        ("class Text:\n    def split(self): ...\n    def cut(self) -> 'Text': ...\nText().cut().split()", "main.Text.split"),
        // An annotation never names a parameter.
        ("class A:\n    def go(self): ...\ndef f(A: A): return A\ndef g(a: A, b=1):\n    a.go()", "main.A.go"),
        // Method resolution order: D, B, C, A.
        ("class A:\n    def go(self): ...\nclass B(A): ...\nclass C(A):\n    def go(self): ...\nclass D(B, C): ...\nD().go()", "main.C.go"),
        ("class A:\n    def go(self): ...\nclass B(A):\n    def go(self): ...\nclass C(B):\n    def go(self):\n        super(B, self).go()", "main.A.go"),
        // The next class after a mixin is not above it.
        ("class M:\n    def go(self):\n        super().go()\nclass A:\n    def go(self): ...\nclass B(M, A): ...", "main.A.go"),
        // Overloads: the one the arguments fit.
        ("import sub\nsub.run(text=True).upper()", "builtins.str.upper"),
        ("import sub\nsub.run().hex()", "builtins.bytes.hex"),
        // Operators are calls.
        ("('%s' % 3).upper()", "builtins.str.upper"),
        ("class V:\n    def __add__(self, o) -> 'V': ...\n    def go(self): ...\nx = V() + V()\nx.go()", "main.V.go"),
        // Assigned anywhere in the function: local everywhere in it.
        ("def go(): ...\ndef f(x):\n    go = x\n    go()", "? Parameter"),
        ("def a(): ...\ndef b(): ...\ndef f(c):\n    g = a if c else b\n    g()", "main.a | main.b"),
        // Decorators.
        ("import functools\ndef deco(f):\n    @functools.wraps(f)\n    def inner(*a): return f(*a)\n    return inner\nclass A:\n    def go(self): ...\n@deco\ndef make(): return A()\nmake().go()", "main.A.go"),
        ("class Lazy:\n    def __init__(self, f): ...\n    def go(self): ...\n@Lazy\ndef make(): ...\nmake.go()", "main.Lazy.go"),
        ("class A:\n    @property\n    def b(self): return B()\nclass B:\n    def go(self): ...\nA().b.go()", "main.B.go"),
        ("import functools\ndef go(x, y): ...\nh = functools.partial(go, 1)\nh(2)", "main.go"),
        // Closures.
        ("class A:\n    def go(self): ...\ndef outer(c):\n    def inner(): return c()\n    return inner\nouter(A)().go()", "main.A.go"),
        // Descriptors, metaclasses, `__getattr__`.
        ("class A:\n    def go(self): ...\nclass D:\n    def __get__(self, o, t) -> A: ...\nclass B:\n    d = D()\nB().d.go()", "main.A.go"),
        ("class Meta(type):\n    def go(cls): ...\nclass A(metaclass=Meta): ...\nA.go()", "main.Meta.go"),
        ("class A:\n    def go(self): ...\nclass Proxy:\n    def __getattr__(self, name): return A()\nProxy().x.go()", "main.A.go"),
        ("class A:\n    def go(self): ...\ngetattr(A(), 'go')()", "main.A.go"),
        // The class is the `self` of its metaclass.
        ("from typing import Literal, TypeVar\nS = TypeVar('S', bound='A')\nclass Meta(type):\n    @property\n    def one(cls: type[S]) -> S: ...\nclass A(metaclass=Meta): ...\nclass B(A):\n    def go(self): ...\nB.one.go()", "main.B.go"),
        ("from typing import Literal, TypeVar\nS = TypeVar('S', bound='A')\nclass Set[T]:\n    def get(self) -> T: ...\nclass Meta(type):\n    def __getattr__(cls: type[S], name: Literal['objects']) -> Set[S]: ...\nclass A(metaclass=Meta): ...\nclass B(A):\n    def go(self): ...\nB.objects.get().go()", "main.B.go"),
        ("from typing import ClassVar, Self\nclass Set[T]:\n    def get(self) -> T: ...\nclass Users[T](Set[T]): ...\nclass A:\n    objects: ClassVar[Users[Self]]\nclass B(A):\n    def go(self): ...\nB.objects.get().go()", "main.B.go"),
        ("from typing import TypeVar, Generic\nclass A:\n    def go(self): ...\nT = TypeVar('T')\nclass Q(Generic[T]):\n    def one(self) -> T: ...\nS = TypeVar('S', default=Q[T])\nclass M(Generic[T, S]):\n    def all(self) -> S: ...\ndef f(m: M[A]):\n    m.all().one().go()", "main.A.go"),
        ("class A:\n    def go(self): ...\nclass B:\n    def __getitem__(self, k) -> A: ...\nB()[1:2].go()", "main.A.go"),
        ("def a(): ...\ndef b(): ...\ndef c(): ...\ndef d(): ...\ndef e(): ...\nfor f in [a, b, c, d, e]:\n    f()", "main.a | main.b | main.c | main.d | main.e"),
        ("import importlib\nm = importlib.import_module('sub')\nm.run().hex()", "builtins.bytes.hex"),
        ("type Pair[T] = dict[T, T]\ndef f(x: Pair[str]):\n    x.get(1).upper()", "builtins.str.upper"),
        // Branches that never run.
        ("import sys\nif sys.version_info >= (3, 8):\n    def go(): ...\nelse:\n    from old import go\ngo()", "main.go"),
        ("from typing import TYPE_CHECKING\nclass A:\n    def go(self): ...\nif TYPE_CHECKING:\n    X = A\ndef f(x: 'X'):\n    x.go()", "main.A.go"),
        // `isinstance` on an attribute.
        ("class A:\n    def go(self): ...\ndef f(x):\n    if isinstance(x.y, A):\n        x.y.go()", "main.A.go"),
        ("from collections import namedtuple\nP = namedtuple('P', 'x y')\nP(1, 2).count(1)", "builtins.tuple.count"),
        ("import pytest\nclass A:\n    def go(self): ...\n@pytest.mark.parametrize('a, b', [(1, A())])\ndef test_a(a, b):\n    b.go()", "main.A.go"),
        // A recursive function returns what its other branch returns.
        ("class A:\n    def go(self): ...\ndef f(n):\n    if n: return f(n - 1)\n    return A()\nf(3).go()", "main.A.go"),
    ] {
        assert_eq!(with_library(main), expected, "{main}");
    }
}

#[test]
fn a_lambda_is_not_the_function_around_it() {
    assert_eq!(with_library("def f():\n    g = lambda x: x\n    g(1)"), "main.f.<lambda>");
}

#[test]
fn tests_do_not_speak_for_the_code() {
    let files = [
        ("app.py", "def f(x):\n    x.go()"),
        ("tests/test_app.py", "from app import f\nclass Fake:\n    def go(self): ...\nf(Fake())"),
    ];
    let units = files.iter().map(|(path, text)| unit(path, text, path.trim_end_matches(".py"), false));
    let mut p = Project::new(units.collect());
    let answers = p.resolve();
    assert_eq!(p.name(&answers[0][0].target), "? Parameter");
}

#[test]
fn installed_packages_are_read_on_demand() {
    let root = std::env::temp_dir().join(format!("sci-python-{}", std::process::id()));
    for (path, text) in [
        ("web/__init__.py", "from .client import Client\nfrom . import unused\nVERSION = 1"),
        ("web/client.py", "from web.base import Base\nclass Client(Base): ..."),
        ("web/base.py", "class Base:\n    def get(self): return self"),
        ("web/base.pyi", "class Base:\n    def get(self) -> Base: ..."),
        ("web/unused.py", ""),
    ] {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let main = "import web\nweb.Client().get().get()";
    let mut p = Project::new(vec![unit("main.py", main, "main", false)]);
    let parse = |path: &str, text: &str| sci_langs::read(path, text);
    let open = |path: &str| std::fs::read_to_string(root.join(path)).ok();
    let answers = p.resolve_with(&sci_resolve::Packages { open: &open, real: &str::to_owned, parse: &parse, classes: &|_, _| vec![] });
    std::fs::remove_dir_all(root).unwrap();
    assert_eq!(said(&p, &answers, &[("main.py", main)]), "web.base.Base.get");
    assert_eq!(p.units.len(), 1 + 3, "`web.unused` serves nobody");
}

#[test]
fn definitions_that_need_themselves_end() {
    for main in ["def f(): return f()\nf().x()", "class A(A): ...\nA().x()", "x = x.y\nx.z()", "from main import a\na()"] {
        last_call(&[("main.py", main)]);
    }
}

#[test]
fn modules_that_take_everything_of_each_other_end() {
    let source = |i: usize| (0..10).filter(|j| *j != i).map(|j| format!("from m{j} import *\n")).collect::<String>() + &format!("def f{i}(): pass\n");
    let files: Vec<(String, String)> = (0..10).map(|i| (format!("m{i}.py"), source(i))).collect();
    let mut files: Vec<(&str, &str)> = files.iter().map(|(p, s)| (&**p, &**s)).collect();
    files.push(("main.py", "from m1 import *\ng()\nf9()"));
    assert_eq!(last_call(&files), "m9.f9");
}
