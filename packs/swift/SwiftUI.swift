// What the open copy of SwiftUI does not have yet, by the documented names.

public extension View {
    /// Shows a sheet over the view while the condition is true
    public func sheet<Content>(isPresented: Binding<Bool>, onDismiss: (() -> Void)? = nil, content: @escaping () -> Content) -> some View where Content: View
    /// Shows a sheet over the view for the item given, and closes it when there is none
    public func sheet<Item, Content>(item: Binding<Item?>, onDismiss: (() -> Void)? = nil, content: @escaping (Item) -> Content) -> some View where Item: Identifiable, Content: View
    /// Covers the whole screen with a view while the condition is true
    public func fullScreenCover<Content>(isPresented: Binding<Bool>, onDismiss: (() -> Void)? = nil, content: @escaping () -> Content) -> some View where Content: View
    /// Covers the whole screen with a view made for the item given
    public func fullScreenCover<Item, Content>(item: Binding<Item?>, onDismiss: (() -> Void)? = nil, content: @escaping (Item) -> Content) -> some View where Item: Identifiable, Content: View
    /// Shows a bubble next to the view while the condition is true
    public func popover<Content>(isPresented: Binding<Bool>, attachmentAnchor: PopoverAttachmentAnchor = .rect(.bounds), arrowEdge: Edge? = nil, content: @escaping () -> Content) -> some View where Content: View
    /// Shows a bubble next to the view for the item given
    public func popover<Item, Content>(item: Binding<Item?>, attachmentAnchor: PopoverAttachmentAnchor = .rect(.bounds), arrowEdge: Edge? = nil, content: @escaping (Item) -> Content) -> some View where Item: Identifiable, Content: View
    /// Shows a message with its buttons while the condition is true
    public func alert<A>(_ title: Text, isPresented: Binding<Bool>, actions: () -> A) -> some View where A: View
    /// Shows a message with its buttons and a longer text while the condition is true
    public func alert<A, M>(_ title: Text, isPresented: Binding<Bool>, actions: () -> A, message: () -> M) -> some View where A: View, M: View
    /// Shows a message about a value, with its buttons, while the condition is true
    public func alert<A, T>(_ title: Text, isPresented: Binding<Bool>, presenting data: T?, actions: (T) -> A) -> some View where A: View
    /// Shows a message about a value, with its buttons and a longer text, while the condition is true
    public func alert<A, M, T>(_ title: Text, isPresented: Binding<Bool>, presenting data: T?, actions: (T) -> A, message: (T) -> M) -> some View where A: View, M: View
    /// Shows the message of an error while the condition is true
    public func alert<E, A>(isPresented: Binding<Bool>, error: E?, actions: () -> A) -> some View where E: LocalizedError, A: View
    /// Shows an alert while the condition is true
    public func alert(isPresented: Binding<Bool>, content: () -> Alert) -> some View
    /// Shows an alert for the item given
    public func alert<Item>(item: Binding<Item?>, content: (Item) -> Alert) -> some View where Item: Identifiable
    /// Asks the user to confirm among several actions while the condition is true
    public func confirmationDialog<A>(_ title: Text, isPresented: Binding<Bool>, titleVisibility: Visibility = .automatic, actions: () -> A) -> some View where A: View
    /// Asks the user to confirm among several actions, with a message, while the condition is true
    public func confirmationDialog<A, M>(_ title: Text, isPresented: Binding<Bool>, titleVisibility: Visibility = .automatic, actions: () -> A, message: () -> M) -> some View where A: View, M: View
    /// Asks the user to confirm among several actions about a value
    public func confirmationDialog<A, T>(_ title: Text, isPresented: Binding<Bool>, titleVisibility: Visibility = .automatic, presenting data: T?, actions: (T) -> A) -> some View where A: View
    /// Shows a list of actions at the bottom of the screen while the condition is true
    public func actionSheet(isPresented: Binding<Bool>, content: () -> ActionSheet) -> some View
    /// Sets the title that the navigation bar or the window shows for this view
    public func navigationTitle(_ title: Text) -> some View
    /// Sets the second line under the title of the window or of the navigation bar
    public func navigationSubtitle(_ subtitle: Text) -> some View
    /// Sets the title of the navigation bar and how large it is
    public func navigationBarTitle(_ title: Text, displayMode: NavigationBarItem.TitleDisplayMode = .automatic) -> some View
    /// Chooses whether the title of the navigation bar is large or on one line
    public func navigationBarTitleDisplayMode(_ displayMode: NavigationBarItem.TitleDisplayMode) -> some View
    /// Hides the button that goes back to the view before
    public func navigationBarBackButtonHidden(_ hidesBackButton: Bool = true) -> some View
    /// Hides the navigation bar
    public func navigationBarHidden(_ hidden: Bool) -> some View
    /// Puts views at the two ends of the navigation bar
    public func navigationBarItems<L, T>(leading: L, trailing: T) -> some View where L: View, T: View
    /// Puts a view at the end of the navigation bar
    public func navigationBarItems<T>(trailing: T) -> some View where T: View
    /// Puts a view at the start of the navigation bar
    public func navigationBarItems<L>(leading: L) -> some View where L: View
    /// Says which view a navigation stack opens for each value of a type
    public func navigationDestination<D, C>(for data: D.Type, destination: @escaping (D) -> C) -> some View where D: Hashable, C: View
    /// Opens a view in the navigation stack while the condition is true
    public func navigationDestination<V>(isPresented: Binding<Bool>, destination: () -> V) -> some View where V: View
    /// Opens a view in the navigation stack for the item given
    public func navigationDestination<D, C>(item: Binding<D?>, destination: @escaping (D) -> C) -> some View where D: Hashable, C: View
    /// Sets how the columns of a split view share the space
    public func navigationSplitViewStyle<S>(_ style: S) -> some View where S: NavigationSplitViewStyle
    /// Sets the width of a column of a split view
    public func navigationSplitViewColumnWidth(_ width: CGFloat) -> some View
    /// Sets the least, usual and greatest width of a column of a split view
    public func navigationSplitViewColumnWidth(min: CGFloat? = nil, ideal: CGFloat, max: CGFloat? = nil) -> some View
    /// Sets the style of the navigation views inside
    public func navigationViewStyle<S>(_ style: S) -> some View where S: NavigationViewStyle
    /// Runs an action after the view is pressed for a while
    public func onLongPressGesture(minimumDuration: Double = 0.5, maximumDistance: CGFloat = 10, perform action: @escaping () -> Void, onPressingChanged: ((Bool) -> Void)? = nil) -> some View
    /// Runs an action when the user validates a text field
    public func onSubmit(of triggers: SubmitTriggers = .text, _ action: @escaping () -> Void) -> some View
    /// Runs an action when the pointer enters or leaves the view
    public func onHover(perform action: @escaping (Bool) -> Void) -> some View
    /// Runs an action as the pointer moves over the view
    public func onContinuousHover(coordinateSpace: CoordinateSpace = .local, perform action: @escaping (HoverPhase) -> Void) -> some View
    /// Runs an action when a key is pressed while the view has the focus
    public func onKeyPress(_ key: KeyEquivalent, action: @escaping () -> KeyPress.Result) -> some View
    /// Runs an action when the Escape key is pressed
    public func onExitCommand(perform action: (() -> Void)?) -> some View
    /// Runs an action when the Delete key or command is used
    public func onDeleteCommand(perform action: (() -> Void)?) -> some View
    /// Runs an action when an arrow key moves
    public func onMoveCommand(perform action: ((MoveCommandDirection) -> Void)?) -> some View
    /// Runs an action on what is pasted
    public func onPasteCommand(of supportedContentTypes: [UTType], perform payloadAction: @escaping ([NSItemProvider]) -> Void) -> some View
    /// Runs an action when another application hands on an activity
    public func onContinueUserActivity(_ activityType: String, perform action: @escaping (NSUserActivity) -> Void) -> some View
    /// Runs an action when the value read from the scroll position changes
    public func onScrollGeometryChange<T>(for type: T.Type, of transform: @escaping (ScrollGeometry) -> T, action: @escaping (T, T) -> Void) -> some View where T: Equatable
    /// Lets the view be dragged, with what it gives to where it is dropped
    public func onDrag(_ data: @escaping () -> NSItemProvider) -> some View
    /// Receives what is dropped on the view
    public func onDrop(of supportedContentTypes: [UTType], isTargeted: Binding<Bool>?, perform action: @escaping ([NSItemProvider]) -> Bool) -> some View
    /// Receives what is dropped on the view, handled by an object
    public func onDrop(of supportedContentTypes: [UTType], delegate: DropDelegate) -> some View
    /// Lets the view be dragged with a value
    public func draggable<T>(_ payload: @autoclosure @escaping () -> T) -> some View where T: Transferable
    /// Receives the values of a type dropped on the view
    public func dropDestination<T>(for payloadType: T.Type, action: @escaping ([T], CGPoint) -> Bool, isTargeted: @escaping (Bool) -> Void) -> some View where T: Transferable
    /// Sets the size of the controls inside
    public func controlSize(_ controlSize: ControlSize) -> some View
    /// Lets the user select the text, or not
    public func textSelection<S>(_ selectability: S) -> some View where S: TextSelectability
    /// Gives a keyboard shortcut to the control
    public func keyboardShortcut(_ key: KeyEquivalent, modifiers: EventModifiers = .command) -> some View
    /// Gives a keyboard shortcut to the control
    public func keyboardShortcut(_ shortcut: KeyboardShortcut?) -> some View
    /// Adds a search field bound to a text
    public func searchable(text: Binding<String>, placement: SearchFieldPlacement = .automatic, prompt: Text? = nil) -> some View
    /// Adds a search field bound to a text, that opens and closes with a condition
    public func searchable(text: Binding<String>, isPresented: Binding<Bool>, placement: SearchFieldPlacement = .automatic, prompt: Text? = nil) -> some View
    /// Runs an asynchronous action when the user pulls the list down
    public func refreshable(action: @escaping () async -> Void) -> some View
    /// Adds buttons that appear when a row is swiped
    public func swipeActions<T>(edge: HorizontalEdge = .trailing, allowsFullSwipe: Bool = true, content: () -> T) -> some View where T: View
    /// Sets the look of the lists inside
    public func listStyle<S>(_ style: S) -> some View where S: ListStyle
    /// Puts a view behind a row of a list
    public func listRowBackground<V>(_ view: V?) -> some View where V: View
    /// Shows or hides the lines around a row of a list
    public func listRowSeparator(_ visibility: Visibility, edges: VerticalEdge.Set = .all) -> some View
    /// Colours the lines around a row of a list
    public func listRowSeparatorTint(_ color: Color?, edges: VerticalEdge.Set = .all) -> some View
    /// Sets the space between the rows of a list
    public func listRowSpacing(_ spacing: CGFloat?) -> some View
    /// Shows or hides the lines around a section of a list
    public func listSectionSeparator(_ visibility: Visibility, edges: VerticalEdge.Set = .all) -> some View
    /// Sets the space between the sections of a list
    public func listSectionSpacing(_ spacing: CGFloat) -> some View
    /// Shows or hides what is behind the content of a scrolling view
    public func scrollContentBackground(_ visibility: Visibility) -> some View
    /// Chooses how scrolling closes the keyboard
    public func scrollDismissesKeyboard(_ mode: ScrollDismissesKeyboardMode) -> some View
    /// Shows or hides the scroll bars
    public func scrollIndicators(_ visibility: ScrollIndicatorVisibility, axes: Axis.Set = [.vertical, .horizontal]) -> some View
    /// Stops the scrolling views inside, or lets them scroll
    public func scrollDisabled(_ disabled: Bool) -> some View
    /// Lets the content of a scrolling view be drawn outside of it
    public func scrollClipDisabled(_ disabled: Bool = true) -> some View
    /// Binds the identifier of the view that is scrolled to
    public func scrollPosition(id: Binding<(some Hashable)?>, anchor: UnitPoint? = nil) -> some View
    /// Binds where a scrolling view is
    public func scrollPosition(_ position: Binding<ScrollPosition>, anchor: UnitPoint? = nil) -> some View
    /// Makes each view of a stack a place where scrolling may stop
    public func scrollTargetLayout(isEnabled: Bool = true) -> some View
    /// Chooses where scrolling stops
    public func scrollTargetBehavior(_ behavior: some ScrollTargetBehavior) -> some View
    /// Chooses which part of the content is shown first
    public func defaultScrollAnchor(_ anchor: UnitPoint?) -> some View
    /// Sets the look of the menus inside
    public func menuStyle<S>(_ style: S) -> some View where S: MenuStyle
    /// Shows or hides the arrow of a menu
    public func menuIndicator(_ visibility: Visibility) -> some View
    /// Keeps the items of a menu in the order written
    public func menuOrder(_ order: MenuOrder) -> some View
    /// Sets the look of the forms inside
    public func formStyle<S>(_ style: S) -> some View where S: FormStyle
    /// Sets the look of the date pickers inside
    public func datePickerStyle<S>(_ style: S) -> some View where S: DatePickerStyle
    /// Sets the look of the tab views inside
    public func tabViewStyle<S>(_ style: S) -> some View where S: TabViewStyle
    /// Sets the look of the tables inside
    public func tableStyle<S>(_ style: S) -> some View where S: TableStyle
    /// Sets the look of the disclosure groups inside
    public func disclosureGroupStyle<S>(_ style: S) -> some View where S: DisclosureGroupStyle
    /// Sets the look of the group boxes inside
    public func groupBoxStyle<S>(_ style: S) -> some View where S: GroupBoxStyle
    /// Sets the style of the dots under a paged view
    public func indexViewStyle<S>(_ style: S) -> some View where S: IndexViewStyle
    /// Gives the title and the image of a tab
    public func tabItem<V>(_ label: () -> V) -> some View where V: View
    /// Shows a count or a word on a tab or a row
    public func badge(_ count: Int) -> some View
    /// Shows a count or a word on a tab or a row
    public func badge(_ label: Text?) -> some View
    /// Gives the view the name that VoiceOver reads
    public func accessibilityLabel(_ label: Text) -> some View
    /// Gives the view the value that VoiceOver reads
    public func accessibilityValue(_ value: Text) -> some View
    /// Tells VoiceOver what the view does when it is used
    public func accessibilityHint(_ hint: Text) -> some View
    /// Gives the view the name that the tests of the interface look for
    public func accessibilityIdentifier(_ identifier: String) -> some View
    /// Adds an action for VoiceOver
    public func accessibilityAction(_ actionKind: AccessibilityActionKind = .default, _ handler: @escaping () -> Void) -> some View
    /// Adds an action with a name for VoiceOver
    public func accessibilityAction(named name: Text, _ handler: @escaping () -> Void) -> some View
    /// Lets VoiceOver raise and lower the value of the view
    public func accessibilityAdjustableAction(_ handler: @escaping (AccessibilityAdjustmentDirection) -> Void) -> some View
    /// Binds the focus of VoiceOver to a condition
    public func accessibilityFocused(_ condition: AccessibilityFocusState<Bool>.Binding) -> some View
    /// Chooses the keyboard shown for a text field
    public func keyboardType(_ type: UIKeyboardType) -> some View
    /// Says what a text field holds, so that the system can fill it
    public func textContentType(_ textContentType: UITextContentType?) -> some View
    /// Chooses which letters become capitals as the user types
    public func textInputAutocapitalization(_ autocapitalization: TextInputAutocapitalization?) -> some View
    /// Chooses which letters become capitals as the user types
    public func autocapitalization(_ style: UITextAutocapitalizationType) -> some View
    /// Makes the device vibrate or sound when a value changes
    public func sensoryFeedback<T>(_ feedback: SensoryFeedback, trigger: T) -> some View where T: Equatable
    /// Hides the bar with the time at the top of the screen
    public func statusBarHidden(_ hidden: Bool = true) -> some View
    /// Hides the bar with the time at the top of the screen
    public func statusBar(hidden: Bool) -> some View
    /// Hides the system bars laid over the view
    public func persistentSystemOverlays(_ visibility: Visibility) -> some View
    /// Opens the panel that chooses files to read
    public func fileImporter(isPresented: Binding<Bool>, allowedContentTypes: [UTType], onCompletion: @escaping (Result<URL, Error>) -> Void) -> some View
    /// Opens the panel that chooses one or several files to read
    public func fileImporter(isPresented: Binding<Bool>, allowedContentTypes: [UTType], allowsMultipleSelection: Bool, onCompletion: @escaping (Result<[URL], Error>) -> Void) -> some View
    /// Opens the panel that saves a document
    public func fileExporter<D>(isPresented: Binding<Bool>, document: D?, contentType: UTType, defaultFilename: String? = nil, onCompletion: @escaping (Result<URL, Error>) -> Void) -> some View where D: FileDocument
    /// Shows a file with Quick Look
    public func quickLookPreview(_ item: Binding<URL?>) -> some View
    /// Makes a cell of a grid as wide as several columns
    public func gridCellColumns(_ count: Int) -> some View
    /// Places the content inside a cell of a grid
    public func gridCellAnchor(_ anchor: UnitPoint) -> some View
    /// Chooses in which directions a cell of a grid does not ask for more space
    public func gridCellUnsizedAxes(_ axes: Axis.Set) -> some View
    /// Aligns a column of a grid
    public func gridColumnAlignment(_ guide: HorizontalAlignment) -> some View
    /// Sizes the view from the scrolling view or the window around it
    public func containerRelativeFrame(_ axes: Axis.Set, alignment: Alignment = .center) -> some View
    /// Sizes the view as a part of the scrolling view or the window around it
    public func containerRelativeFrame(_ axes: Axis.Set, count: Int, span: Int = 1, spacing: CGFloat, alignment: Alignment = .center) -> some View
    /// Draws the view on glass
    public func glassEffect(_ glass: Glass = .regular, in shape: some Shape = Capsule()) -> some View
    /// Sets the effect shown when the pointer is over the view
    public func hoverEffect(_ effect: HoverEffect = .automatic) -> some View
    /// Lets the view receive touches and clicks, or not
    public func allowsHitTesting(_ enabled: Bool) -> some View
    /// Shows a panel at the side of the view while the condition is true
    public func inspector<V>(isPresented: Binding<Bool>, content: () -> V) -> some View where V: View
    /// Sets the width of the panel at the side
    public func inspectorColumnWidth(_ width: CGFloat) -> some View
    /// Stops the row from being deleted, or lets it
    public func deleteDisabled(_ isDisabled: Bool) -> some View
    /// Stops the row from being moved, or lets it
    public func moveDisabled(_ isDisabled: Bool) -> some View
    /// Tells the system what the user is doing in the view, to hand it on
    public func userActivity(_ activityType: String, isActive: Bool = true, _ update: @escaping (NSUserActivity) -> Void) -> some View
    /// Sets the image of a dialog
    public func dialogIcon(_ icon: Image?) -> some View
    /// Opens the panel that picks photos and videos
    public func photosPicker(isPresented: Binding<Bool>, selection: Binding<[PhotosPickerItem]>, maxSelectionCount: Int? = nil, matching filter: PHPickerFilter? = nil) -> some View
}
public extension Text {
    /// Gives the text the name that VoiceOver reads
    public func accessibilityLabel(_ label: Text) -> Text
}
public extension DynamicViewContent {
    /// Runs an action when rows are removed by the user
    public func onDelete(perform action: ((IndexSet) -> Void)?) -> some DynamicViewContent
    /// Runs an action when rows are moved by the user
    public func onMove(perform action: ((IndexSet, Int) -> Void)?) -> some DynamicViewContent
    /// Runs an action when something is dropped between two rows
    public func onInsert(of supportedContentTypes: [UTType], perform action: @escaping (Int, [NSItemProvider]) -> Void) -> some DynamicViewContent
}
public extension Scene {
    /// Sets the look of the windows
    public func windowStyle<S>(_ style: S) -> some Scene where S: WindowStyle
    /// Sets the look of the bar at the top of the windows
    public func windowToolbarStyle<S>(_ style: S) -> some Scene where S: WindowToolbarStyle
    /// Chooses how the user may resize the windows
    public func windowResizability(_ resizability: WindowResizability) -> some Scene
    /// Sets the size of a window that opens for the first time
    public func defaultSize(_ size: CGSize) -> some Scene
    /// Sets the size of a window that opens for the first time
    public func defaultSize(width: CGFloat, height: CGFloat) -> some Scene
    /// Sets where a window opens for the first time
    public func defaultPosition(_ position: UnitPoint) -> some Scene
    /// Adds menus and their commands
    public func commands<Content>(content: () -> Content) -> some Scene where Content: Commands
    /// Takes away the commands that the system gives to these windows
    public func commandsRemoved() -> some Scene
    /// Chooses which outside events open this scene
    public func handlesExternalEvents(matching conditions: Set<String>) -> some Scene
    /// Runs an asynchronous action when the system wakes the application in the background
    public func backgroundTask<D, R>(_ task: BackgroundTask<D, R>, action: @escaping (D) async -> R) -> some Scene
    /// Sets the look of the menu bar items
    public func menuBarExtraStyle<S>(_ style: S) -> some Scene where S: MenuBarExtraStyle
}
public struct List<SelectionValue, Content>: View where SelectionValue: Hashable, Content: View {
    /// Shows rows one under the other, that scroll
    public init(content: () -> Content)
    /// Shows rows that scroll, some of which may be selected
    public init(selection: Binding<Set<SelectionValue>>?, content: () -> Content)
    /// Shows rows that scroll, one of which may be selected
    public init(selection: Binding<SelectionValue?>?, content: () -> Content)
    /// Shows a row for each element of a collection
    public init<Data, RowContent>(_ data: Data, rowContent: @escaping (Data.Element) -> RowContent) where Data: RandomAccessCollection, RowContent: View
    /// Shows a row for each element of a collection, known by a key path
    public init<Data, ID, RowContent>(_ data: Data, id: KeyPath<Data.Element, ID>, rowContent: @escaping (Data.Element) -> RowContent) where Data: RandomAccessCollection, ID: Hashable, RowContent: View
    /// Shows a row for each element of a collection, one of which may be selected
    public init<Data, RowContent>(_ data: Data, selection: Binding<SelectionValue?>?, rowContent: @escaping (Data.Element) -> RowContent) where Data: RandomAccessCollection, RowContent: View
    public var body: some View { get }
}
public struct Form<Content>: View where Content: View {
    /// Groups the controls of a page of settings
    public init(content: () -> Content)
    public var body: some View { get }
}
public struct ScrollView<Content>: View where Content: View {
    /// Shows a content larger than the screen, that scrolls
    public init(_ axes: Axis.Set = .vertical, content: () -> Content)
    /// Shows a content larger than the screen, that scrolls, with or without its bars
    public init(_ axes: Axis.Set = .vertical, showsIndicators: Bool = true, content: () -> Content)
    public var content: Content { get }
    public var body: some View { get }
}
public struct ScrollViewReader<Content>: View where Content: View {
    /// Gives the closure a way to scroll to one of the views inside
    public init(content: @escaping (ScrollViewProxy) -> Content)
    public var body: some View { get }
}
public struct ScrollViewProxy {
    /// Scrolls until the view with this identifier is seen
    public func scrollTo<ID>(_ id: ID, anchor: UnitPoint? = nil) where ID: Hashable
}
public struct ScrollPosition: Equatable, Sendable {
    /// Makes a scroll position for the identifiers of a type
    public init(idType: any Hashable.Type)
    /// Makes a scroll position at an edge
    public init(edge: Edge)
    /// Scrolls to the view with this identifier
    public mutating func scrollTo(id: some Hashable, anchor: UnitPoint? = nil)
    /// Scrolls to an edge
    public mutating func scrollTo(edge: Edge)
    /// Scrolls to a height
    public mutating func scrollTo(y: CGFloat)
    /// Scrolls to a point
    public mutating func scrollTo(point: CGPoint)
}
public struct ScrollGeometry: Equatable, Sendable {
    public var contentOffset: CGPoint { get }
    public var contentSize: CGSize { get }
    public var contentInsets: EdgeInsets { get }
    public var containerSize: CGSize { get }
    public var visibleRect: CGRect { get }
    public var bounds: CGRect { get }
}
public struct NavigationView<Content>: View where Content: View {
    /// Shows views that open one after the other, with a bar on top
    public init(content: () -> Content)
    public var body: some View { get }
}
public struct NavigationStack<Data, Root>: View where Root: View {
    /// Shows a first view and those opened over it
    public init(root: () -> Root)
    /// Shows a first view and those that a path lists over it
    public init(path: Binding<Data>, root: () -> Root)
    public var body: some View { get }
}
public struct NavigationPath: Equatable {
    /// Makes an empty path for a navigation stack
    public init()
    public var count: Int { get }
    public var isEmpty: Bool { get }
    /// Opens the view of a value over the others
    public mutating func append<V>(_ value: V) where V: Hashable
    /// Closes the last views of the stack
    public mutating func removeLast(_ k: Int = 1)
}
public struct NavigationLink<Label, Destination>: View where Label: View, Destination: View {
    /// Makes a row or a button that opens a view
    public init(destination: () -> Destination, label: () -> Label)
    /// Makes a row or a button that opens a view
    public init(destination: Destination, label: () -> Label)
    /// Makes a row or a button that opens the view of a value
    public init<P>(value: P?, label: () -> Label) where P: Hashable
    /// Makes a row or a button with a title that opens a view
    public init(_ title: String, destination: () -> Destination)
    /// Makes a row or a button with a title that opens a view
    public init(_ title: String, destination: Destination)
    /// Makes a row or a button with a title that opens the view of a value
    public init<P>(_ title: String, value: P?) where P: Hashable
    /// Opens a view when the condition becomes true
    public init(destination: Destination, isActive: Binding<Bool>, label: () -> Label)
    /// Opens a view when the selection takes the value of the tag
    public init<V>(destination: Destination, tag: V, selection: Binding<V?>, label: () -> Label) where V: Hashable
    public var body: some View { get }
}
public struct NavigationSplitView<Sidebar, Content, Detail>: View where Sidebar: View, Content: View, Detail: View {
    /// Shows a list at the side and the detail of what is chosen in it
    public init(sidebar: () -> Sidebar, detail: () -> Detail)
    /// Shows a list at the side, a second list and the detail of what is chosen
    public init(sidebar: () -> Sidebar, content: () -> Content, detail: () -> Detail)
    /// Shows a list at the side and a detail, with columns that a value opens and closes
    public init(columnVisibility: Binding<NavigationSplitViewVisibility>, sidebar: () -> Sidebar, detail: () -> Detail)
    /// Shows two lists and a detail, with columns that a value opens and closes
    public init(columnVisibility: Binding<NavigationSplitViewVisibility>, sidebar: () -> Sidebar, content: () -> Content, detail: () -> Detail)
    public var body: some View { get }
}
public struct NavigationSplitViewVisibility: Equatable, Hashable, Codable, Sendable {
    public static var automatic: NavigationSplitViewVisibility { get }
    public static var all: NavigationSplitViewVisibility { get }
    public static var doubleColumn: NavigationSplitViewVisibility { get }
    public static var detailOnly: NavigationSplitViewVisibility { get }
}
public struct NavigationBarItem: Sendable {
    public enum TitleDisplayMode { case automatic, inline, large }
}
public struct TabView<SelectionValue, Content>: View where SelectionValue: Hashable, Content: View {
    /// Shows one view at a time, chosen with tabs
    public init(content: () -> Content)
    /// Shows one view at a time, the one of the selected tag
    public init(selection: Binding<SelectionValue>?, content: () -> Content)
    public var body: some View { get }
}
public struct Tab<Value, Content, Label> {
    /// Makes a tab with a title and an image
    public init(_ title: String, systemImage: String, content: () -> Content)
    /// Makes a tab with a title, an image and the value that selects it
    public init(_ title: String, systemImage: String, value: Value, role: TabRole? = nil, content: () -> Content)
    /// Makes a tab with the value that selects it
    public init(value: Value, role: TabRole? = nil, content: () -> Content, label: () -> Label)
}
public struct LazyVStack<Content>: View where Content: View {
    /// Places views one under the other, made only when they are seen
    public init(alignment: HorizontalAlignment = .center, spacing: CGFloat? = nil, pinnedViews: PinnedScrollableViews = .init(), content: () -> Content)
    public var body: some View { get }
}
public struct LazyHStack<Content>: View where Content: View {
    /// Places views one beside the other, made only when they are seen
    public init(alignment: VerticalAlignment = .center, spacing: CGFloat? = nil, pinnedViews: PinnedScrollableViews = .init(), content: () -> Content)
    public var body: some View { get }
}
public struct LazyVGrid<Content>: View where Content: View {
    /// Places views in columns, made only when they are seen
    public init(columns: [GridItem], alignment: HorizontalAlignment = .center, spacing: CGFloat? = nil, pinnedViews: PinnedScrollableViews = .init(), content: () -> Content)
    public var body: some View { get }
}
public struct LazyHGrid<Content>: View where Content: View {
    /// Places views in rows that grow sideways, made only when they are seen
    public init(rows: [GridItem], alignment: VerticalAlignment = .center, spacing: CGFloat? = nil, pinnedViews: PinnedScrollableViews = .init(), content: () -> Content)
    public var body: some View { get }
}
public struct GridItem: Sendable {
    public enum Size { case fixed(CGFloat), flexible(minimum: CGFloat, maximum: CGFloat), adaptive(minimum: CGFloat, maximum: CGFloat) }
    /// Describes a column or a row of a lazy grid
    public init(_ size: GridItem.Size = .flexible(), spacing: CGFloat? = nil, alignment: Alignment? = nil)
}
public struct Grid<Content>: View where Content: View {
    /// Places views in rows and columns that line up
    public init(alignment: Alignment = .center, horizontalSpacing: CGFloat? = nil, verticalSpacing: CGFloat? = nil, content: () -> Content)
    public var body: some View { get }
}
public struct GridRow<Content>: View where Content: View {
    /// Makes a row of a grid
    public init(alignment: VerticalAlignment? = nil, content: () -> Content)
    public var body: some View { get }
}
public struct SecureField<Label>: View where Label: View {
    /// Makes a field for a password, that hides what is typed
    public init(_ title: String, text: Binding<String>)
    /// Makes a field for a password, that hides what is typed
    public init(_ title: String, text: Binding<String>, prompt: Text?)
    public var body: some View { get }
}
public struct TextEditor: View {
    /// Shows a text of several lines that can be changed
    public init(text: Binding<String>)
    public var body: some View { get }
}
public struct Slider<Label, ValueLabel>: View where Label: View, ValueLabel: View {
    /// Chooses a value between two bounds by sliding
    public init<V>(value: Binding<V>, in bounds: ClosedRange<V> = 0...1, onEditingChanged: @escaping (Bool) -> Void = { _ in }) where V: BinaryFloatingPoint
    /// Chooses a value between two bounds by sliding, step by step
    public init<V>(value: Binding<V>, in bounds: ClosedRange<V>, step: V.Stride = 1, onEditingChanged: @escaping (Bool) -> Void = { _ in }) where V: BinaryFloatingPoint
    /// Chooses a value between two bounds by sliding, step by step, with a label
    public init<V>(value: Binding<V>, in bounds: ClosedRange<V>, step: V.Stride = 1, label: () -> Label, onEditingChanged: @escaping (Bool) -> Void = { _ in }) where V: BinaryFloatingPoint
    /// Chooses a value between two bounds by sliding, with a label and what is shown at both ends
    public init<V>(value: Binding<V>, in bounds: ClosedRange<V>, label: () -> Label, minimumValueLabel: () -> ValueLabel, maximumValueLabel: () -> ValueLabel, onEditingChanged: @escaping (Bool) -> Void = { _ in }) where V: BinaryFloatingPoint
    public var body: some View { get }
}
public struct Stepper<Label>: View where Label: View {
    /// Raises and lowers a value with two buttons
    public init<V>(_ title: String, value: Binding<V>, step: V.Stride = 1) where V: Strideable
    /// Raises and lowers a value between two bounds with two buttons
    public init<V>(_ title: String, value: Binding<V>, in bounds: ClosedRange<V>, step: V.Stride = 1) where V: Strideable
    /// Raises and lowers a value between two bounds with two buttons and a label
    public init<V>(value: Binding<V>, in bounds: ClosedRange<V>, step: V.Stride = 1, label: () -> Label) where V: Strideable
    /// Runs an action for each of two buttons
    public init(_ title: String, onIncrement: (() -> Void)?, onDecrement: (() -> Void)?)
    public var body: some View { get }
}
public struct DatePicker<Label>: View where Label: View {
    /// Chooses a date, an hour or both
    public init(_ title: String, selection: Binding<Date>, displayedComponents: DatePickerComponents = [.hourAndMinute, .date])
    /// Chooses a date between two bounds
    public init(_ title: String, selection: Binding<Date>, in range: ClosedRange<Date>, displayedComponents: DatePickerComponents = [.hourAndMinute, .date])
    /// Chooses a date, an hour or both, with a label
    public init(selection: Binding<Date>, displayedComponents: DatePickerComponents = [.hourAndMinute, .date], label: () -> Label)
    public var body: some View { get }
}
public struct ColorPicker<Label>: View where Label: View {
    /// Chooses a colour
    public init(_ title: String, selection: Binding<Color>, supportsOpacity: Bool = true)
    /// Chooses a colour, with a label
    public init(selection: Binding<Color>, supportsOpacity: Bool = true, label: () -> Label)
    public var body: some View { get }
}
public struct ShareLink<Data, PreviewImage, PreviewIcon, Label>: View where Label: View {
    /// Makes a button that shares something with other applications
    public init(item: Data, subject: Text? = nil, message: Text? = nil)
    /// Makes a button that shares something with other applications, with a label
    public init(item: Data, subject: Text? = nil, message: Text? = nil, label: () -> Label)
    public var body: some View { get }
}
public struct Menu<Label, Content>: View where Label: View, Content: View {
    /// Makes a button that opens a list of actions
    public init(content: () -> Content, label: () -> Label)
    /// Makes a button with a title that opens a list of actions
    public init(_ title: String, content: () -> Content)
    /// Makes a button with a title and an image that opens a list of actions
    public init(_ title: String, systemImage: String, content: () -> Content)
    /// Makes a button that acts when it is pressed and opens a list of actions when it is held
    public init(content: () -> Content, label: () -> Label, primaryAction: @escaping () -> Void)
    public var body: some View { get }
}
public struct GroupBox<Label, Content>: View where Label: View, Content: View {
    /// Frames a content
    public init(content: () -> Content)
    /// Frames a content, with a title
    public init(_ title: String, content: () -> Content)
    /// Frames a content, with a label
    public init(content: () -> Content, label: () -> Label)
    /// Frames a content, with a label
    public init(label: Label, content: () -> Content)
    public var body: some View { get }
}
public struct DisclosureGroup<Label, Content>: View where Label: View, Content: View {
    /// Shows or hides a content when its title is pressed
    public init(_ title: String, content: @escaping () -> Content)
    /// Shows or hides a content when its label is pressed
    public init(content: @escaping () -> Content, label: () -> Label)
    /// Shows or hides a content, open while the condition is true
    public init(_ title: String, isExpanded: Binding<Bool>, content: @escaping () -> Content)
    /// Shows or hides a content, open while the condition is true
    public init(isExpanded: Binding<Bool>, content: @escaping () -> Content, label: () -> Label)
    public var body: some View { get }
}
public struct Table<Value, Rows, Columns>: View where Value: Identifiable {
    /// Shows a collection in rows and columns
    public init<Data>(_ data: Data, columns: () -> Columns) where Data: RandomAccessCollection
    /// Shows a collection in rows and columns, some rows of which may be selected
    public init<Data>(_ data: Data, selection: Binding<Set<Value.ID>>, columns: () -> Columns) where Data: RandomAccessCollection
    /// Shows a collection in rows and columns that the user may sort
    public init<Data, Sort>(_ data: Data, selection: Binding<Set<Value.ID>>, sortOrder: Binding<[Sort]>, columns: () -> Columns) where Data: RandomAccessCollection, Sort: SortComparator
    public var body: some View { get }
}
public struct TableColumn<RowValue, Sort, Content, Label> where RowValue: Identifiable, Content: View, Label: View {
    /// Makes a column of a table
    public init(_ title: String, content: @escaping (RowValue) -> Content)
    /// Makes a column of a table that sorts by a key path
    public init<V>(_ title: String, value: KeyPath<RowValue, V>, content: @escaping (RowValue) -> Content) where V: Comparable
    /// Makes a column of a table that shows the text at a key path
    public init(_ title: String, value: KeyPath<RowValue, String>)
    /// Sets the width of the column
    public func width(_ width: CGFloat? = nil) -> TableColumn<RowValue, Sort, Content, Label>
    /// Sets the least, usual and greatest width of the column
    public func width(min: CGFloat? = nil, ideal: CGFloat? = nil, max: CGFloat? = nil) -> TableColumn<RowValue, Sort, Content, Label>
}
public struct ContentUnavailableView<Label, Description, Actions>: View where Label: View, Description: View, Actions: View {
    /// Says that there is nothing to show, with an image and a reason
    public init(_ title: String, systemImage name: String, description: Text? = nil)
    /// Says that there is nothing to show, and what can be done
    public init(label: () -> Label, description: () -> Description = { EmptyView() }, actions: () -> Actions = { EmptyView() })
    public var body: some View { get }
}
public struct ControlGroup<Content>: View where Content: View {
    /// Groups the buttons that go together
    public init(content: () -> Content)
    public var body: some View { get }
}
public struct EditButton: View {
    /// Makes the button that starts and ends the editing of a list
    public init()
    public var body: some View { get }
}
public struct Alert {
    public struct Button {
        /// Makes a button of an alert
        public static func `default`(_ label: Text, action: (() -> Void)? = {}) -> Alert.Button
        /// Makes the button of an alert that gives up
        public static func cancel(_ label: Text, action: (() -> Void)? = {}) -> Alert.Button
        /// Makes the button of an alert that gives up
        public static func cancel(_ action: (() -> Void)? = {}) -> Alert.Button
        /// Makes the button of an alert that removes something
        public static func destructive(_ label: Text, action: (() -> Void)? = {}) -> Alert.Button
    }
    /// Makes an alert with one button
    public init(title: Text, message: Text? = nil, dismissButton: Alert.Button? = nil)
    /// Makes an alert with two buttons
    public init(title: Text, message: Text? = nil, primaryButton: Alert.Button, secondaryButton: Alert.Button)
}
public struct ActionSheet {
    public typealias Button = Alert.Button
    /// Makes a list of actions shown at the bottom of the screen
    public init(title: Text, message: Text? = nil, buttons: [ActionSheet.Button] = [.cancel()])
}
public struct DragGesture: Gesture {
    public struct Value: Equatable, Sendable {
        public var time: Date { get }
        public var location: CGPoint { get }
        public var startLocation: CGPoint { get }
        public var translation: CGSize { get }
        public var velocity: CGSize { get }
        public var predictedEndLocation: CGPoint { get }
        public var predictedEndTranslation: CGSize { get }
    }
    /// Follows a finger or the pointer once it has moved enough
    public init(minimumDistance: CGFloat = 10, coordinateSpace: CoordinateSpace = .local)
    /// Runs an action each time the finger or the pointer moves
    public func onChanged(_ action: @escaping (DragGesture.Value) -> Void) -> _ChangedGesture<DragGesture>
    /// Runs an action when the finger or the pointer is lifted
    public func onEnded(_ action: @escaping (DragGesture.Value) -> Void) -> _EndedGesture<DragGesture>
}
public struct MagnificationGesture: Gesture {
    /// Follows two fingers that move apart, as a scale
    public init(minimumScaleDelta: CGFloat = 0.01)
    /// Runs an action each time the scale changes
    public func onChanged(_ action: @escaping (CGFloat) -> Void) -> _ChangedGesture<MagnificationGesture>
    /// Runs an action when the fingers are lifted
    public func onEnded(_ action: @escaping (CGFloat) -> Void) -> _EndedGesture<MagnificationGesture>
}
public protocol Commands {
    associatedtype Body: Commands
    var body: Self.Body { get }
}
public struct CommandGroup<Content>: Commands where Content: View {
    /// Puts commands before those that the system gives
    public init(before group: CommandGroupPlacement, addition: () -> Content)
    /// Puts commands after those that the system gives
    public init(after group: CommandGroupPlacement, addition: () -> Content)
    /// Puts commands in the place of those that the system gives
    public init(replacing group: CommandGroupPlacement, addition: () -> Content)
}
public struct CommandMenu<Content>: Commands where Content: View {
    /// Adds a menu to the menu bar
    public init(_ name: String, content: () -> Content)
}
public struct KeyEquivalent: Hashable, Sendable {
    /// Names a key by its character
    public init(_ character: Character)
    public var character: Character { get }
}
public struct KeyboardShortcut: Hashable, Sendable {
    /// Describes a key pressed with others
    public init(_ key: KeyEquivalent, modifiers: EventModifiers = .command)
    public static var defaultAction: KeyboardShortcut { get }
    public static var cancelAction: KeyboardShortcut { get }
}
public struct KeyPress: Sendable {
    public enum Result { case handled, ignored }
    public var key: KeyEquivalent { get }
    public var characters: String { get }
    public var modifiers: EventModifiers { get }
}
public struct SensoryFeedback: Equatable, Sendable {
    /// Describes a vibration like that of two things that touch
    public static func impact(weight: SensoryFeedback.Weight = .medium, intensity: Double = 1.0) -> SensoryFeedback
    public struct Weight {}
}
public struct Window<Content>: Scene where Content: View {
    /// Declares the only window of its kind
    public init(_ title: String, id: String, content: () -> Content)
    public var body: some Scene { get }
}
public struct Settings<Content>: Scene where Content: View {
    /// Declares the settings window of an application of the Mac
    public init(content: () -> Content)
    public var body: some Scene { get }
}
public struct MenuBarExtra<Label, Content>: Scene where Label: View, Content: View {
    /// Puts an item in the menu bar of the Mac
    public init(_ title: String, systemImage: String, content: () -> Content)
    /// Puts an item in the menu bar of the Mac, with a label
    public init(content: () -> Content, label: () -> Label)
    /// Puts an item in the menu bar of the Mac, shown while the condition is true
    public init(isInserted: Binding<Bool>, content: () -> Content, label: () -> Label)
    public var body: some Scene { get }
}
public struct UIApplicationDelegateAdaptor<DelegateType> where DelegateType: NSObject {
    /// Gives an application written with SwiftUI a delegate of UIKit
    public init(_ delegateType: DelegateType.Type = DelegateType.self)
    public var wrappedValue: DelegateType { get }
}
public struct NSApplicationDelegateAdaptor<DelegateType> where DelegateType: NSObject {
    /// Gives an application written with SwiftUI a delegate of AppKit
    public init(_ delegateType: DelegateType.Type = DelegateType.self)
    public var wrappedValue: DelegateType { get }
}
public class UIHostingController<Content>: UIViewController where Content: View {
    /// Shows a view of SwiftUI in a screen of UIKit
    public init(rootView: Content)
    public var rootView: Content { get }
    /// Gives the size the view would take in the space proposed
    public func sizeThatFits(in size: CGSize) -> CGSize
}
public class NSHostingController<Content>: NSViewController where Content: View {
    /// Shows a view of SwiftUI in a screen of AppKit
    public init(rootView: Content)
    public var rootView: Content { get }
    /// Gives the size the view would take in the space proposed
    public func sizeThatFits(in size: CGSize) -> CGSize
}
public class NSHostingView<Content>: NSView where Content: View {
    /// Shows a view of SwiftUI in a view of AppKit
    public init(rootView: Content)
    public var rootView: Content { get }
}
public protocol UIViewRepresentable: View {
    associatedtype UIViewType: UIView
    associatedtype Coordinator = Void
    func makeUIView(context: Self.Context) -> Self.UIViewType
    func updateUIView(_ uiView: Self.UIViewType, context: Self.Context)
    func makeCoordinator() -> Self.Coordinator
    typealias Context = UIViewRepresentableContext<Self>
}
public struct UIViewRepresentableContext<Representable> where Representable: UIViewRepresentable {
    public var coordinator: Representable.Coordinator { get }
    public var transaction: Transaction { get }
    public var environment: EnvironmentValues { get }
}
public protocol UIViewControllerRepresentable: View {
    associatedtype UIViewControllerType: UIViewController
    associatedtype Coordinator = Void
    func makeUIViewController(context: Self.Context) -> Self.UIViewControllerType
    func updateUIViewController(_ uiViewController: Self.UIViewControllerType, context: Self.Context)
    func makeCoordinator() -> Self.Coordinator
    typealias Context = UIViewControllerRepresentableContext<Self>
}
public struct UIViewControllerRepresentableContext<Representable> where Representable: UIViewControllerRepresentable {
    public var coordinator: Representable.Coordinator { get }
    public var transaction: Transaction { get }
    public var environment: EnvironmentValues { get }
}
public protocol NSViewRepresentable: View {
    associatedtype NSViewType: NSView
    associatedtype Coordinator = Void
    func makeNSView(context: Self.Context) -> Self.NSViewType
    func updateNSView(_ nsView: Self.NSViewType, context: Self.Context)
    func makeCoordinator() -> Self.Coordinator
    typealias Context = NSViewRepresentableContext<Self>
}
public struct NSViewRepresentableContext<View> where View: NSViewRepresentable {
    public var coordinator: View.Coordinator { get }
    public var transaction: Transaction { get }
    public var environment: EnvironmentValues { get }
}
public protocol NSViewControllerRepresentable: View {
    associatedtype NSViewControllerType: NSViewController
    associatedtype Coordinator = Void
    func makeNSViewController(context: Self.Context) -> Self.NSViewControllerType
    func updateNSViewController(_ nsViewController: Self.NSViewControllerType, context: Self.Context)
    func makeCoordinator() -> Self.Coordinator
}
