//! How much a constant says: what everybody writes says nothing of a project.
use crate::plain;
use std::collections::HashSet;
use std::sync::OnceLock;

/// Words of the trade, of the web and of the calendar: two lists of them agree
/// because the world is so, not because one was copied from the other.
const COMMON: &str = " get post put patch delete head options connect trace \
 utf-8 utf8 ascii latin-1 base64 json html xml csv yaml text string number integer float double boolean bool object array null none undefined void any unknown char int long short byte date datetime timestamp time uuid \
 id ids name names type types kind value values key keys label title text description content data body message error errors status state result results code count total size length index items item list url href src path file files dir folder \
 true false yes no on off ok success failed failure pending active inactive enabled disabled default auto \
 debug info warn warning error critical fatal notice trace verbose \
 start end left right top bottom center middle none hidden visible block inline flex grid row column wrap absolute relative fixed sticky static bold normal italic \
 small medium large xs sm md lg xl 2xl 3xl primary secondary tertiary danger ghost outline link \
 click change input submit focus blur keydown keyup keypress mousedown mouseup mousemove touchstart touchmove touchend touchcancel pointerdown pointerup pointermove pointercancel scroll resize load unload \
 enter escape tab space backspace arrowup arrowdown arrowleft arrowright shift control alt meta home pageup pagedown \
 monday tuesday wednesday thursday friday saturday sunday mon tue wed thu fri sat sun january february march april may june july august september october november december jan feb mar apr jun jul aug sep sept oct nov dec \
 lundi mardi mercredi jeudi vendredi samedi dimanche janvier février mars avril mai juin juillet août septembre octobre novembre décembre \
 en fr de es it pt nl pl ru ja zh ko ar tr sv da nb fi cs el he hu id ro uk vi en-us en-gb fr-fr de-de es-es \
 am pm asc desc and or not in is as by from to of for with the a an \
 user system assistant role admin guest public private method headers params query \
 div span button form select option textarea label table thead tbody tr td th ul ol li p h1 h2 h3 h4 h5 h6 img svg canvas video audio section article header footer nav main aside script style \
 color background width height margin padding border opacity display position overflow gap font transition transform cursor zindex \
 development production staging test local main master dev prod \
 red green blue yellow orange purple black white gray grey pink cyan transparent \
 force-dynamic force-static pipe ignore inherit ellipsis nowrap clip \
 min max sum avg mean std low high new old add remove create update edit save cancel close open read write view show hide next previous prev back first last all \
 host port hostname encoding cwd env timeout retries limit offset page per_page behavior stdio reason action fallback created_at updated_at required optional \
 python python3 node npm npx pip uv run install build bash sh git curl echo cd sudo docker make cargo go ruby php java ";

pub fn common(word: &str) -> bool {
    static ALL: OnceLock<HashSet<&str>> = OnceLock::new();
    let all = ALL.get_or_init(|| COMMON.split_whitespace().collect());
    all.contains(word) || word.contains(char::is_uppercase) && all.contains(word.to_lowercase().as_str())
}

/// Names of CSS properties, and other keys a library imposes.
fn imposed(key: &str) -> bool {
    const STARTS: &[&str] = &[
        "font", "margin", "padding", "border", "background", "flex", "grid", "align", "justify", "text", "line", "letter", "white", "box", "max", "min", "overflow", "z", "object", "stroke", "fill", "aria", "data", "content", "accept", "cache",
    ];
    const ENDS: &[&str] = &[
        "size", "weight", "family", "radius", "color", "width", "height", "items", "content", "self", "top", "bottom", "left", "right", "space", "shadow", "spacing", "index", "type", "control", "align", "direction", "overflow", "decoration", "transform", "wrap", "style", "events", "select", "break",
    ];
    let words = plain::words(key);
    common(key) || words.len() > 1 && STARTS.contains(&words[0].as_str()) && ENDS.contains(&words[words.len() - 1].as_str())
}

/// From 0, what anybody would write, to 1, what only this project says.
pub fn text(said: &str) -> f32 {
    let said = said.trim();
    if let Some(name) = said.strip_prefix(crate::read::NAMED) {
        return 0.4 * text(name);
    }
    if let Ok(n) = said.parse::<f64>() {
        return number(n);
    }
    let count = said.chars().count();
    if count < 2 {
        return 0.02;
    }
    if common(said) || imposed(said) || said.ends_with("://") {
        return 0.08;
    }
    let mime = ["image/", "text/", "application/", "audio/", "video/", "font/", "multipart/"].iter().any(|m| said.starts_with(m));
    let extension = said.starts_with('.') && count < 7 || said.starts_with("*.");
    let color = said.starts_with('#') && count < 10 || said.starts_with("rgb") || said.starts_with("var(--");
    let length = said.strip_suffix(['%', 'x', 'm', 's', 'h', 'w']).is_some_and(|n| n.trim_end_matches(['p', 'e', 'r', 'v', 'm']).parse::<f64>().is_ok());
    if mime || extension || color || length {
        return 0.12;
    }
    let words = plain::words(said);
    if words.iter().all(|w| common(w)) {
        return 0.2;
    }
    let shouted = said.chars().all(|c| c.is_uppercase() || c.is_ascii_digit() || c == '_' || c == '-');
    match (words.len(), count) {
        (1, ..4) => 0.2,
        (1, _) if shouted => 0.7,
        (1, ..7) => 0.4,
        (1, _) => 0.55,
        (2, _) => 0.8,
        _ => 1.0,
    }
}

fn number(n: f64) -> f32 {
    let n = n.abs();
    const USUAL: &[f64] = &[
        0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 12.0, 15.0, 16.0, 20.0, 24.0, 30.0, 31.0, 32.0, 50.0, 60.0, 64.0, 90.0, 100.0, 128.0, 180.0, 200.0, 255.0, 256.0, 300.0, 360.0, 365.0, 400.0, 401.0, 403.0, 404.0, 500.0, 512.0, 1000.0, 1024.0,
        2000.0, 3600.0, 5000.0, 10000.0, 60000.0, 86400.0, 0.5,
    ];
    if USUAL.contains(&n) || [3_600_000.0, 86_400_000.0, 8080.0, 3000.0, 1_048_576.0, 65535.0].contains(&n) {
        return 0.12;
    }
    let digits = format!("{n}").chars().filter(char::is_ascii_digit).collect::<String>();
    match digits.trim_matches('0').len() {
        0 | 1 => 0.2,
        2 => 0.35,
        3 => 0.6,
        _ => 0.9,
    }
}

/// How much a name says of what it names.
pub fn name(name: &str) -> f32 {
    let words = plain::words(name);
    let own = words.iter().filter(|w| !common(w) && w.len() > 2).count();
    match (words.len(), own) {
        (_, 0) => 0.15,
        (1, _) => 0.4,
        (2, _) => 0.75,
        _ => 1.0,
    }
}

/// A list of classes, or a value of CSS.
pub fn styled(text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    let class = |w: &&&str| w.contains('-') || w.contains(':');
    let plain = text.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || " -:/[]._".contains(c));
    text.contains("var(--") || words.len() > 1 && plain && words.iter().filter(class).count() * 2 >= words.len()
}

/// Variables that the system, a shell or a host sets for everybody.
pub fn usual_variable(name: &str) -> bool {
    const USUAL: &[&str] = &[
        "PATH", "HOME", "USER", "LANG", "TERM", "SHELL", "PWD", "TMPDIR", "TEMP", "TMP", "CI", "DEBUG", "PORT", "HOST", "NODE_ENV", "RAILS_ENV", "RACK_ENV", "APP_ENV", "ENV", "EDITOR", "VISUAL", "NO_COLOR", "FORCE_COLOR", "COLUMNS", "APPDATA",
        "LOCALAPPDATA", "USERPROFILE", "DISPLAY", "WAYLAND_DISPLAY", "HOSTNAME", "LOG_LEVEL", "PYTHONPATH", "VIRTUAL_ENV", "USERNAME",
    ];
    USUAL.contains(&name) || name.starts_with("XDG_") || name.starts_with("GITHUB_") || name.starts_with("RUNNER_") || name.starts_with("LC_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_everybody_writes_says_little() {
        assert!(text("GET") < 0.1 && text("fontSize") < 0.1 && text("16px") < 0.2 && text("404") < 0.2);
        assert!(text("VETO_AMONT") > 0.7 && text("kill_max_positives") > 0.9 && text("5242880") > 0.8);
        assert!(name("DEFAULT_QUOTA") > name("TITLE"));
        assert!(usual_variable("PATH") && !usual_variable("ACME_FILE"));
    }
}
