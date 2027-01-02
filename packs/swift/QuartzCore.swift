// What no binding says.

public extension CATransaction {
    /// Turns off the animations of the layers changed until the transaction ends
    public class func setDisableActions(_ flag: Bool)
    /// Sets how long the animations of the transaction last
    public class func setAnimationDuration(_ dur: CFTimeInterval)
    /// Runs a closure once the animations of the transaction are over
    public class func setCompletionBlock(_ block: (() -> Void)?)
    /// Sets the pace of the animations of the transaction
    public class func setAnimationTimingFunction(_ function: CAMediaTimingFunction?)
}
