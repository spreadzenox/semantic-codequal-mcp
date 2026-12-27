import re
from html import unescape
from urllib.parse import unquote

def linked(url, text, lang):
    """The function a page of documentation is about."""
    url = unquote(unescape(url))
    # An archive holds the address of the page it kept.
    url = re.sub(r"^https?://(web\.archive\.org/web/[^/]*/)?(https?://)?", "", url)
    find = lambda pattern: re.search(pattern, url)
    if lang == "python":
        m = find(r"^docs\.python\.org/.*library/[\w.]+\.html#(?:module-)?([\w.]+)$")
        if m and "module-" not in url and not re.search(r"-|^(functions|tut)", m[1]):
            return m[1] if "." in m[1] else f"builtins.{m[1]}"
    elif lang in ("javascript", "typescript"):
        m = find(r"mozilla\.org/.*(?:Global_Objects|Web/API|Objets_globaux)/(\w+)/(\w+)/?$") or find(r"mozilla\.org/.*Global_Objects/([a-z]\w+)/?()$")
        if m:
            return f"{m[1]}.{m[2]}".strip(".")
        m = find(r"nodejs\.org/.*api/(\w+)\.html#\w+?_(\w+)_(\w+?)(?:_\w+)?$") and re.match(r"(?:\w+\.)?(\w+)\.(\w+)", text)
        if m:
            return f"{m[1]}.{m[2]}"
    elif lang == "go":
        m = find(r"^(?:golang\.org/pkg|pkg\.go\.dev|go\.dev/pkg|godoc\.org)/([\w/.\-]+?)/?(?:@[\w.]+)?#([\w.]+)$")
        if m:
            return m[1].replace("/", ".") + "." + m[2]
    elif lang == "rust":
        m = find(r"/(?:primitive|struct|enum|trait|union)\.(\w+)\.html#(?:ty)?method\.(\w+)$") or find(r"(\w+)/(?:fn|macro)\.(\w+)\.html$")
        if m:
            return f"{m[1]}.{m[2]}"
    elif lang in ("c", "cpp"):
        m = find(r"cppreference\.com/w/cpp/(?:container|string|utility|thread|filesystem|io|regex|chrono)/(\w+)/(\w+)(?:\.html)?$") or find(r"cplusplus\.com/(?:reference/)?\w+/(\w+)/(\w+)/?$")
        if m and m[1] != m[2] and not m[2].startswith("operator"):
            return f"{m[1].replace('basic_string_view', 'string_view').replace('basic_string', 'string')}.{m[2]}"
        m = find(r"cppreference\.com/w/c(?:pp)?/(?:\w+/)*(\w+)(?:\.html)?$") or find(r"cplusplus\.com/(?:reference/)?(?:\w+/)*(\w+)/?$") or find(r"/man/(?:\w+/)*\w+/(\w+)\.\w+(?:\.html)?$") or find(r"/man/[23]\w?/(\w+)$") or find(r"opengroup\.org/.*/functions/(\w+)\.html$") or find(r"gnu\.org/software/libc/.*#index-(\w+)$")
        return m and m[1]
    elif lang == "csharp":
        m = find(r"microsoft\.com/.*/(?:api|library)/(system\.[\w.\-]+?)(?:\(.*\))?(?:\.aspx)?(?:[?#].*)?$")
        name = m[1] if m else None
        if not name and "msdn" in url:
            m = re.match(r"(?:\w+\.)*[A-Z]\w+\.[A-Z]\w+(?=\(|\b)", text)
            name = m and m[0]
        return name and re.sub(r"(-\d+|`\d)", "", name)
    elif lang == "ruby":
        m = find(r"/([A-Z]\w+)\.html#method-[ic]-([\w\-]+)$")
        if m:
            return f"{m[1]}.{re.sub('-3F$', '?', re.sub('-21$', '!', m[2]))}"
    elif lang == "php":
        m = find(r"php\.net/(?:manual/\w+/)?(?:function\.)?([\w\-]+?)(?:\.php)?$")
        if m and "." not in m[1] and "/" not in m[1] and not re.match(r"(language|class|book|ref|control)", m[1]):
            return m[1].replace("-", "_")
        m = find(r"php\.net/manual/\w+/(\w+)\.(\w+)\.php$")
        if m and m[1] not in ("function", "language", "class", "book", "ref", "reserved", "types"):
            return f"{m[1]}.{m[2]}"
    return None


DOES = re.compile(r"^(how (to|do|can|would|should)|(what('s| is) )?(the |a |an )?(\w+ ){0,3}(way|method|function|command)\b.* (to|of|for) |is there (a|an|any)\b|(convert|get|find|check|remove|split|sort|read|write|create|parse|count|replace|merge|generate|extract|select|join|round|format|list|delete|copy|reverse|print|add|make|determin|calculat|compar|concatenat|filter|iterat|loop|trim|strip|flatten|group|sum|pars|check|test|convert|random|append|insert|download|send|call|execut|run|open|load|sav|encod|decod|pad|truncat|captur|measur|detect|initializ|return|pass|swap|shuffl|rotat|search|match|us)(e|ing|ting|s)?\b)", re.I)
NOT_DOES = re.compile(r"\b(error|exception|differen|why|vs\.?|versus|when should|what does|meaning|install|warning|fail|not work|doesn't|cannot|can't|undefined|unexpected|jquery|django|flask|react|angular|rails|laravel|pandas|numpy|matplotlib|wpf|winforms|asp\.net|entity framework|typeerror|debug|compile|version|git|docker|visual studio|npm|css|html)\b", re.I)
NAMES = {"csharp": r"c#|\.net|c sharp", "cpp": r"c\+\+(?:\d\d)?|stl", "javascript": r"javascript|js|node(?:\.?js)?|es6", "typescript": r"typescript|ts", "python": r"python ?[\d.]*", "go": r"go(?:lang)?", "rust": r"rust", "c": r"(?:ansi )?c", "ruby": r"ruby", "php": r"php"}


