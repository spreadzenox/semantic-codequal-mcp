// What no binding says: structures, constants and functions of C.

public struct UIEdgeInsets: Equatable, Codable {
    public init()
    public init(top: CGFloat, left: CGFloat, bottom: CGFloat, right: CGFloat)
    public var top: CGFloat { get }
    public var left: CGFloat { get }
    public var bottom: CGFloat { get }
    public var right: CGFloat { get }
    public static var zero: UIEdgeInsets { get }
}
public struct NSDirectionalEdgeInsets: Equatable {
    public init()
    public init(top: CGFloat, leading: CGFloat, bottom: CGFloat, trailing: CGFloat)
    public var top: CGFloat { get }
    public var leading: CGFloat { get }
    public var bottom: CGFloat { get }
    public var trailing: CGFloat { get }
    public static var zero: NSDirectionalEdgeInsets { get }
}
public struct UIOffset: Equatable {
    public init()
    public init(horizontal: CGFloat, vertical: CGFloat)
    public var horizontal: CGFloat { get }
    public var vertical: CGFloat { get }
    public static var zero: UIOffset { get }
}
public struct UILayoutPriority: RawRepresentable, Hashable {
    public init(_ rawValue: Float)
    public init(rawValue: Float)
    public var rawValue: Float { get }
    public static var required: UILayoutPriority { get }
    public static var defaultHigh: UILayoutPriority { get }
    public static var defaultLow: UILayoutPriority { get }
    public static var fittingSizeLevel: UILayoutPriority { get }
}
extension UIEdgeInsets {
    public func inset(by insets: UIEdgeInsets) -> CGRect
}
extension CGRect {
    public func inset(by insets: UIEdgeInsets) -> CGRect
}
extension UIView {
    public static var noIntrinsicMetric: CGFloat { get }
    public static var layoutFittingCompressedSize: CGSize { get }
    public static var layoutFittingExpandedSize: CGSize { get }
}
extension UIApplication {
    public static var openSettingsURLString: String { get }
    public static var didBecomeActiveNotification: Notification.Name { get }
    public static var willResignActiveNotification: Notification.Name { get }
    public static var didEnterBackgroundNotification: Notification.Name { get }
    public static var willEnterForegroundNotification: Notification.Name { get }
    public static var willTerminateNotification: Notification.Name { get }
}
extension UIResponder {
    public static var keyboardWillShowNotification: Notification.Name { get }
    public static var keyboardWillHideNotification: Notification.Name { get }
    public static var keyboardWillChangeFrameNotification: Notification.Name { get }
    public static var keyboardFrameEndUserInfoKey: String { get }
    public static var keyboardAnimationDurationUserInfoKey: String { get }
}
public func UIGraphicsBeginImageContext(_ size: CGSize)
public func UIGraphicsBeginImageContextWithOptions(_ size: CGSize, _ opaque: Bool, _ scale: CGFloat)
public func UIGraphicsGetCurrentContext() -> CGContext?
public func UIGraphicsGetImageFromCurrentImageContext() -> UIImage?
public func UIGraphicsEndImageContext()
public func UIGraphicsPushContext(_ context: CGContext)
public func UIGraphicsPopContext()
public func UIRectFill(_ rect: CGRect)
public func UIApplicationMain(_ argc: Int32, _ argv: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>, _ principalClassName: String?, _ delegateClassName: String?) -> Int32
public func UIImageWriteToSavedPhotosAlbum(_ image: UIImage, _ completionTarget: Any?, _ completionSelector: Selector?, _ contextInfo: UnsafeMutableRawPointer?)
extension UIImage {
    /// Gives the image as the bytes of a JPEG file, with its quality from 0 to 1
    public func jpegData(compressionQuality: CGFloat) -> Data?
    /// Gives the image as the bytes of a PNG file
    public func pngData() -> Data?
}
extension UIColor {
    /// Writes the red, green, blue and opacity of the colour where it is told
    public func getRed(_ red: UnsafeMutablePointer<CGFloat>?, green: UnsafeMutablePointer<CGFloat>?, blue: UnsafeMutablePointer<CGFloat>?, alpha: UnsafeMutablePointer<CGFloat>?) -> Bool
    /// Writes the hue, saturation, brightness and opacity of the colour where it is told
    public func getHue(_ hue: UnsafeMutablePointer<CGFloat>?, saturation: UnsafeMutablePointer<CGFloat>?, brightness: UnsafeMutablePointer<CGFloat>?, alpha: UnsafeMutablePointer<CGFloat>?) -> Bool
}
