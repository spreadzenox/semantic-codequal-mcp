//! Small projects of Swift, one trap each: the target of the call that ends before `/*?*/`.
use sci_resolve::{read, Id, Project, Target};

/// The part of the libraries these projects need, as their own interfaces say it.
const SWIFT: &str = "
public protocol Equatable { static func == (a: Self, b: Self) -> Bool }
public protocol Comparable: Equatable { static func < (a: Self, b: Self) -> Bool }
public protocol Hashable: Equatable { func hash(into hasher: inout Hasher) }
public struct Hasher { public mutating func combine<H: Hashable>(_ value: H) }
@frozen public struct Bool: Hashable {}
@frozen public struct Int: Hashable, Comparable { public init(_ x: Double)\n public init?(_ s: String) }
@frozen public struct Double: Hashable, Comparable { public init(_ x: Int)\n public func rounded() -> Double }
public protocol IteratorProtocol<Element> { associatedtype Element\n mutating func next() -> Element? }
public protocol Sequence<Element> { associatedtype Element where Element == Iterator.Element\n associatedtype Iterator: IteratorProtocol\n func makeIterator() -> Iterator }
extension Sequence {
  public func map<T>(_ transform: (Element) throws -> T) rethrows -> [T]
  public func filter(_ isIncluded: (Element) throws -> Bool) rethrows -> [Element]
  public func forEach(_ body: (Element) throws -> Void) rethrows
  public func reduce<R>(_ initial: R, _ next: (R, Element) throws -> R) rethrows -> R
  public func reduce<R>(into initial: R, _ update: (inout R, Element) throws -> ()) rethrows -> R
  public func compactMap<T>(_ transform: (Element) throws -> T?) rethrows -> [T]
  public func enumerated() -> EnumeratedSequence<Self>
}
extension Sequence where Element: Comparable { public func sorted() -> [Element] }
extension Sequence { public func sorted(by less: (Element, Element) throws -> Bool) rethrows -> [Element] }
public struct EnumeratedSequence<Base: Sequence>: Sequence { public typealias Element = (offset: Int, element: Base.Element) }
public protocol Collection<Element>: Sequence { associatedtype Index: Comparable\n var count: Int { get }\n var first: Element? { get }\n var isEmpty: Bool { get } }
@frozen public struct Array<Element>: Collection { public init()\n public mutating func append(_ x: Element)\n public mutating func append<S: Sequence>(contentsOf s: S) where S.Element == Element\n public subscript(i: Int) -> Element { get set } }
@frozen public struct Dictionary<Key: Hashable, Value>: Collection { public typealias Element = (key: Key, value: Value)\n public init()\n public subscript(key: Key) -> Value? { get set }\n public subscript(key: Key, default d: @autoclosure () -> Value) -> Value { get set }\n public var keys: Keys { get }\n public struct Keys: Collection { public typealias Element = Dictionary.Key } }
@frozen public struct String: Collection, Hashable, Comparable { public typealias Element = Character\n public init()\n public func uppercased() -> String\n public func hasPrefix(_ p: String) -> Bool }
@frozen public struct Character: Hashable {}
@frozen public enum Optional<Wrapped> { case none\n case some(Wrapped)\n public func map<U>(_ transform: (Wrapped) throws -> U) rethrows -> U? }
@frozen public enum Result<Success, Failure: Error> { case success(Success)\n case failure(Failure)\n public func get() throws -> Success }
public protocol Error {}
public func print(_ items: Any..., separator: String = \" \")
public func max<T: Comparable>(_ x: T, _ y: T) -> T
";

/// The target of the marked call, with the labels and types of its parameters.
fn said(files: &[(&str, &str)]) -> String {
    let all: Vec<(&str, &str)> = files.iter().copied().chain([("Swift/Swift.swift", SWIFT)]).collect();
    let read = |(path, source): &(&str, &str)| read(&sci_langs::read(path, source).expect("an adapter"), source, path, "", path.starts_with("Swift/") || path.starts_with("Foundation/"));
    let mut p = Project::new(all.iter().map(read).collect());
    let answers = p.resolve();
    let (unit, end) = all.iter().enumerate().find_map(|(i, f)| Some((i, f.1.find("/*?*/")?))).expect("a mark");
    let before = |span: (u32, u32)| all[unit].1.get(span.1 as usize..end).is_some_and(|s| s.trim().is_empty());
    let site = p.units[unit].calls.iter().position(|c| before(c.span)).expect("a call before the mark");
    let target = &answers[unit][site].target;
    let Target::Function(id) = target else { return p.name(target) };
    let span = p.units[id.unit as usize].functions[id.item as usize].span;
    let text = &all[id.unit as usize].1[span.0 as usize..span.1 as usize];
    let Some(open) = text.find('(') else { return p.name(target) };
    let mut depth = 0;
    let close = text[open..].char_indices().find(|(_, c)| {
        depth += i32::from(*c == '(') - i32::from(*c == ')');
        depth == 0
    });
    format!("{}{}", p.name(target), &text[open..=open + close.expect("a closing parenthesis").0])
}

fn one(source: &str) -> String {
    said(&[("Sources/App/a.swift", source)])
}

#[test]
fn a_module_is_one_place() {
    let files = [("Sources/App/Use.swift", "func use(_ s: Store) { s.save()/*?*/ }"), ("Sources/App/DB/Store.swift", "struct Store { func save() {} }"), ("Sources/Other/Store.swift", "struct Store { func save(_ n: Int) {} }")];
    assert_eq!(said(&files), "Store.save()");
}

#[test]
fn an_overload_is_chosen_by_its_labels_then_its_types() {
    let two = "func show(at x: Int) {}\nfunc show(_ x: Int) {}\nfunc show(_ x: String) {}\n";
    assert_eq!(one(&format!("{two}func f() {{ show(at: 1)/*?*/ }}")), "show(at x: Int)");
    assert_eq!(one(&format!("{two}func f() {{ show(\"a\")/*?*/ }}")), "show(_ x: String)");
    assert_eq!(one(&format!("{two}func f(s: String) {{ show(s.count)/*?*/ }}")), "show(_ x: Int)");
}

#[test]
fn an_extension_is_a_part_of_the_type() {
    assert_eq!(one("struct A { let b: B }\nstruct B {}\nextension B { func go() {} }\nextension A { func f() { b.go()/*?*/ } }"), "B.go()");
    assert_eq!(one("extension String { func shout() -> String { uppercased() } }\nfunc f(names: [String]) { names[0].shout()/*?*/ }"), "String.shout()");
}

#[test]
fn a_protocol_gives_what_its_extension_adds() {
    let named = "protocol Named { var name: String { get } }\nextension Named { func greet() -> String { name } }\n";
    assert_eq!(one(&format!("{named}struct A: Named {{ let name: String }}\nfunc f(a: A) {{ a.greet()/*?*/ }}")), "Named.greet()");
    assert_eq!(one(&format!("{named}func f<T: Named>(a: T) {{ a.greet()/*?*/ }}")), "Named.greet()");
    assert_eq!(one(&format!("{named}struct A: Named {{ let name: String\n func greet() -> String {{ \"\" }} }}\nfunc f(a: A) {{ a.greet()/*?*/ }}")), "A.greet()");
}

#[test]
fn an_extension_conformance_is_the_types_own() {
    let files = [
        (
            "A/main.swift",
            "protocol Rewritable {\n    mutating func rewriteIds(_ fn: (Int) -> Int?)\n}\nprotocol RefinedRewritable: Rewritable {}\nstruct InlineItem: RefinedRewritable {\n    var id: Int\n    mutating func rewriteIds(_ fn: (Int) -> Int?) { id = fn(id) ?? id }\n}\nstruct PlainItem {\n    var id: Int\n    mutating func rewriteIds(_ fn: (Int) -> Int?) { id = fn(id) ?? id }\n}\n",
        ),
        (
            "A/ext.swift",
            "struct ExtItem {\n    var id: Int\n}\nstruct ExtRef {\n    var id: Int\n}\nextension ExtItem: Rewritable {\n    mutating func rewriteIds(_ fn: (Int) -> Int?) { id = fn(id) ?? id }\n}\nextension ExtRef: RefinedRewritable {\n    mutating func rewriteIds(_ fn: (Int) -> Int?) { id = fn(id) ?? id }\n}\n",
        ),
    ];
    let read = |(path, source): &(&str, &str)| read(&sci_langs::read(path, source).expect("an adapter"), source, path, "", false);
    let p = Project::new(files.iter().map(read).collect());
    let supers = |name: &str| {
        let (u, i) = p
            .units
            .iter()
            .enumerate()
            .find_map(|(u, unit)| unit.functions.iter().position(|f| &*f.path == name).map(|i| (u, i)))
            .expect("a function");
        let id = Id { unit: u as u32, item: i as u32 };
        p.supers(id).iter().map(|via| p.name(&Target::Function(*via))).collect::<Vec<_>>()
    };
    assert_eq!(supers("InlineItem.rewriteIds"), ["Rewritable.rewriteIds"]);
    assert_eq!(supers("ExtItem.rewriteIds"), ["Rewritable.rewriteIds"]);
    assert_eq!(supers("ExtRef.rewriteIds"), ["Rewritable.rewriteIds"]);
    assert!(supers("PlainItem.rewriteIds").is_empty(), "{:?}", supers("PlainItem.rewriteIds"));
}

#[test]
fn a_binding_takes_the_value_out() {
    let a = "class A { func go() {} }\nfunc find() -> A? { nil }\n";
    assert_eq!(one(&format!("{a}func f() {{ if let a = find() {{ a.go()/*?*/ }} }}")), "A.go()");
    assert_eq!(one(&format!("{a}func f() {{ guard let a = find() else {{ return }}\n a.go()/*?*/ }}")), "A.go()");
    assert_eq!(one(&format!("{a}func f() {{ find()?.go()/*?*/ }}")), "A.go()");
    assert_eq!(one(&format!("{a}func f(a: A?) {{ if let a {{ a.go()/*?*/ }} }}")), "A.go()");
}

#[test]
fn a_closure_is_typed_by_who_takes_it() {
    let a = "struct A { func go() -> Int { 1 } }\n";
    assert_eq!(one(&format!("{a}func f(l: [A]) {{ l.map {{ $0.go()/*?*/ }} }}")), "A.go()");
    assert_eq!(one(&format!("{a}func f(l: [Int: A]) {{ l.forEach {{ key, value in value.go()/*?*/ }} }}")), "A.go()");
    assert_eq!(one(&format!("{a}func f(l: [A]) {{ l.filter {{ _ in true }}.enumerated().forEach {{ $0.element.go()/*?*/ }} }}")), "A.go()");
    assert_eq!(one(&format!("{a}func with(_ a: A, then body: (A) -> Void) {{ body(a) }}\nfunc f() {{ with(A()) {{ a in a.go()/*?*/ }} }}")), "A.go()");
}

#[test]
fn an_enumerated_loop_types_its_second_name() {
    let a = "struct A { func go() {} }\nstruct H { let a: A }\nfunc run(_ body: () -> Void) { body() }\n";
    assert_eq!(one(&format!("{a}func f(l: [H]) {{ for (i, h) in l.enumerated() {{ h.a.go()/*?*/ }} }}")), "A.go()");
    assert_eq!(one(&format!("{a}func f(l: [H]) {{ for (i, h) in l.enumerated() {{ let x = h.a\n run {{ x.go()/*?*/ }} }} }}")), "A.go()");
    let found = one(&format!("{a}func f(l: [Int]) {{ for (i, n) in l.enumerated() {{ n.go()/*?*/ }} }}"));
    assert!(found.starts_with('?'), "{found}");
}

#[test]
fn a_member_without_an_object_is_of_the_type_that_is_expected() {
    let a = "struct A { static func made(_ n: Int) -> A { A() } }\nfunc take(_ a: A) {}\n";
    assert_eq!(one(&format!("{a}func f() {{ take(.made(1)/*?*/) }}")), "A.made(_ n: Int)");
    assert_eq!(one(&format!("{a}func f() -> A {{ .made(1)/*?*/ }}")), "A.made(_ n: Int)");
    assert_eq!(one(&format!("{a}func f() {{ let a: A = .made(1)/*?*/ }}")), "A.made(_ n: Int)");
}

#[test]
fn a_case_gives_what_it_holds() {
    let e = "class A { func go() {} }\nenum E { case one(A), two }\n";
    assert_eq!(one(&format!("{e}func f(e: E) {{ switch e {{ case .one(let a): a.go()/*?*/\n case .two: break }} }}")), "A.go()");
    assert_eq!(one(&format!("{e}func f(e: E) {{ if case .one(let a) = e {{ a.go()/*?*/ }} }}")), "A.go()");
    assert_eq!(one("class A { func go() {} }\nfunc f(r: Result<A, Error>) { switch r { case let .success(a): a.go()/*?*/\n default: break } }"), "A.go()");
}

#[test]
fn a_type_is_made_by_its_initializer() {
    assert_eq!(one("struct A { init(name: String) {}\n init(n: Int) {} }\nfunc f() { A(n: 1)/*?*/ }"), "A.init(n: Int)");
    // Nobody wrote this one: the type itself.
    assert_eq!(one("struct A { let n: Int }\nfunc f() { A(n: 1)/*?*/ }"), "A");
    assert_eq!(one("class A { init(n: Int) {} }\nclass B: A {}\nfunc f() { B(n: 1)/*?*/ }"), "A.init(n: Int)");
    // Inherited, it still makes a B.
    assert_eq!(one("class A { init(n: Int) {} }\nclass B: A { func go() {} }\nfunc f() { let b = B(n: 1)\n b.go()/*?*/ }"), "B.go()");
    assert_eq!(one("class A { init?(n: Int) {} }\nclass B: A { func go() {} }\nfunc f() { B(n: 1)?.go()/*?*/ }"), "B.go()");
}

#[test]
fn a_library_is_one_more_module() {
    assert_eq!(one("func f(l: [String]) { l.sorted()/*?*/ }"), "Sequence.sorted()");
    assert_eq!(one("func f(l: [String]) { l.sorted { $0 < $1 }/*?*/ }"), "Sequence.sorted(by less: (Element, Element) throws -> Bool)");
    assert_eq!(one("func f() { var l = [Int]()\n l.append(1)/*?*/ }"), "Array.append(_ x: Element)");
    assert_eq!(one("func f(a: Int) { max(a, 1)/*?*/ }"), "max(_ x: T, _ y: T)");
}

#[test]
fn a_nested_type_and_an_alias_are_followed() {
    assert_eq!(one("enum API { struct Call { func send() {} } }\ntypealias Call = API.Call\nfunc f() { Call().send()/*?*/ }"), "API.Call.send()");
    assert_eq!(one("protocol Box { associatedtype Item\n func open() -> Item }\nstruct A { func go() {} }\nstruct ABox: Box { func open() -> A { A() } }\nfunc f<B: Box>(b: B) where B.Item == A { b.open().go()/*?*/ }"), "A.go()");
}

#[test]
fn what_is_said_by_itself_has_an_end() {
    let hold = |of: &str| format!("struct Hold<Value> {{ var value: Value\n func open() {{}} }}\nextension Hold where {of} {{ func f(_ o: Value) {{ value.contains(o)\n open()/*?*/ }} }}");
    for of in ["Value == Value.Element", "Value: OptionSet, Value == Value.Element", "Value.Element == Value.Index, Value.Index == Value.Element", "Value == [Value]"] {
        assert_eq!(one(&hold(of)), "Hold.open()", "{of}");
    }
    assert_eq!(one("struct A { func go() {} }\nfunc f<T: Collection>(_ t: T, a: A) where T == T.SubSequence, T.Element == T { t.first?.first\n a.go()/*?*/ }"), "A.go()");
}

#[test]
fn the_parameters_of_two_files_are_two() {
    // Both open on their first line, so that the two `T` stand at the same place.
    let page = "public struct Page<T: Point> {\n    let point: T\n}\nprotocol Point { func data() -> Int }\nprotocol Stub { func other() -> Int }";
    let more = "extension Page: Stub where T: Stub {\n    func other() -> Int { point.data() + point.other()/*?*/ }\n}";
    assert_eq!(said(&[("A/Page.swift", page), ("A/Page+Stub.swift", more)]), "Stub.other()");
    let strange = "extension Page: Known where T: Known {\n    func data() -> Int { point.data()/*?*/ }\n}";
    assert_eq!(said(&[("A/Page.swift", page), ("A/Page+Known.swift", strange)]), "Point.data()");
}
