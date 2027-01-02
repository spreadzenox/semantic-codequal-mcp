// What no binding says.

public extension LAContext {
    /// Tells whether the user can be recognised by face, finger or code
    public func canEvaluatePolicy(_ policy: LAPolicy, error: NSErrorPointer) -> Bool
}
