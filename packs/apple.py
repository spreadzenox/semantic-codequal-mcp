"""Declarations of Apple's frameworks, as Swift sees them.

    apple.py SOURCES OUT

Apple publishes no sources of UIKit, AppKit and the others. The bindings of .NET for
iOS and macOS (MIT) name every selector with its types; the names that Swift gives
them follow from public rules (Swift Evolution SE-0005, "omit needless words"),
applied here. Called by `swift.py`; SOURCES is the `src` folder of dotnet/macios.
Nothing of it is run. The rules have exceptions that Apple writes by hand: a member
that none of them explains is missing, never wrong about its type.
"""

import re
import sys
from pathlib import Path

# What Swift itself describes better.
SKIP = {"foundation", "corefoundation", "objcruntime", "dispatch", "network", "security", "swiftui", "swiftuiintents"}
NAMES = {
    "uikit": "UIKit", "appkit": "AppKit", "webkit": "WebKit", "healthkit": "HealthKit", "coreanimation": "QuartzCore",
    "usernotifications": "UserNotifications", "avfoundation": "AVFoundation", "storekit": "StoreKit", "mapkit": "MapKit",
    "corelocation": "CoreLocation", "coredata": "CoreData", "cloudkit": "CloudKit", "photos": "Photos", "photosui": "PhotosUI",
    "vision": "Vision", "coreml": "CoreML", "safariservices": "SafariServices", "messageui": "MessageUI",
    "authenticationservices": "AuthenticationServices", "localauthentication": "LocalAuthentication", "avkit": "AVKit",
    "watchconnectivity": "WatchConnectivity", "corebluetooth": "CoreBluetooth", "coremotion": "CoreMotion",
    "coreimage": "CoreImage", "eventkit": "EventKit", "eventkitui": "EventKitUI", "contacts": "Contacts", "contactsui": "ContactsUI",
    "gamekit": "GameKit", "spritekit": "SpriteKit", "scenekit": "SceneKit", "metal": "Metal", "metalkit": "MetalKit",
    "mediaplayer": "MediaPlayer", "speech": "Speech", "naturallanguage": "NaturalLanguage", "passkit": "PassKit",
    "backgroundtasks": "BackgroundTasks", "callkit": "CallKit", "uniformtypeidentifiers": "UniformTypeIdentifiers",
    "quicklook": "QuickLook", "pdfkit": "PDFKit", "coretelephony": "CoreTelephony", "social": "Social", "arkit": "ARKit",
    "usernotificationsui": "UserNotificationsUI", "homekit": "HomeKit", "gameplaykit": "GameplayKit", "javascriptcore": "JavaScriptCore",
    "corespotlight": "CoreSpotlight", "quicklookthumbnailing": "QuickLookThumbnailing", "linkpresentation": "LinkPresentation",
}
TYPES = {
    "void": "Void", "bool": "Bool", "nint": "Int", "nuint": "Int", "int": "Int32", "uint": "UInt32", "long": "Int64", "ulong": "UInt64",
    "short": "Int16", "ushort": "UInt16", "byte": "UInt8", "sbyte": "Int8", "float": "Float", "double": "Double", "nfloat": "CGFloat",
    "string": "String", "NSString": "String", "NSDate": "Date", "NSUrl": "URL", "NSUrlRequest": "URLRequest", "NSData": "Data",
    "NSIndexPath": "IndexPath", "NSIndexSet": "IndexSet", "NSUuid": "UUID", "NSError": "Error", "NSDictionary": "[AnyHashable: Any]",
    "NSArray": "[Any]", "NSSet": "Set<AnyHashable>", "NSObject": "Any", "INSObjectProtocol": "NSObjectProtocol", "Class": "AnyClass",
    "IntPtr": "UnsafeMutableRawPointer", "NativeHandle": "UnsafeMutableRawPointer", "NSLocale": "Locale", "NSTimeZone": "TimeZone",
    "NSCalendar": "Calendar", "NSDateComponents": "DateComponents", "NSUrlComponents": "URLComponents", "NSNotification": "Notification",
    "NSDateInterval": "DateInterval", "NSCharacterSet": "CharacterSet", "NSUrlSession": "URLSession", "NSUserDefaults": "UserDefaults",
    "NSBundle": "Bundle", "NSFileManager": "FileManager", "NSNotificationCenter": "NotificationCenter", "NSOperationQueue": "OperationQueue",
    "NSOperation": "Operation", "NSUrlResponse": "URLResponse", "NSUrlCredential": "URLCredential", "NSProgress": "Progress",
    "NSUrlAuthenticationChallenge": "URLAuthenticationChallenge", "NSTimer": "Timer", "NSRunLoop": "RunLoop", "NSUnit": "Unit",
    "NSInputStream": "InputStream", "NSOutputStream": "OutputStream", "NSFormatter": "Formatter", "NSNumberFormatter": "NumberFormatter",
    "NSDateFormatter": "DateFormatter", "NSUndoManager": "UndoManager", "NSPersonNameComponents": "PersonNameComponents",
    "Selector": "Selector", "NSUrlSessionConfiguration": "URLSessionConfiguration", "DispatchQueue": "DispatchQueue",
}
# What Apple names by hand and people use: the type of C#, the name of Swift.
HOMES = {
    "UILayoutConstraintAxis": ("NSLayoutConstraint", "Axis"), "NSLayoutAttribute": ("NSLayoutConstraint", "Attribute"),
    "NSLayoutRelation": ("NSLayoutConstraint", "Relation"), "NSUserInterfaceLayoutOrientation": ("NSUserInterfaceLayoutOrientation", ""),
}
# The selector, then the name and the labels of Swift.
SELECTORS = dict(line.split() for line in """
viewWithTag: viewWithTag(_)
canOpenURL: canOpenURL(_)
popToRootViewControllerAnimated: popToRootViewController(animated)
popViewControllerAnimated: popViewController(animated)
popToViewController:animated: popToViewController(_,animated)
setTitleColor:forState: setTitleColor(_,for)
setTitleShadowColor:forState: setTitleShadowColor(_,for)
imageWithTintColor: withTintColor(_)
imageWithTintColor:renderingMode: withTintColor(_,renderingMode)
addAction:forControlEvents: addAction(_,for)
removeAction:forControlEvents: removeAction(_,for)
snapshotViewAfterScreenUpdates: snapshotView(afterScreenUpdates)
applySnapshot:animatingDifferences: apply(_,animatingDifferences)
applySnapshot:animatingDifferences:completion: apply(_,animatingDifferences,completion)
applySnapshotUsingReloadData: applySnapshotUsingReloadData(_)
applySnapshotUsingReloadData:completion: applySnapshotUsingReloadData(_,completion)
bestMatchFromAppearancesWithNames: bestMatch(from)
appendBezierPathWithRect: appendRect(_)
appendBezierPathWithOvalInRect: appendOval(in)
appendBezierPathWithRoundedRect:xRadius:yRadius: appendRoundedRect(_,xRadius,yRadius)
appendBezierPathWithArcFromPoint:toPoint:radius: appendArc(from,to,radius)
appendBezierPathWithArcWithCenter:radius:startAngle:endAngle: appendArc(withCenter,radius,startAngle,endAngle)
appendBezierPathWithArcWithCenter:radius:startAngle:endAngle:clockwise: appendArc(withCenter,radius,startAngle,endAngle,clockwise)
CGImageForProposedRect:context:hints: cgImage(forProposedRect,context,hints)
popUpMenuPositioningItem:atLocation:inView: popUp(positioning,at,in)
popUpContextMenu:withEvent:forView: popUpContextMenu(_,with,for)
showRelativeToRect:ofView:preferredEdge: show(relativeTo,of,preferredEdge)
removeStatusItem: removeStatusItem(_)
addTableColumn: addTableColumn(_)
removeTableColumn: removeTableColumn(_)
scrollRowToVisible: scrollRowToVisible(_)
scrollColumnToVisible: scrollColumnToVisible(_)
addTrackingArea: addTrackingArea(_)
removeTrackingArea: removeTrackingArea(_)
setFrameSize: setFrameSize(_)
registerForDraggedTypes: registerForDraggedTypes(_)
setContentSize: setContentSize(_)
convertRectToScreen: convertToScreen(_)
convertRectFromScreen: convertFromScreen(_)
convertPointToScreen: convertPoint(toScreen)
convertPointFromScreen: convertPoint(fromScreen)
makeFirstResponder: makeFirstResponder(_)
standardWindowButton: standardWindowButton(_)
activateFileViewerSelectingURLs: activateFileViewerSelecting(_)
URLForApplicationToOpenURL: urlForApplication(toOpen)
executeFetchRequest: fetch(_)
performBlock: perform(_)
performBlockAndWait: performAndWait(_)
evaluatePolicy:localizedReason:reply: evaluatePolicy(_,localizedReason,reply)
loadHTMLString:baseURL: loadHTMLString(_,baseURL)
loadFileURL:allowingReadAccessToURL: loadFileURL(_,allowingReadAccessTo)
fetchRecordWithID:completionHandler: fetch(withRecordID,completionHandler)
verticalGroupWithLayoutSize:subitems: vertical(layoutSize,subitems)
verticalGroupWithLayoutSize:subitem:count: vertical(layoutSize,subitem,count)
verticalGroupWithLayoutSize:repeatingSubitem:count: vertical(layoutSize,repeatingSubitem,count)
horizontalGroupWithLayoutSize:subitems: horizontal(layoutSize,subitems)
horizontalGroupWithLayoutSize:subitem:count: horizontal(layoutSize,subitem,count)
horizontalGroupWithLayoutSize:repeatingSubitem:count: horizontal(layoutSize,repeatingSubitem,count)
customGroupWithLayoutSize:itemProvider: custom(layoutSize,itemProvider)
notFilterOfSubfilter: not(_)
anyFilterMatchingSubfilters: any(of)
allFilterMatchingSubfilters: all(of)
""".split("\n") if line)
PREPOSITIONS = set("above after along alongside as at before below by following for from given in including inside into matching of on passing preceding since to until using via when with within".split())
WORD = re.compile(r"[A-Z]+(?=[A-Z][a-z])|[A-Z]?[a-z]+|[A-Z]+|\d+")
RESERVED = set("default for in is as self init return switch case where while repeat do else if func let var class struct enum protocol extension import static true false nil operator public private internal subscript throw try catch guard".split())


def words(name):
    return WORD.findall(name)


def lower(name):
    """`URLString` -> `urlString`, `URLsForApplications` -> `urlsForApplications`"""
    several = re.match(r"[A-Z]{2,}s(?=[A-Z]|$)", name)
    first = [several[0]] if several else words(name)[:1]
    if not first:
        return name
    return first[0].lower() + name[len(first[0]) :]


def quoted(name):
    return f"`{name}`" if name in RESERVED else name


def tail(name, kind):
    """`name` without the words that only repeat its type: `atIndexPath`, `IndexPath`."""
    own = words(name)
    of = words(kind)
    if not own or not of or "".join(own) != name:
        return name
    best = 0
    for size in range(1, min(len(own), len(of)) + 1):
        a = "".join(own[-size:]).lower()
        b = "".join(of[-size:]).lower()
        if a == b or a == b + "s":
            best = size
    return "".join(own[: len(own) - best])


class Frame:
    def __init__(self, module):
        self.module = module
        self.types, self.enums, self.closures = {}, {}, {}


def chosen(text, mac):
    """One branch of each `#if`: that of the platform, or the first."""
    out, stack = [], []
    for line in text.split("\n"):
        word = re.match(r"\s*#\s*(if|elif|else|endif)\b(.*)", line)
        if not word:
            if all(state[0] for state in stack):
                out.append(line)
            continue
        kind, test = word[1], word[2].strip()
        known = {"MONOMAC": mac, "!MONOMAC": not mac, "false": False}.get(test, True)
        if kind == "if":
            stack.append([known, known])
        elif kind == "endif":
            stack and stack.pop()
        elif stack:
            take = not stack[-1][1] and (kind == "else" or known)
            stack[-1] = [take, stack[-1][1] or take]
    return "\n".join(out)


def cleaned(text, mac=False):
    text = chosen(text, mac)
    # What a string holds is no comment, and the other way round.
    text = re.sub(r'"""(?:.|\n)*?"""|("(?:\\.|[^"\\\n])*")|//[^\n]*|/\*(?:.|\n)*?\*/', lambda m: m[1] or ('""' if m[0][0] == '"' else ""), text)
    return "\n".join(line for line in text.split("\n") if not line.lstrip().startswith("#"))


def balanced(text, at, opening, closing):
    """Where the bracket opened at `at` ends."""
    depth, i, size = 0, at, len(text)
    while i < size:
        c = text[i]
        if c == '"':
            i += 1
            while i < size and text[i] != '"':
                i += 2 if text[i] == "\\" else 1
        elif c == opening:
            depth += 1
        elif c == closing:
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return size


def items(text):
    """(attributes, head, body) of each declaration."""
    i, size, attributes = 0, len(text), []
    while i < size:
        c = text[i]
        if c.isspace() or c == ";" or c == "}":
            i += 1
        elif c == "[":
            end = balanced(text, i, "[", "]")
            attributes.append(text[i + 1 : end])
            i = end + 1
        else:
            j, depth = i, 0
            while j < size and (depth or text[j] not in ";{"):
                depth += text[j] in "(["
                depth -= text[j] in ")]"
                j += 1
            head = " ".join(text[i:j].split())
            if j < size and text[j] == "{":
                end = balanced(text, j, "{", "}")
                yield attributes, head, text[j + 1 : end]
                i = end + 1
            else:
                yield attributes, head, None
                i = j + 1
            attributes = []


def split(text):
    out, depth, start = [], 0, 0
    for i, c in enumerate(text):
        depth += c in "<([{"
        depth -= c in ">)]}"
        if c == "," and depth == 0:
            out.append(text[start:i].strip())
            start = i + 1
    out.append(text[start:].strip())
    return [o for o in out if o]


def has(attributes, word):
    return any(re.search(rf"(?:^|,|\s){word}\b", re.sub(r'"[^"]*"|\([^()]*\)', "", a)) for a in attributes)


def exported(attributes):
    for a in attributes:
        found = re.search(r'\bExport\s*\(\s*"([^"]+)"', a)
        if found:
            return found[1]
    return None


class Writer:
    def __init__(self, frames):
        self.frames = frames
        self.classes = {name: f for f in frames for name in f.types}
        self.enums = {name: f for f in frames for name in f.enums}
        self.closures = {name: c for f in frames for name, c in f.closures.items()}
        self.homes = {}
        for frame in frames:
            for name in frame.enums:
                self.homes[name] = self.home(name, frame)

    def home(self, name, frame):
        """`UIViewContentMode` is `UIView.ContentMode`."""
        if name in HOMES and HOMES[name][0] in self.classes:
            return HOMES[name] if HOMES[name][1] else (None, name)
        best = ""
        for size in range(1, len(words(name))):
            head = "".join(words(name)[:size])
            if head in frame.types and name.startswith(head) and not frame.types[head]["protocol"]:
                best = head
        rest = name[len(best) :]
        if best and rest and rest[0].isupper() and rest != "Type":
            return best, rest
        return None, name

    def named(self, kind):
        """A type of C# in the words of Swift."""
        kind = kind.strip().replace("global::", "").replace("[,]", "[][]")
        kind = re.sub(r"^(?:ref|out|in|params|new)\s+", "", kind)
        if kind.endswith("[]") or kind.endswith("[ ]"):
            return f"[{self.named(kind[: kind.rindex('[')])}]"
        if kind.endswith("?"):
            return self.named(kind[:-1]) + "?"
        kind = re.sub(r"^(?:[A-Za-z]+\.)+(?=[A-Z])", "", kind)
        generic = re.match(r"(\w+)\s*<(.*)>$", kind)
        if generic:
            name, args = generic[1], [self.named(a) for a in split(generic[2])]
            if name == "Action":
                return f"({', '.join(args)}) -> Void"
            if name == "Func":
                return f"({', '.join(args[:-1])}) -> {args[-1]}"
            if name == "NSDictionary" and len(args) == 2:
                key = "AnyHashable" if args[0] in ("Any", "NSObject") else args[0]
                return f"[{key}: {args[1]}]"
            if name == "NSSet":
                return f"Set<{args[0]}>"
            if name == "NSArray":
                return f"[{args[0]}]"
            return name
        if kind == "Action":
            return "() -> Void"
        if kind in self.closures:
            ret, params = self.closures[kind]
            return f"({', '.join(self.typed(p)[0] for p in params)}) -> {self.named(ret)}"
        if kind in TYPES:
            return TYPES[kind]
        if kind in self.homes:
            home, rest = self.homes[kind]
            return f"{home}.{rest}" if home else rest
        # `IUITableViewDelegate` is the protocol.
        if kind.startswith("I") and kind[1:] in self.classes:
            return kind[1:]
        return kind

    def typed(self, param):
        """The type and the name of a parameter."""
        null = "NullAllowed" in param
        # `[BindAs (typeof (Kind []))] NSNumber [] values`
        while param.lstrip().startswith("["):
            param = param[balanced(param, param.index("["), "[", "]") + 1 :].lstrip()
        param = re.sub(r"\[[A-Z][^\[\]]*\]\s*", "", param).split("=")[0].strip()
        if " " not in param:
            return "Any", param
        kind, name = param.rsplit(" ", 1)
        out = self.named(kind)
        if null and not out.endswith("?"):
            out = f"({out})?" if "->" in out else out + "?"
        elif "->" in out and not out.endswith("?"):
            out = f"@escaping {out}"
        return out, name.lstrip("@")

    def words_of(self, kind):
        """The type that a name may repeat: `[IndexPath]`, `UIView?`."""
        kind = kind.replace("@escaping ", "").strip("()?[]").split("<")[0].replace(".", "")
        return {"Selector": "Selector", "AnyClass": "Class", "String": "String", "Any": "Object", "Int": "Index"}.get(kind, kind)

    def method(self, owner, selector, kinds, ret, static, properties):
        """The name of a method and those of its arguments."""
        if selector in SELECTORS:
            name, labels = SELECTORS[selector].rstrip(")").split("(")
            return name, labels.split(",")
        parts = selector.split(":")[: len(kinds)] if kinds else [selector]
        first = parts[0]
        making = first.startswith("init") and (len(first) == 4 or first[4].isupper())
        own = "".join(words(owner)[1:]) if owner[:1].isupper() and len(words(owner)) > 1 else owner
        # `NSLayoutConstraint.constraintWithItem`
        ends = ["".join(words(own)[i:]) for i in range(len(words(own)))]
        own = next((e for e in ends if re.match(rf"{re.escape(lower(e))}(?:[A-Z]|$)", first)), own) if ret == owner else own
        if making:
            rest = first[4:]
            rest = rest[4:] if rest.startswith("With") and len(rest) > 4 else rest
            labels = [tail(rest, self.words_of(kinds[0])) or rest if kinds else rest]
            name = "init"
        elif static and ret == owner and kinds and own and lower(own) != first and re.match(rf"{re.escape(lower(own))}(?:With)?[A-Z]", first):
            # `+imageNamed:` makes one.
            rest = first[len(own) :]
            rest = rest[4:] if rest.startswith("With") and len(rest) > 4 else rest
            labels, name = [tail(rest, self.words_of(kinds[0])) or rest], "init"
        else:
            if ret == owner and kinds and re.match(rf"{re.escape(lower(own))}(?:By)?[A-Z]", first):
                # `-colorWithAlphaComponent:`, `-imageByApplyingX:`
                first = first[len(own) :]
                first = lower(first[2:] if first.startswith("By") else first)
            name, label = first, ""
            if kinds:
                own_words = words(first)
                at = [i for i, w in enumerate(own_words) if i > 0 and w.lower() in PREPOSITIONS and w[0].isupper()]
                anchor = re.match(r"constraint((?:Equal|GreaterThan|LessThan)\w+)$", first)
                if anchor:
                    name, label = "constraint", tail(anchor[1], self.words_of(kinds[0]).replace("Dimension", "Anchor"))
                elif at and "".join(own_words) == first:
                    cut = at[-1]
                    name, label = "".join(own_words[:cut]), "".join(own_words[cut:])
                    label = tail(label, self.words_of(kinds[0]))
                elif own_words[-1] == "Animated" and len(own_words) > 1 and kinds[0] == "Bool":
                    name, label = "".join(own_words[:-1]), "Animated"
                # `systemFontOfSize:` of a font stays `systemFont(ofSize:)`: only what is asked of an object forgets its type.
                own_tail = name if static else tail(name, owner)
                short = own_tail if label else tail(name, self.words_of(kinds[0]))
                last = name[len(short) :]
                kept = lower(last) + "s" in properties or lower(last) in properties
                if short and not kept and words(short)[-1].lower() not in PREPOSITIONS | {"set", "get", "make", "add" if len(words(last)) < 1 else "set"}:
                    name = short
            elif not static and tail(name, owner) and words(tail(name, owner))[-1].lower() not in ("first", "next", "entire", "all"):
                # `closePath`, `makeKeyWindow`, `removeFromParentViewController`; not `becomeFirstResponder`.
                name = tail(name, owner)
            labels = [label]
        for part, kind in zip(parts[1:], kinds[1:]):
            labels.append(tail(part, self.words_of(kind)) or part)
        return lower(name) if name[:1].isupper() else name, [lower(l) if l else "_" for l in labels]

    def members(self, info, frame, out):
        owner = info["name"]
        rows = list(items(info["body"]))
        properties = {exported(a) for a, head, body in rows if "(" not in head and exported(a)}
        # `[Wrap ("WeakDelegate")] IDelegate Delegate`: the type that the weak one hides.
        wraps = {}
        for a, head, body in rows:
            of = next((m[1] for x in a for m in [re.search(r'\bWrap\s*\(\s*"(\w+)"', x)] if m), None)
            if of and "(" not in head and " " in head:
                wraps[of] = head.rsplit(" ", 1)[0]
        seen = set()

        def add(line):
            if line not in seen:
                seen.add(line)
                out.append("    " + line)

        for attributes, head, body in rows:
            selector = exported(attributes)
            field = next((m[1] for a in attributes for m in [re.search(r'\bField\s*\(\s*"([^"]+)"', a)] if m), None)
            static = has(attributes, "Static")
            words_ = "static " if static else ""
            head = re.sub(r"^(?:new|unsafe|static|public|partial|virtual|abstract|internal|protected|\s)+", "", head)
            null = has(attributes, "NullAllowed")
            if field and "(" not in head and " " in head:
                continue
            if not selector:
                continue
            found = re.match(r"(.+?)\s+(@?\w+)\s*\((.*)\)$", head)
            if found and body is None:
                ret, given = self.named(found[1]), split(found[3])
                # The error that is handed back is thrown.
                fails = bool(given) and re.search(r"\bout\s+NSError", given[-1]) is not None and ":" in selector
                if fails:
                    given.pop()
                    pieces = selector.split(":")[:-1]
                    last = re.sub(r"(?:AndReturn|With)?Error$|^error$", "", pieces[-1])
                    selector = ":".join(pieces[:-1] + ([last] if last else [])) + (":" if given and not last else "")
                kinds = [self.typed(p) for p in given]
                # The fonts are made by functions kept inside, which give an address.
                if found[2] == "Constructor" or static and owner in ("UIFont", "NSFont") and ret == "UnsafeMutableRawPointer":
                    ret = owner
                name, labels = self.method(owner, selector, [k[0] for k in kinds], ret, static, properties)
                if null and ret != "Void" and name != "init":
                    ret = f"({ret})?" if "->" in ret else ret + "?"
                params = []
                for (kind, inner), label in zip(kinds, labels):
                    inner = re.sub(r"\W", "", inner) or "value"
                    given = ""
                    if kind.endswith("?") and "->" in kind and inner == re.sub(r"\W", "", kinds[-1][1]):
                        given = " = nil"
                    elif label == "options" and re.search(r"Options$", kind):
                        given = " = []"
                    params.append(f"{label if label != inner else ''} {quoted(inner)}: {kind}{given}".strip())
                if name == "init":
                    add(f"public init({', '.join(params)})")
                    continue
                arrow = "" if ret == "Void" or fails and ret == "Bool" else f" -> {ret}"
                arrow = " throws" + arrow if fails else arrow
                add(f"public {words_}func {quoted(name)}({', '.join(params)}){arrow}")
                # The same, awaited: what the closure gets is what it gives.
                if kinds and ret == "Void" and re.search(r"(?:completion|reply|handler)", kinds[-1][1] + selector.split(":")[-2 if ":" in selector else -1], re.I) and "->" in kinds[-1][0]:
                    inside = re.match(r"\(?(?:@escaping )?\((.*)\) -> ", kinds[-1][0])
                    gets = [g for g in split(inside[1])] if inside else []
                    fails = any(g.rstrip("?") == "Error" for g in gets)
                    gets = [g.rstrip("?") if fails else g for g in gets if g.rstrip("?") != "Error"]
                    gives = f" -> {gets[0] if len(gets) == 1 else '(' + ', '.join(gets) + ')'}" if gets else ""
                    if len(params) == 1:
                        name = tail(name.removesuffix("With"), "CompletionHandler") or name
                        name = lower(name[3:]) if name.startswith("get") and name[3:4].isupper() else name
                    add(f"public {words_}func {quoted(name)}({', '.join(params[:-1])}) async{' throws' if fails else ''}{gives}")
                continue
            if body is None or "(" in head or " " not in head:
                continue
            kind = self.named(wraps.get(head.rsplit(" ", 1)[1], head.rsplit(" ", 1)[0]))
            getter = re.search(r'\[Bind\s*\(\s*"([^"]+)"\s*\)\s*\]\s*get', body)
            name = getter[1] if getter else selector
            if len(words(name)[0]) > 1 and words(name)[0].isupper():
                name = lower(name)
            if static and kind.rstrip("?") == owner:
                name = tail(name, owner) or name
            if null and not kind.endswith("?"):
                kind = f"({kind})?" if "->" in kind else kind + "?"
            add(f"public {words_}var {quoted(name)}: {kind} {{ get }}")

    def write(self, frame):
        nested = {}
        for name, (flags, cases) in sorted(frame.enums.items()):
            home, rest = self.homes[name]
            nested.setdefault(home, []).append((name, rest, flags, cases))
        out, free = [], [h for h in nested if h and h not in frame.types]

        def enumeration(rest, flags, cases, pad):
            if flags:
                out.append(f"{pad}public struct {rest}: OptionSet {{")
                out.append(f"{pad}    public init(rawValue: Int)")
                out.extend(f"{pad}    public static var {quoted(lower(c))}: {rest} {{ get }}" for c in cases if c != "None")
            else:
                out.append(f"{pad}public enum {rest}: Int {{")
                out.extend(f"{pad}    case {quoted(lower(c))}" for c in cases)
            out.append(f"{pad}}}")

        for _, rest, flags, cases in nested.pop(None, []):
            enumeration(rest, flags, cases, "")
        for name, info in sorted(frame.types.items()):
            word = "protocol" if info["protocol"] else "class"
            bases = [self.named(b) if b != "NSObject" else ("NSObjectProtocol" if info["protocol"] else "NSObject") for b in info["bases"]]
            bases = [b for b in dict.fromkeys(bases) if re.fullmatch(r"\w+", b) and b not in ("Any", name)]
            out.append(f"public {word} {name}{': ' + ', '.join(bases) if bases else ''} {{")
            self.members(info, frame, out)
            out.append("}")
            for old, rest, flags, cases in nested.get(name, []):
                out.append(f"extension {name} {{")
                enumeration(rest, flags, cases, "    ")
                out.append("}")
                out.append(f"public typealias {old} = {name}.{rest}")
        for home in free:
            for old, rest, flags, cases in nested[home]:
                out.append(f"extension {home} {{")
                enumeration(rest, flags, cases, "    ")
                out.append("}")
        for target, info in frame.extra:
            out.append(f"extension {TYPES.get(target, target)} {{")
            self.members({"name": target, **info}, frame, out)
            out.append("}")
        return "\n".join(out) + "\n"


# The sources that UIKit and AppKit share, and what each calls the same thing.
SHARED = {"uikit": "UI", "appkit": "NS"}
ALIKE = "View Color Font Image BezierPath Appearance Window CollectionView CollectionViewCell StringAttributes".split()


def frames(root):
    out = []
    for stem, module in sorted(NAMES.items()):
        if stem in SKIP or not (root / f"{stem}.cs").exists():
            continue
        frame = Frame(module)
        frame.extra = []
        folder = {"coreanimation": "CoreAnimation"}.get(stem, module)
        sources = [root / f"{stem}.cs", *sorted(root.glob(f"{folder}/*.cs"))]
        if stem in SHARED:
            sources.append(root / "xkit.cs")
        for path in sources:
            text = cleaned(path.read_text(encoding="utf-8-sig", errors="replace"), stem == "appkit")
            if path.stem == "xkit":
                text = re.sub(rf"\b(?:NS)?({'|'.join(ALIKE)})\b(?!\s*\()", rf"{SHARED[stem]}\1", text)
            inside = []
            for attributes, head, body in items(text):
                if head.startswith("namespace"):
                    inside.extend(items(body) if body is not None else [])
                else:
                    inside.append((attributes, head, body))
            for attributes, head, body in inside:
                enum = re.match(r"(?:public |internal )*enum (\w+)", head)
                if enum and body:
                    cases = [re.sub(r"^(?:\[[^\]]*\]\s*)+", "", c).split("=")[0].strip() for c in split(re.sub(r'\[[^\[\]]*\]', "", body))]
                    old = frame.enums.get(enum[1], (False, []))
                    cases = [c for c in cases if re.fullmatch(r"[A-Za-z]\w*", c)]
                    frame.enums[enum[1]] = (has(attributes, "Flags"), list(dict.fromkeys(old[1] + cases)))
                    continue
                if path.parent != root:
                    continue
                closure = re.match(r"(?:public )?delegate (.+?) (\w+) \((.*)\)$", head) or re.match(r"(?:public )?delegate (.+?) (\w+)\s*\((.*)\)$", head)
                if closure:
                    frame.closures[closure[2]] = (closure[1], split(closure[3]))
                    continue
                kind = re.match(r"(?:public |partial |internal )*interface (\w+)(?:\s*<[^>]*>)?\s*(?::\s*(.*))?$", head)
                if not kind or body is None:
                    continue
                name = kind[1]
                base = next((m for a in attributes for m in [re.search(r"\bBaseType\s*\(\s*typeof\s*\(\s*([\w.]+)", a)] if m), None)
                base = base[1].split(".")[-1] if base else None
                if has(attributes, "Category"):
                    if base:
                        frame.extra.append((base, {"body": body}))
                    continue
                bases = ([base] if base else []) + [b for b in split(kind[2] or "") if re.fullmatch(r"\w+", b)]
                bases = [b[1:] if re.match(r"I[A-Z]{2}", b) else b for b in bases]
                info = {"name": name, "bases": bases, "body": body, "protocol": has(attributes, "Protocol") and (has(attributes, "Model") or not base)}
                if name in frame.types:
                    frame.types[name]["body"] += "\n" + body
                else:
                    frame.types[name] = info
        frame.enums = {n: e for n, e in frame.enums.items() if n not in frame.types}
        out.append(frame)
    return out


def main(root, out):
    every = frames(Path(root))
    writer = Writer(every)
    for frame in every:
        folder = Path(out) / frame.module
        folder.mkdir(parents=True, exist_ok=True)
        (folder / f"{frame.module}.swift").write_text(writer.write(frame), encoding="utf-8")


if __name__ == "__main__":
    main(*sys.argv[1:])
