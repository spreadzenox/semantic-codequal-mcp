// By their documented names.

public struct Logger {
    public init()
    public init(subsystem: String, category: String)
    public init(_ logObj: OSLog)
    public func log(_ message: OSLogMessage)
    public func log(level: OSLogType, _ message: OSLogMessage)
    public func trace(_ message: OSLogMessage)
    public func debug(_ message: OSLogMessage)
    public func info(_ message: OSLogMessage)
    public func notice(_ message: OSLogMessage)
    public func warning(_ message: OSLogMessage)
    public func error(_ message: OSLogMessage)
    public func critical(_ message: OSLogMessage)
    public func fault(_ message: OSLogMessage)
}
public struct OSLogMessage: ExpressibleByStringInterpolation {
    public init(stringLiteral value: String)
}
public class OSLog: NSObject {
    public convenience init(subsystem: String, category: String)
    public static var `default`: OSLog { get }
    public static var disabled: OSLog { get }
}
public struct OSLogType: Equatable {
    public static var `default`: OSLogType { get }
    public static var info: OSLogType { get }
    public static var debug: OSLogType { get }
    public static var error: OSLogType { get }
    public static var fault: OSLogType { get }
}
public func os_log(_ message: StaticString, dso: UnsafeRawPointer? = nil, log: OSLog = .default, type: OSLogType = .default, _ args: CVarArg...)
public func os_log(_ type: OSLogType, dso: UnsafeRawPointer? = nil, log: OSLog = .default, _ message: StaticString, _ args: CVarArg...)
public struct os_unfair_lock {
    public init()
}
public func os_unfair_lock_lock(_ lock: UnsafeMutablePointer<os_unfair_lock>)
public func os_unfair_lock_unlock(_ lock: UnsafeMutablePointer<os_unfair_lock>)
public struct OSAllocatedUnfairLock<State> {
    public init(initialState: State)
    public init(uncheckedState initialState: State)
    public func withLock<R>(_ body: (inout State) throws -> R) rethrows -> R
    public func lock()
    public func unlock()
}
