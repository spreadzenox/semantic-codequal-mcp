// What no binding says.

public extension AVAsset {
    /// Opens the sound or the film at an address
    public convenience init(url URL: URL)
}
public class AVURLAsset: AVAsset {
    /// Opens the sound or the film at an address
    public init(url URL: URL, options: [String: Any]? = nil)
    public var url: URL { get }
}
