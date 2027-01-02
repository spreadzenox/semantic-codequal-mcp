// The functions of C that Foundation hands on, for the numbers of Swift.

public func sqrt(_ x: Double) -> Double
public func sqrt<T: FloatingPoint>(_ x: T) -> T
public func fabs<T: FloatingPoint>(_ x: T) -> T
public func floor<T: FloatingPoint>(_ x: T) -> T
public func ceil<T: FloatingPoint>(_ x: T) -> T
public func round<T: FloatingPoint>(_ x: T) -> T
public func trunc<T: FloatingPoint>(_ x: T) -> T
public func fmod<T: FloatingPoint>(_ x: T, _ y: T) -> T
public func sin(_ x: Double) -> Double
public func cos(_ x: Double) -> Double
public func tan(_ x: Double) -> Double
public func asin(_ x: Double) -> Double
public func acos(_ x: Double) -> Double
public func atan(_ x: Double) -> Double
public func atan2(_ y: Double, _ x: Double) -> Double
public func sinh(_ x: Double) -> Double
public func cosh(_ x: Double) -> Double
public func tanh(_ x: Double) -> Double
public func exp(_ x: Double) -> Double
public func exp2(_ x: Double) -> Double
public func log(_ x: Double) -> Double
public func log2(_ x: Double) -> Double
public func log10(_ x: Double) -> Double
public func pow(_ x: Double, _ y: Double) -> Double
public func pow(_ x: Decimal, _ y: Int) -> Decimal
public func hypot(_ x: Double, _ y: Double) -> Double
public func abort() -> Never
public func exit(_ status: Int32) -> Never
public func atexit(_ body: @escaping () -> Void) -> Int32
public func sleep(_ seconds: UInt32) -> UInt32
public func usleep(_ microseconds: UInt32) -> Int32
public func getenv(_ name: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?
public func setenv(_ name: UnsafePointer<CChar>, _ value: UnsafePointer<CChar>, _ overwrite: Int32) -> Int32
public func getpid() -> Int32
public func isatty(_ fd: Int32) -> Int32
public func strlen(_ s: UnsafePointer<CChar>) -> Int
public func strcmp(_ a: UnsafePointer<CChar>, _ b: UnsafePointer<CChar>) -> Int32
public func strerror(_ code: Int32) -> UnsafeMutablePointer<CChar>
public func memcpy(_ to: UnsafeMutableRawPointer, _ from: UnsafeRawPointer, _ size: Int) -> UnsafeMutableRawPointer
public func memset(_ to: UnsafeMutableRawPointer, _ value: Int32, _ size: Int) -> UnsafeMutableRawPointer
public func memcmp(_ a: UnsafeRawPointer, _ b: UnsafeRawPointer, _ size: Int) -> Int32
public func malloc(_ size: Int) -> UnsafeMutableRawPointer?
public func free(_ pointer: UnsafeMutableRawPointer?)
public func open(_ path: UnsafePointer<CChar>, _ flags: Int32) -> Int32
public func close(_ fd: Int32) -> Int32
public func read(_ fd: Int32, _ to: UnsafeMutableRawPointer, _ size: Int) -> Int
public func write(_ fd: Int32, _ from: UnsafeRawPointer, _ size: Int) -> Int
public func fputs(_ s: UnsafePointer<CChar>, _ file: UnsafeMutablePointer<FILE>) -> Int32
public func fopen(_ path: UnsafePointer<CChar>, _ mode: UnsafePointer<CChar>) -> UnsafeMutablePointer<FILE>?
public func fclose(_ file: UnsafeMutablePointer<FILE>) -> Int32
public func fflush(_ file: UnsafeMutablePointer<FILE>?) -> Int32
public func fwrite(_ from: UnsafeRawPointer, _ size: Int, _ count: Int, _ file: UnsafeMutablePointer<FILE>) -> Int
public func time(_ out: UnsafeMutablePointer<Int>?) -> Int
public func arc4random() -> UInt32
public func arc4random_uniform(_ bound: UInt32) -> UInt32
public func arc4random_buf(_ to: UnsafeMutableRawPointer, _ size: Int)
public func pthread_mutex_init(_ mutex: UnsafeMutablePointer<pthread_mutex_t>, _ attributes: UnsafePointer<pthread_mutexattr_t>?) -> Int32
public func pthread_mutex_lock(_ mutex: UnsafeMutablePointer<pthread_mutex_t>) -> Int32
public func pthread_mutex_trylock(_ mutex: UnsafeMutablePointer<pthread_mutex_t>) -> Int32
public func pthread_mutex_unlock(_ mutex: UnsafeMutablePointer<pthread_mutex_t>) -> Int32
public func pthread_mutex_destroy(_ mutex: UnsafeMutablePointer<pthread_mutex_t>) -> Int32
public func pthread_mutexattr_init(_ attributes: UnsafeMutablePointer<pthread_mutexattr_t>) -> Int32
public func pthread_mutexattr_settype(_ attributes: UnsafeMutablePointer<pthread_mutexattr_t>, _ kind: Int32) -> Int32
public func pthread_rwlock_init(_ lock: UnsafeMutablePointer<pthread_rwlock_t>, _ attributes: UnsafePointer<pthread_rwlockattr_t>?) -> Int32
public func pthread_rwlock_rdlock(_ lock: UnsafeMutablePointer<pthread_rwlock_t>) -> Int32
public func pthread_rwlock_wrlock(_ lock: UnsafeMutablePointer<pthread_rwlock_t>) -> Int32
public func pthread_rwlock_unlock(_ lock: UnsafeMutablePointer<pthread_rwlock_t>) -> Int32
public func pthread_rwlock_destroy(_ lock: UnsafeMutablePointer<pthread_rwlock_t>) -> Int32
public struct pthread_mutex_t {
    public init()
}
public struct pthread_mutexattr_t {
    public init()
}
public struct pthread_rwlock_t {
    public init()
}
public struct pthread_rwlockattr_t {
    public init()
}
public struct tm {
    public init()
    public var tm_sec: Int32 { get }
    public var tm_min: Int32 { get }
    public var tm_hour: Int32 { get }
    public var tm_mday: Int32 { get }
    public var tm_mon: Int32 { get }
    public var tm_year: Int32 { get }
}
public func localtime_r(_ time: UnsafePointer<Int>, _ out: UnsafeMutablePointer<tm>) -> UnsafeMutablePointer<tm>?
public func strftime(_ to: UnsafeMutablePointer<CChar>, _ size: Int, _ format: UnsafePointer<CChar>, _ time: UnsafePointer<tm>) -> Int
public func kill(_ pid: pid_t, _ sig: Int32) -> Int32
public func sysctl(_ name: UnsafeMutablePointer<Int32>!, _ namelen: UInt32, _ oldp: UnsafeMutableRawPointer!, _ oldlenp: UnsafeMutablePointer<Int>!, _ newp: UnsafeMutableRawPointer!, _ newlen: Int) -> Int32
public func sysctlbyname(_ name: UnsafePointer<CChar>!, _ oldp: UnsafeMutableRawPointer!, _ oldlenp: UnsafeMutablePointer<Int>!, _ newp: UnsafeMutableRawPointer!, _ newlen: Int) -> Int32
public func stat(_ path: UnsafePointer<CChar>!, _ buf: UnsafeMutablePointer<stat>!) -> Int32
public func mach_absolute_time() -> UInt64
public func clock_gettime_nsec_np(_ clock: clockid_t) -> UInt64
