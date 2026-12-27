//! Small PHP projects, one trap each: the target of the last call of `main.php`.
use sci_resolve::{read, rules, Project};
use std::collections::HashSet;

/// A hand-made corner of the standard library.
const LIB: &str = "<?php
interface Traversable {}
/** @template K @template V @extends Traversable<K, V> */
interface Iterator extends Traversable {}
class Exception { function getMessage(): string {} }
final class Closure {}
function strlen(string $s): int {}
/**
 * @template T
 * @template U
 * @param (callable(T): U)|null $f
 * @param array<T> $xs
 * @return array<U>
 */
function array_map(?callable $f, array $xs): array {}
interface UnitEnum { static function cases(): array; }
";

const SHAPES: &str = "<?php
namespace App\\Shapes;
interface HasArea { function area(): int; }
abstract class Shape implements HasArea {
    /** @return static */
    function twin() { return $this; }
    static function make(): static { return new static; }
    function type() { return ''; }
}
class Square extends Shape {
    const SIDES = 4;
    function area(): int { return 1; }
    function split() { return [new Square, new Circle]; }
}
final class Circle extends Shape {
    function area(): int { return 3; }
    function round() {}
}
function draw(HasArea $s) {}
";

fn last_call(files: &[(&str, &str)]) -> String {
    let all: HashSet<&str> = files.iter().map(|f| f.0).collect();
    let one = |path: &str, source: &str, library: bool| {
        let tree = sci_langs::read(path, source).expect("an adapter");
        assert_eq!(tree.check(), Ok(()), "{source}");
        let module = (rules::of(tree.lang).module_of)(path, &all);
        read(&tree, source, path, &module, library)
    };
    let mut units: Vec<_> = files.iter().map(|(path, source)| one(path, source, false)).collect();
    units.push(one("lib.php", LIB, true));
    let mut p = Project::new(units);
    let answers = p.resolve();
    let main = files.iter().position(|f| f.0.ends_with("main.php")).expect("main.php");
    let calls = &p.units[main].calls;
    let last = (0..calls.len()).max_by_key(|i| (calls[*i].span.1, std::cmp::Reverse(calls[*i].span.0))).expect("a call");
    p.name(&answers[main][last].target)
}

fn check(cases: &[(&str, &str)]) {
    for (main, expected) in cases {
        let main = format!("<?php\n{main}");
        assert_eq!(last_call(&[("src/shapes.php", SHAPES), ("main.php", &main)]), *expected, "{main}");
    }
}

#[test]
fn names_and_namespaces() {
    check(&[
        ("use App\\Shapes\\Square; (new Square)->area();", "App.Shapes.Square.area"),
        ("use App\\Shapes\\Square as S; S::make()->twin()->area();", "App.Shapes.Square.area"),
        ("use App\\Shapes; (new Shapes\\Circle)->round();", "App.Shapes.Circle.round"),
        ("use App\\{Shapes\\Circle, Other}; new Circle;", "App.Shapes.Circle"),
        ("use function App\\Shapes\\draw; draw(1);", "App.Shapes.draw"),
        ("namespace X; new \\App\\Shapes\\Circle();", "App.Shapes.Circle"),
        // A function falls back to the global one; `strlen` is also a variable here.
        ("namespace X; $strlen = 3; strlen('a');", "strlen"),
        ("namespace X; function strlen($s) {} strlen('a');", "X.strlen"),
        ("namespace X; use Exception; function f(Exception $e) { $e->getMessage(); }", "Exception.getMessage"),
        // The import of a file is not a name of its namespace.
        ("namespace App; use Vendor\\Tool\\Shapes; Shapes::run();", "Vendor.Tool.Shapes.run"),
        // Not in the project, known by its full name.
        ("namespace X; use Vendor\\Thing; Thing::go();", "Vendor.Thing.go"),
        ("namespace App\\Shapes\\Deep; new Square;", "App.Shapes.Deep.Square"),
        // No case, except for variables.
        ("use app\\shapes\\circle; (new circle)->ROUND();", "App.Shapes.Circle.round"),
        ("StrLen('a');", "strlen"),
        ("add_action('init', 'f');", "add_action"),
    ]);
}

#[test]
fn classes() {
    check(&[
        ("class A { private $type; function type() {} function __construct() { $this->type = new B; } function f() { $this->type->go(); } } class B { function go() {} }", "B.go"),
        ("class A { function __construct(private B $b) {} function f() { $this->b->go(); } } class B { function go() {} }", "B.go"),
        ("trait T { function go() {} } class P { function go() {} } class A extends P { use T; function f() { $this->go(); } }", "T.go"),
        ("trait T { function go() {} } class P { function go() {} } class A extends P { use T; function f() { parent::go(); } }", "P.go"),
        ("trait T { function f() { $this->own(); } } class A { use T; function own() {} }", "A.own"),
        ("trait T { function save() {} } class A { use T { save as protected _save; } function save() { $this->_save(); } }", "T.save"),
        ("class A { function __call($n, $a) {} } A::anything();", "? Member"),
        ("class A { static function make() { return new self; } function go() {} } A::make()->go();", "A.go"),
        ("class A { function __call($n, $a) {} } (new A)->anything();", "A.__call"),
        ("enum Suit { case Hearts; function label() {} } Suit::Hearts->label();", "Suit.label"),
        ("enum Suit { case Hearts; } Suit::cases();", "UnitEnum.cases"),
        ("class A { function __invoke() {} } $a = new A; $a();", "A.__invoke"),
        ("class A extends \\Vendor\\Base implements \\Vendor\\Has { function f() { $this->given(); } }", "Vendor.Base.given"),
        ("function f($class) {} class A { function go() {} } $c = A::class; (new $c)->go();", "A.go"),
    ]);
}

#[test]
fn docblocks() {
    let head = "use App\\Shapes\\{Shape, Square, Circle};";
    for (main, expected) in [
        ("/** @param Circle[] $xs */ function f(array $xs) { foreach ($xs as $x) { $x->round(); } }", "App.Shapes.Circle.round"),
        ("/** @param array<string, Circle> $xs */ function f($xs) { foreach ($xs as $k => $x) { $x->round(); } }", "App.Shapes.Circle.round"),
        ("/** @return Circle|null */ function f() {} f()->round();", "App.Shapes.Circle.round"),
        ("class A { /** @var Circle */ private $c; function f() { $this->c->round(); } }", "App.Shapes.Circle.round"),
        ("/** @var Circle $c */ $c = unknown(); $c->round();", "App.Shapes.Circle.round"),
        ("foreach (unknown() as $c) { /** @var Circle $c */ $c->round(); }", "App.Shapes.Circle.round"),
        ("/** @method static Circle one(int $n) */ class A {} A::one(1)->round();", "App.Shapes.Circle.round"),
        ("/** @property-read Circle $c */ class A {} (new A)->c->round();", "App.Shapes.Circle.round"),
        ("/** @template T */ class Box { /** @return T */ function get() {} } /** @extends Box<Circle> */ class CircleBox extends Box {} (new CircleBox)->get()->round();", "App.Shapes.Circle.round"),
        ("/** @template T\n@param class-string<T> $c\n@return T */ function make($c) { return new $c; } make(Circle::class)->round();", "App.Shapes.Circle.round"),
        ("/** @template T\n@param class-string<T> $c\n@return T */ function make($c) {} make('App\\Shapes\\Circle')->round();", "App.Shapes.Circle.round"),
        ("interface Mock {} /** @return Mock&Circle */ function f(): Mock {} f()->round();", "App.Shapes.Circle.round"),
        // A result that depends on an argument.
        ("/** @template T\n@param class-string<T>|null $c\n@return ($c is null ? Square : ($c is class-string<T> ? T : mixed)) */ function app($c = null) {} app(Circle::class)->round();", "App.Shapes.Circle.round"),
        ("/** @return ($c is null ? Circle : Square) */ function app($c = null) {} app()->round();", "App.Shapes.Circle.round"),
        ("class A { /** @return ($c is not null ? Circle : Square) */ function app($c = null) {} } (new A)->app(1)->round();", "App.Shapes.Circle.round"),
        // What the code says stands before a comment that contradicts it.
        ("/** @param Square $c */ function f(Circle $c) { $c->round(); }", "App.Shapes.Circle.round"),
        // The types of the interface serve the method that has none.
        ("interface I { /** @return Circle */ function c(); } class A implements I { function c() { return g(); } } (new A)->c()->round();", "App.Shapes.Circle.round"),
    ] {
        check(&[(&format!("{head} {main}"), expected)]);
    }
}

#[test]
fn values_and_tests() {
    let head = "use App\\Shapes\\{Shape, Square, Circle};";
    for (main, expected) in [
        ("$xs = []; $xs[] = new Circle; foreach ($xs as $x) $x->round();", "App.Shapes.Circle.round"),
        ("class A { private array $xs = []; function add(Circle $c) { $this->xs[] = $c; } function f() { $this->xs[0]->round(); } }", "App.Shapes.Circle.round"),
        ("[$a, $b] = (new Square)->split(); $b->round();", "App.Shapes.Circle.round"),
        ("function f($x) { if (!$x instanceof Circle) { return; } $x->round(); }", "App.Shapes.Circle.round"),
        ("function f($x) { if ($x === 1 || !$x instanceof Circle) { throw new E; } $x->round(); }", "App.Shapes.Circle.round"),
        ("function f($x) { assert($x instanceof Circle); $x->round(); }", "App.Shapes.Circle.round"),
        ("function f($x) { return $x instanceof Circle ? $x->round() : 0; }", "App.Shapes.Circle.round"),
        ("function f($x) { return match (true) { $x instanceof Circle => $x->round() }; }", "App.Shapes.Circle.round"),
        // Only one class below the declared one has the method.
        ("interface P {} class A implements P { function up() {} } class B extends A { function up() {} } class C implements P {} function f(P $p) { $p->up(); }", "A.up"),
        ("class M { function __call($n, $a) {} } class A extends M { function up() {} } function f(M $p) { $p->up(); }", "A.up"),
        ("class M { function __call($n, $a) {} } class A extends M { function up() {} } function f(M $p) { $p->down(); }", "M.__call"),
        ("namespace Z; class Config {} function g() { config('x'); }", "config"),
        // A local variable is not the field of the same name.
        ("class A { private $c; function f() { $c = new Circle; $c->round(); } }", "App.Shapes.Circle.round"),
        // Written again since the test.
        ("function f($x) { if ($x instanceof Circle) { $x = g(); $x->round(); } }", "? LibraryResult"),
        ("array_map(fn ($c) => $c->twin(), [new Circle])[0]->round();", "App.Shapes.Circle.round"),
        ("$c = clone (new Circle); $c->round();", "App.Shapes.Circle.round"),
        ("$c = $argv[1] ?? throw new E; $f = fn () => new Circle; $f()->round();", "App.Shapes.Circle.round"),
        ("$x = 1; function f() { $x->round(); }", "? Expression"),
        ("function f($x) { $x->round(); }", "? Parameter"),
        ("function f($x) { $x->round(); } function g() { return 1; }", "? Parameter"),
    ] {
        check(&[(&format!("{head} {main}"), expected)]);
    }
}

#[test]
fn definitions_that_need_themselves_end() {
    for main in [
        "<?php function f() { return f(); } f()->x();",
        "<?php class A extends A {} (new A)->x();",
        "<?php trait T { use T; } class A { use T; } (new A)->x();",
        "<?php $x = $x->y; $x->z();",
        "<?php /** @var */ $x[] = $x; foreach ($x as $x) $x->y();",
        "<?php class A { private $a; function f() { $this->a = $this->a->b(); $this->a->c(); } }",
        "<?php /** @mixin A */ class A {} (new A)->x();",
    ] {
        last_call(&[("main.php", main)]);
    }
}
