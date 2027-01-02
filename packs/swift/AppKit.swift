// What no binding says: structures, constants and functions of C.

extension NSLayoutConstraint {
    public struct Priority: RawRepresentable, Hashable {
        public init(_ rawValue: Float)
        public init(rawValue: Float)
        public var rawValue: Float { get }
        public static var required: NSLayoutConstraint.Priority { get }
        public static var defaultHigh: NSLayoutConstraint.Priority { get }
        public static var defaultLow: NSLayoutConstraint.Priority { get }
    }
}
extension NSView {
    public static var noIntrinsicMetric: CGFloat { get }
}
extension NSColor {
    public convenience init(named name: String)
}
public var NSApp: NSApplication! { get }
public func NSApplicationMain(_ argc: Int32, _ argv: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>) -> Int32
