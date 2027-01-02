#!/usr/bin/swift
import Foundation
import class UIKit.UIView
@testable import struct Sample.Point

infix operator <>: AdditionPrecedence
precedencegroup Close {
    higherThan: AdditionPrecedence
    associativity: left
}

typealias Handler<T> = (T, Int) -> Void

let limit = 10, name: String = "a"
private var counter: Int = 0 {
    willSet { log(newValue) }
    didSet(before) {
        if before != counter { log(before) }
    }
}

@resultBuilder
enum Builder {}

protocol Scoring: AnyObject, Sendable {
    associatedtype Item: Equatable = Int
    associatedtype Rest where Rest: Sequence, Rest.Element == Item
    var best: Item? { get }
    static var shared: Self { get set }
    init(start: Int)
    func score(_ xs: [Item], for player: String) async throws -> Int
    subscript(i: Int) -> Item { get }
}

enum Shape: Int, CaseIterable {
    case round = 1, square
    case other
}

indirect enum Tree<Value> {
    case leaf
    case node(Tree<Value>, value: Value, _ depth: Int = 0)

    var depth: Int {
        switch self {
        case .leaf: return 0
        case .node(let left, value: _, let own) where own > 0: return Swift.max(left.depth, own)
        case let .node(left, _, _): return left.depth + 1
        }
    }
}

@MainActor
public final class Counter<T: Hashable, U>: Base, Scoring where U: Sequence, U.Element == T {
    @Published private(set) var start: Int = 0
    static let shared = Counter()
    lazy var label: UILabel = {
        let made = UILabel()
        made.text = "x"
        return made
    }()
    weak var owner: Counter?
    var both: Int {
        get { start }
        set { start = newValue }
    }
    var only: [String: Int]? { ["a": start] }
    class var kind: String { get async throws { try await load() } }

    init(start: Int) {
        self.start = start
        super.init(name: nil)
    }

    convenience init?(_ text: String, or other: Int = 3) throws {
        guard let n = Int(text) else { return nil }
        self.init(start: n ?? other)
    }

    deinit { close() }

    subscript(key: T, default other: @autoclosure () -> Int) -> Int {
        get { held[key] ?? other() }
        set { held[key] = newValue }
    }

    @discardableResult
    func score(_ xs: inout [T], for player: String, _ more: Int..., then: @escaping (Int) throws -> Void) rethrows -> (Int, last: Int) {
        var sum = 0
        for x in xs where x != xs.first { sum += x.hashValue }
        for case let (i, .some(v)) in xs.enumerated() { sum += i * v }
        for case .node(let a, _, 2)? in trees { a.go() }
        for (i, (a, b)) in pairs { sum -= i % a / b }
        for await x: Int in stream { use(x) }
        for _ in 0..<3 { sum <<= 1 }
        outer: while let next = it.next(), next.isReady, case .a(let k) = next.kind, k > 1 {
            if k == 2 { continue outer } else if k === 3 { break outer }
        }
        repeat { sum += 1 } while sum < 10
        defer { sum = 0 }
        if #available(iOS 13, *), let self, var other = self.owner { other.go() }
        if case .a = b {} else {}
        switch sum {
        case 0, 1, 2...5: break
        case ..<0: fallthrough
        case let n where n > limit: log(n); fallthrough
        case is Int: log("i")
        case let s as String: log(s)
        case (.a, let b)?: log(b)
        case Shape.round.rawValue: log(1)
        case Shape.other(_): log(2)
        @unknown default: fatalError()
        }
        do {
            try then(sum)
        } catch let error as NSError where error.code == 3 {
            throw Failure.bad(error)
        } catch Failure.bad(let why), Failure.other {
            log(why)
        } catch is Failure {
        } catch {
            log(error)
        }
        do { let scoped = 1; use(scoped) }
        return (sum, last: 3)
    }
}

extension Counter: CustomStringConvertible where T == Int {
    static func sample() -> Int {
        let c = Counter<Int, [Int]>(start: 3)
        let (a, b) = (1, two: 2)
        let xs = [1, 2].map { $0 + a }.filter { [weak self, own = b] (x: Int) -> Bool in x > own && self != nil }.reduce(0, +)
        let ys = pairs.sorted { $0.1 < $1.1 }.map(\.value.id).map(\Point.x)
        let made = [Int](repeating: 0, count: 3) + [[String]]() + Array<Int>()
        let empty: [String: Int] = [:], held = [String: [Int]]()
        UIView.animate(withDuration: 0.3, animations: { a() }) { _ in b() } completion: { done in c(done) }
        let t = try? load(), u = try! load()
        let v = a as? Int ?? b as! Int
        let w = a is String ? .some(1) : nil
        let text = "a\(a + 1)b\(b, specifier: "%.2f")" + #"raw \n"# + #"r\#(a)"# + """
          many \(a)
          lines
          """
        let bits = ~a & b | 0xff ^ 0b1 << 0o7 >> 2
        let odd = a &+ b &* 3, mine = a <> b, sure = !(a || b), less = -a
        let value = if a > b { 1 } else { 2 }
        let which = switch a { case 1: "one"; default: "more" }
        let r = /ab+c/
        let kinds = (Int.self, type(of: a), #selector(Counter.sample), #file, x[keyPath: \.a])
        a.b!.c?.d?[0]?.e?(1)
        use(xs[1...], xs[..<2], &counter, name(of:and:))
        counter += 1; a.b[1] = 2; (x, y) = (y, x); _ = f()
        async let later = f()
        Task { @MainActor in await self.go() }
        return await later
    }
}

extension [Int] { func total() -> Int { reduce(0, +) } }

func <> (a: Int, b: Int) -> Bool { a > b }
prefix func ! (a: some P & Q) -> any R { a }
func each<each T>(_ xs: repeat each T) {}

#if DEBUG && os(iOS)
let debug = true
#elseif canImport(UIKit)
func debug() {}
#else
let debug = false
#endif

actor Store {
    nonisolated func a() {}
    #if DEBUG
    func b() {}
    #endif
}

@freestanding(expression) macro twice(_ a: Int) -> Int = #externalMacro(module: "M", type: "T")
#warning("later")
#expect(limit == 10)
#Preview("one") { Text("a") }
