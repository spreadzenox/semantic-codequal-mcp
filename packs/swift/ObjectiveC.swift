// What the runtime of Objective-C gives to every object, by its documented names.

public class NSObject: NSObjectProtocol, Equatable, Hashable, CustomStringConvertible {
    public init()
    public func copy() -> Any
    public func mutableCopy() -> Any
    public class func initialize()
    public class func instancesRespond(to selector: Selector!) -> Bool
    public class func superclass() -> AnyClass?
    public class func description() -> String
    public var classForCoder: AnyClass { get }
    public func method(for selector: Selector!) -> IMP!
    public func doesNotRecognizeSelector(_ selector: Selector!)
    public func value(forKey key: String) -> Any?
    public func value(forKeyPath keyPath: String) -> Any?
    public func setValue(_ value: Any?, forKey key: String)
    public func setValue(_ value: Any?, forKeyPath keyPath: String)
    public func setValue(_ value: Any?, forUndefinedKey key: String)
    public func setValuesForKeys(_ keyedValues: [String: Any])
    public func addObserver(_ observer: NSObject, forKeyPath keyPath: String, options: NSKeyValueObservingOptions = [], context: UnsafeMutableRawPointer?)
    public func removeObserver(_ observer: NSObject, forKeyPath keyPath: String)
    public func removeObserver(_ observer: NSObject, forKeyPath keyPath: String, context: UnsafeMutableRawPointer?)
    public func observeValue(forKeyPath keyPath: String?, of object: Any?, change: [NSKeyValueChangeKey: Any]?, context: UnsafeMutableRawPointer?)
    public func willChangeValue(forKey key: String)
    public func didChangeValue(forKey key: String)
    public func perform(_ selector: Selector, with argument: Any?, afterDelay delay: TimeInterval)
    public func perform(_ selector: Selector, on thread: Thread, with argument: Any?, waitUntilDone wait: Bool)
    public func performSelector(onMainThread selector: Selector, with argument: Any?, waitUntilDone wait: Bool)
    public class func cancelPreviousPerformRequests(withTarget target: Any)
    public class func cancelPreviousPerformRequests(withTarget target: Any, selector: Selector, object: Any?)
    public func isEqual(_ object: Any?) -> Bool
    public var hash: Int { get }
    public var description: String { get }
    public var debugDescription: String { get }
    public func observe<Value>(_ keyPath: KeyPath<Self, Value>, options: NSKeyValueObservingOptions = [], changeHandler: @escaping (Self, NSKeyValueObservedChange<Value>) -> Void) -> NSKeyValueObservation
}
public protocol NSObjectProtocol: AnyObject {
    func isEqual(_ object: Any?) -> Bool
    var hash: Int { get }
    var superclass: AnyClass? { get }
    func `self`() -> Self
    func perform(_ aSelector: Selector!) -> Unmanaged<AnyObject>!
    func perform(_ aSelector: Selector!, with object: Any!) -> Unmanaged<AnyObject>!
    func perform(_ aSelector: Selector!, with object1: Any!, with object2: Any!) -> Unmanaged<AnyObject>!
    func isProxy() -> Bool
    func isKind(of aClass: AnyClass) -> Bool
    func isMember(of aClass: AnyClass) -> Bool
    func conforms(to aProtocol: Protocol) -> Bool
    func responds(to aSelector: Selector!) -> Bool
    var description: String { get }
}
public class NSKeyValueObservation: NSObject {
    public func invalidate()
}
public struct NSKeyValueObservedChange<Value> {
    public var newValue: Value? { get }
    public var oldValue: Value? { get }
    public var isPrior: Bool { get }
}
public struct NSKeyValueObservingOptions: OptionSet {
    public init(rawValue: UInt)
    public static var new: NSKeyValueObservingOptions { get }
    public static var old: NSKeyValueObservingOptions { get }
    public static var initial: NSKeyValueObservingOptions { get }
    public static var prior: NSKeyValueObservingOptions { get }
}
public struct NSKeyValueChangeKey: RawRepresentable, Hashable {
    public init(rawValue: String)
    public static var newKey: NSKeyValueChangeKey { get }
    public static var oldKey: NSKeyValueChangeKey { get }
}
public struct Selector: Hashable, ExpressibleByStringLiteral {
    public init(_ str: String)
    public init(stringLiteral value: String)
}
public class Protocol: NSObject {}
public func autoreleasepool<Result>(invoking body: () throws -> Result) rethrows -> Result
public func objc_getAssociatedObject(_ object: Any, _ key: UnsafeRawPointer) -> Any?
public func objc_setAssociatedObject(_ object: Any, _ key: UnsafeRawPointer, _ value: Any?, _ policy: objc_AssociationPolicy)
public enum objc_AssociationPolicy: UInt { case OBJC_ASSOCIATION_ASSIGN, OBJC_ASSOCIATION_RETAIN_NONATOMIC, OBJC_ASSOCIATION_COPY_NONATOMIC, OBJC_ASSOCIATION_RETAIN, OBJC_ASSOCIATION_COPY }
public func objc_sync_enter(_ obj: Any) -> Int32
public func objc_sync_exit(_ obj: Any) -> Int32
public func object_getClass(_ obj: Any?) -> AnyClass?
public func class_getInstanceMethod(_ cls: AnyClass?, _ name: Selector) -> Method?
public func class_addMethod(_ cls: AnyClass?, _ name: Selector, _ imp: IMP, _ types: UnsafePointer<CChar>?) -> Bool
public func method_exchangeImplementations(_ m1: Method, _ m2: Method)
public func NSStringFromClass(_ aClass: AnyClass) -> String
public func NSClassFromString(_ aClassName: String) -> AnyClass?
public func NSStringFromSelector(_ aSelector: Selector) -> String
public func NSSelectorFromString(_ aSelectorName: String) -> Selector
