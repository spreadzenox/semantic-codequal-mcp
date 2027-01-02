// What Apple's Foundation has and the open one does not, by the documented names.

public extension NotificationCenter {
    /// Calls a method of an object each time a notification is posted
    public func addObserver(_ observer: Any, selector aSelector: Selector, name aName: NSNotification.Name?, object anObject: Any?)
    /// Gives the notifications of a name as a stream of Combine
    public func publisher(for name: Notification.Name, object: AnyObject? = nil) -> NotificationCenter.Publisher
}
public struct NSRange {
    /// Makes an empty range at the start
    public init()
    /// Makes a range from its place and its length, counted in UTF-16 units
    public init(location: Int, length: Int)
    public var location: Int { get }
    public var length: Int { get }
}
public extension NSString {
    /// Measures the string drawn with attributes
    public func size(withAttributes attrs: [NSAttributedString.Key: Any]? = nil) -> CGSize
    /// Measures the string drawn in a space, over several lines if it is told
    public func boundingRect(with size: CGSize, options: NSStringDrawingOptions = [], attributes: [NSAttributedString.Key: Any]? = nil, context: NSStringDrawingContext?) -> CGRect
    /// Draws the string at a point
    public func draw(at point: CGPoint, withAttributes attrs: [NSAttributedString.Key: Any]? = nil)
    /// Draws the string in a rectangle
    public func draw(in rect: CGRect, withAttributes attrs: [NSAttributedString.Key: Any]? = nil)
}
public extension FileManager {
    /// Moves a file to the trash
    public func trashItem(at url: URL, resultingItemURL outResultingURL: AutoreleasingUnsafeMutablePointer<NSURL?>?) throws
    /// Finds the folder that a group of applications shares
    public func containerURL(forSecurityApplicationGroupIdentifier groupIdentifier: String) -> URL?
    /// Finds the folder of the application in iCloud
    public func url(forUbiquityContainerIdentifier containerIdentifier: String?) -> URL?
    /// Asks iCloud to bring a file to this device
    public func startDownloadingUbiquitousItem(at url: URL) throws
}
public class NSItemProvider: NSObject, NSCopying {
    /// Makes an empty holder for something dragged, pasted or shared
    public init()
    /// Holds an object to be dragged, pasted or shared
    public init(object: NSItemProviderWriting)
    /// Holds an object of a type to be dragged, pasted or shared
    public init(item: NSSecureCoding?, typeIdentifier: String?)
    /// Holds the content of a file to be dragged, pasted or shared
    public init?(contentsOf fileURL: URL!)
    public var registeredTypeIdentifiers: [String] { get }
    public var suggestedName: String? { get }
    /// Tells whether something of this type can be given
    public func hasItemConformingToTypeIdentifier(_ typeIdentifier: String) -> Bool
    /// Tells whether an object of this class can be given
    public func canLoadObject(ofClass aClass: NSItemProviderReading.Type) -> Bool
    /// Reads what is given as an object of a class, then calls a closure
    public func loadObject(ofClass aClass: NSItemProviderReading.Type, completionHandler: @escaping (NSItemProviderReading?, Error?) -> Void) -> Progress
    /// Reads what is given for a type, then calls a closure
    public func loadItem(forTypeIdentifier typeIdentifier: String, options: [AnyHashable: Any]? = nil, completionHandler: NSItemProvider.CompletionHandler? = nil)
    /// Reads the bytes given for a type, then calls a closure
    public func loadDataRepresentation(forTypeIdentifier typeIdentifier: String, completionHandler: @escaping (Data?, Error?) -> Void) -> Progress
    /// Copies what is given to a file for a while, then calls a closure
    public func loadFileRepresentation(forTypeIdentifier typeIdentifier: String, completionHandler: @escaping (URL?, Error?) -> Void) -> Progress
    /// Says how to make the bytes of a type when they are asked for
    public func registerDataRepresentation(forTypeIdentifier typeIdentifier: String, visibility: NSItemProviderRepresentationVisibility, loadHandler: @escaping (@escaping (Data?, Error?) -> Void) -> Progress?)
}
public class RelativeDateTimeFormatter: Formatter {
    /// Makes a formatter that writes a distance in time, such as "2 days ago"
    public init()
    /// Writes the time between two dates in words
    public func localizedString(for date: Date, relativeTo referenceDate: Date) -> String
    /// Writes an interval in words, as past or to come
    public func localizedString(fromTimeInterval timeInterval: TimeInterval) -> String
    /// Writes a number of days, months or hours in words, as past or to come
    public func localizedString(from dateComponents: DateComponents) -> String
}
public class MeasurementFormatter: Formatter {
    /// Makes a formatter that writes measures with their units
    public init()
    /// Writes a measure with its unit, as the user of this region does
    public func string<UnitType>(from measurement: Measurement<UnitType>) -> String where UnitType: Unit
}
public class ListFormatter: Formatter {
    /// Writes a list in words: "a, b and c"
    public static func localizedString(byJoining strings: [String]) -> String
}
public class DateComponentsFormatter: Formatter {
    /// Makes a formatter that writes durations
    public init()
    public var allowedUnits: NSCalendar.Unit { get }
    public var unitsStyle: DateComponentsFormatter.UnitsStyle { get }
    public enum UnitsStyle { case positional, abbreviated, short, full, spellOut, brief }
    /// Writes a duration in words or as hours and minutes
    public func string(from ti: TimeInterval) -> String?
    /// Writes a number of days, hours and minutes in words
    public func string(from components: DateComponents) -> String?
    /// Writes the time between two dates in words
    public func string(from startDate: Date, to endDate: Date) -> String?
}
public class NSUserActivity: NSObject {
    /// Describes what the user is doing, to hand it on or to search for it
    public init(activityType: String)
    public var activityType: String { get }
    public var title: String? { get }
    public var userInfo: [AnyHashable: Any]? { get }
    public var webpageURL: URL? { get }
    /// Adds values to what is handed on
    public func addUserInfoEntries(from otherDictionary: [AnyHashable: Any])
    /// Makes this activity the current one
    public func becomeCurrent()
    /// Says that this activity is no longer the current one
    public func resignCurrent()
    /// Ends the activity
    public func invalidate()
}
public class NSFileCoordinator: NSObject {
    /// Makes the object that reads and writes files shared with other programs in turn
    public init(filePresenter filePresenterOrNil: NSFilePresenter?)
    /// Reads a file while no other program writes it
    public func coordinate(readingItemAt url: URL, options: NSFileCoordinator.ReadingOptions = [], error outError: NSErrorPointer, byAccessor reader: (URL) -> Void)
    /// Writes a file while no other program uses it
    public func coordinate(writingItemAt url: URL, options: NSFileCoordinator.WritingOptions = [], error outError: NSErrorPointer, byAccessor writer: (URL) -> Void)
}
public class NSMetadataQuery: NSObject {
    /// Makes a search among the files that the system knows
    public init()
    /// Starts the search
    public func start() -> Bool
    /// Ends the search
    public func stop()
    /// Lets the results change
    public func enableUpdates()
    /// Keeps the results as they are
    public func disableUpdates()
    public var results: [Any] { get }
    public var resultCount: Int { get }
    /// Gives one result of the search
    public func result(at idx: Int) -> Any
}
public class NSUbiquitousKeyValueStore: NSObject {
    public class var `default`: NSUbiquitousKeyValueStore { get }
    /// Keeps a value under a key in iCloud
    public func set(_ anObject: Any?, forKey aKey: String)
    /// Reads from iCloud what is kept under a key
    public func object(forKey aKey: String) -> Any?
    /// Reads from iCloud the string kept under a key
    public func string(forKey aKey: String) -> String?
    /// Reads from iCloud the bytes kept under a key
    public func data(forKey aKey: String) -> Data?
    /// Reads from iCloud the Boolean kept under a key
    public func bool(forKey aKey: String) -> Bool
    /// Removes from iCloud what is kept under a key
    public func removeObject(forKey aKey: String)
    /// Writes what has changed and asks for what is new
    public func synchronize() -> Bool
}
public class UndoManager: NSObject {
    public var canUndo: Bool { get }
    public var canRedo: Bool { get }
    /// Takes back the last change
    public func undo()
    /// Makes again the change that was taken back
    public func redo()
    /// Says how to take back a change
    public func registerUndo<TargetType>(withTarget target: TargetType, handler: @escaping (TargetType) -> Void) where TargetType: AnyObject
    /// Names the change in the menu that takes it back
    public func setActionName(_ actionName: String)
    /// Starts a group of changes that are taken back together
    public func beginUndoGrouping()
    /// Ends a group of changes that are taken back together
    public func endUndoGrouping()
    /// Forgets the changes that can be taken back
    public func removeAllActions()
}
public class NSAppleScript: NSObject {
    /// Reads a script of AppleScript
    public init?(source: String)
    /// Runs the script
    public func executeAndReturnError(_ errorInfo: AutoreleasingUnsafeMutablePointer<NSDictionary?>?) -> NSAppleEventDescriptor
}
public class NSDataDetector: NSRegularExpression {
    /// Makes a detector of links, dates, addresses or telephone numbers in a text
    public init(types checkingTypes: NSTextCheckingTypes) throws
}
public class NSXPCConnection: NSObject {
    /// Makes a connection to a service of the application
    public init(serviceName: String)
    /// Makes a connection to a service of the system
    public init(machServiceName name: String, options: NSXPCConnection.Options = [])
    /// Starts the messages of the connection
    public func resume()
    /// Ends the connection
    public func invalidate()
    /// Gives the object of the other side, with a closure for its errors
    public func remoteObjectProxyWithErrorHandler(_ handler: @escaping (Error) -> Void) -> Any
}
public extension ProcessInfo {
    /// Asks the system not to sleep nor slow the program during a work
    public func beginActivity(options: ProcessInfo.ActivityOptions = [], reason: String) -> NSObjectProtocol
    /// Ends a work that kept the system awake
    public func endActivity(_ activity: NSObjectProtocol)
}
