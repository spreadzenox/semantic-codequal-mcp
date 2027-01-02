// The parts of Core Graphics that programs call, by their documented names.

public class CGColor: Hashable {
    public init(red: CGFloat, green: CGFloat, blue: CGFloat, alpha: CGFloat)
    public init(gray: CGFloat, alpha: CGFloat)
    public init?(colorSpace: CGColorSpace, components: UnsafePointer<CGFloat>)
    public var alpha: CGFloat { get }
    public var components: [CGFloat]? { get }
    public var numberOfComponents: Int { get }
    public var colorSpace: CGColorSpace? { get }
    public func copy(alpha: CGFloat) -> CGColor?
}
public class CGColorSpace: Hashable {
    public init?(name: CFString)
    public static var sRGB: CFString { get }
}
public func CGColorSpaceCreateDeviceRGB() -> CGColorSpace
public func CGColorSpaceCreateDeviceGray() -> CGColorSpace
public class CGImage: Hashable {
    public var width: Int { get }
    public var height: Int { get }
    public var bitsPerPixel: Int { get }
    public var bytesPerRow: Int { get }
    public var dataProvider: CGDataProvider? { get }
    public func cropping(to rect: CGRect) -> CGImage?
}
public class CGDataProvider {
    public init?(data: CFData)
    public var data: CFData? { get }
}
public struct CGAffineTransform: Equatable, Codable {
    public init()
    public init(a: CGFloat, b: CGFloat, c: CGFloat, d: CGFloat, tx: CGFloat, ty: CGFloat)
    public init(translationX tx: CGFloat, y ty: CGFloat)
    public init(scaleX sx: CGFloat, y sy: CGFloat)
    public init(rotationAngle angle: CGFloat)
    public static var identity: CGAffineTransform { get }
    public var isIdentity: Bool { get }
    public func translatedBy(x tx: CGFloat, y ty: CGFloat) -> CGAffineTransform
    public func scaledBy(x sx: CGFloat, y sy: CGFloat) -> CGAffineTransform
    public func rotated(by angle: CGFloat) -> CGAffineTransform
    public func inverted() -> CGAffineTransform
    public func concatenating(_ t2: CGAffineTransform) -> CGAffineTransform
}
extension CGPoint {
    public func applying(_ t: CGAffineTransform) -> CGPoint
}
extension CGSize {
    public func applying(_ t: CGAffineTransform) -> CGSize
}
extension CGRect {
    public func applying(_ t: CGAffineTransform) -> CGRect
}
public enum CGLineCap: Int32 { case butt, round, square }
public enum CGLineJoin: Int32 { case miter, round, bevel }
public enum CGPathFillRule: Int { case winding, evenOdd }
public enum CGPathDrawingMode: Int32 { case fill, eoFill, stroke, fillStroke, eoFillStroke }
public enum CGBlendMode: Int32 { case normal, multiply, screen, overlay, darken, lighten, clear, copy, sourceIn }
public class CGPath: Hashable {
    public init(rect: CGRect, transform: UnsafePointer<CGAffineTransform>?)
    public init(ellipseIn rect: CGRect, transform: UnsafePointer<CGAffineTransform>?)
    public init(roundedRect rect: CGRect, cornerWidth: CGFloat, cornerHeight: CGFloat, transform: UnsafePointer<CGAffineTransform>?)
    public var boundingBox: CGRect { get }
    public var isEmpty: Bool { get }
    public var currentPoint: CGPoint { get }
    public func copy() -> CGPath?
    public func contains(_ point: CGPoint, using rule: CGPathFillRule = .winding, transform: CGAffineTransform = .identity) -> Bool
}
public class CGMutablePath: CGPath {
    public init()
    public func move(to point: CGPoint, transform: CGAffineTransform = .identity)
    public func addLine(to point: CGPoint, transform: CGAffineTransform = .identity)
    public func addRect(_ rect: CGRect, transform: CGAffineTransform = .identity)
    public func addEllipse(in rect: CGRect, transform: CGAffineTransform = .identity)
    public func addArc(center: CGPoint, radius: CGFloat, startAngle: CGFloat, endAngle: CGFloat, clockwise: Bool, transform: CGAffineTransform = .identity)
    public func addCurve(to end: CGPoint, control1: CGPoint, control2: CGPoint, transform: CGAffineTransform = .identity)
    public func addQuadCurve(to end: CGPoint, control: CGPoint, transform: CGAffineTransform = .identity)
    public func addPath(_ path: CGPath, transform: CGAffineTransform = .identity)
    public func closeSubpath()
}
public class CGGradient {
    public init?(colorsSpace space: CGColorSpace?, colors: CFArray, locations: UnsafePointer<CGFloat>?)
}
public class CGContext {
    public init?(data: UnsafeMutableRawPointer?, width: Int, height: Int, bitsPerComponent: Int, bytesPerRow: Int, space: CGColorSpace, bitmapInfo: UInt32)
    public var width: Int { get }
    public var height: Int { get }
    public var ctm: CGAffineTransform { get }
    public func saveGState()
    public func restoreGState()
    public func scaleBy(x sx: CGFloat, y sy: CGFloat)
    public func translateBy(x tx: CGFloat, y ty: CGFloat)
    public func rotate(by angle: CGFloat)
    public func concatenate(_ transform: CGAffineTransform)
    public func beginPath()
    public func closePath()
    public func move(to point: CGPoint)
    public func addLine(to point: CGPoint)
    public func addLines(between points: [CGPoint])
    public func addRect(_ rect: CGRect)
    public func addEllipse(in rect: CGRect)
    public func addPath(_ path: CGPath)
    public func addArc(center: CGPoint, radius: CGFloat, startAngle: CGFloat, endAngle: CGFloat, clockwise: Bool)
    public func strokePath()
    public func fillPath(using rule: CGPathFillRule = .winding)
    public func drawPath(using mode: CGPathDrawingMode)
    public func fill(_ rect: CGRect)
    public func fill(_ rects: [CGRect])
    public func stroke(_ rect: CGRect)
    public func fillEllipse(in rect: CGRect)
    public func strokeEllipse(in rect: CGRect)
    public func clear(_ rect: CGRect)
    public func clip()
    public func clip(to rect: CGRect)
    public func setLineWidth(_ width: CGFloat)
    public func setLineCap(_ cap: CGLineCap)
    public func setLineJoin(_ join: CGLineJoin)
    public func setLineDash(phase: CGFloat, lengths: [CGFloat])
    public func setAlpha(_ alpha: CGFloat)
    public func setBlendMode(_ mode: CGBlendMode)
    public func setFillColor(_ color: CGColor)
    public func setFillColor(red: CGFloat, green: CGFloat, blue: CGFloat, alpha: CGFloat)
    public func setStrokeColor(_ color: CGColor)
    public func setStrokeColor(red: CGFloat, green: CGFloat, blue: CGFloat, alpha: CGFloat)
    public func setShadow(offset: CGSize, blur: CGFloat)
    public func setShadow(offset: CGSize, blur: CGFloat, color: CGColor?)
    public func draw(_ image: CGImage, in rect: CGRect, byTiling: Bool = false)
    public func drawLinearGradient(_ gradient: CGGradient, start startPoint: CGPoint, end endPoint: CGPoint, options: UInt32)
    public func makeImage() -> CGImage?
}
