//! Running applications: which one is in front, which ones are browsers,
//! and quitting one by name (instead of cmd+q, which quits whatever is in
//! front).

use std::time::{Duration, Instant};

/// Words that mark an app as a web browser ("Brave Browser", "Google Chrome").
const BROWSER_WORDS: &[&str] = &[
    "browser", "safari", "chrome", "chromium", "brave", "firefox", "arc", "edge", "opera", "vivaldi", "orion",
    "comet", "dia", "zen", "duckduckgo", "floorp", "librewolf", "waterfox", "thorium", "sigmaos", "whale", "yandex",
    "epiphany", "konqueror", "msedge",
];

/// Whether an app name is a web browser.
pub fn is_browser(name: &str) -> bool {
    name.split(|c: char| !c.is_alphanumeric())
        .any(|w| BROWSER_WORDS.contains(&w.to_lowercase().as_str()))
}

/// The installed app `wanted` names, picked from `names` (app names
/// without ".app"): the same name, else the only one whose last words
/// are it ("chrome" → "Google Chrome", "code" → "Visual Studio Code"),
/// else the only one whose first words are it.
pub fn pick_app(names: &[String], wanted: &str) -> Option<String> {
    let w = wanted.trim().trim_end_matches(".app").to_lowercase();
    let w = ["the ", "my "].iter().fold(w, |w, a| w.strip_prefix(a).map(str::to_string).unwrap_or(w));
    if w.is_empty() {
        return None;
    }
    if let Some(n) = names.iter().find(|n| n.to_lowercase() == w) {
        return Some(n.clone());
    }
    let only = |m: Vec<&String>| (m.len() == 1).then(|| m[0].clone());
    only(names.iter().filter(|n| n.to_lowercase().ends_with(&format!(" {w}"))).collect())
        .or_else(|| only(names.iter().filter(|n| n.to_lowercase().starts_with(&format!("{w} "))).collect()))
}

/// A name as it sounds, to compare a misheard name with a real one.
/// Lowercase letters and digits only. A Turkish case ending after an
/// apostrophe ("Rex'i") is dropped. Spellings that sound alike become the
/// same: "x" and "ks", "c", "ck", "q" and "k", "w" and "v", "ph" and "f",
/// "y" and "i". Doubled letters count once.
fn sound(name: &str) -> String {
    let lower = crate::text::lower(name.trim().trim_end_matches(".app"));
    let stem = match lower.rsplit_once(['\'', '\u{2019}']) {
        Some((stem, ending)) if !stem.is_empty() && (1..=4).contains(&ending.chars().count()) && ending.chars().all(char::is_alphabetic) => stem,
        _ => lower.as_str(),
    };
    let letters: String = stem.chars().filter(|c| c.is_alphanumeric()).collect();
    let alike = letters.replace("ph", "f").replace("ck", "k").replace('x', "ks").replace(['q', 'c'], "k").replace('w', "v").replace('y', "i");
    let mut out = String::with_capacity(alike.len());
    for c in alike.chars() {
        if !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}

/// How many letters must be added, dropped or changed to turn `a` into `b`.
fn edits(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(ca != cb)).min(above + 1).min(row[j] + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}

/// How far `heard` (already through [`sound`]) is from the app `name`: from
/// the whole name or from the nearest of its words ("krome" is near the
/// "Chrome" of "Google Chrome").
fn sound_distance(name: &str, heard: &str) -> usize {
    name.split_whitespace()
        .filter(|w| w.chars().count() >= 3)
        .map(|w| edits(&sound(w), heard))
        .chain(std::iter::once(edits(&sound(name), heard)))
        .min()
        .unwrap_or(usize::MAX)
}

/// The installed app a misheard or misspelt name most likely means:
/// "Reks" or "Lex" for Rex, "Slak" for Slack. None unless one app is
/// clearly the nearest. The longer the name, the more letters may differ;
/// a name of three letters or fewer must sound exactly right.
pub fn closest_app(names: &[String], wanted: &str) -> Option<String> {
    let heard = sound(wanted);
    let allowed = match heard.chars().count() {
        0 | 1 => return None,
        2 | 3 => 0,
        4..=6 => 1,
        7..=10 => 2,
        _ => 3,
    };
    let mut scored: Vec<(usize, &String)> = names.iter().map(|n| (sound_distance(n, &heard), n)).collect();
    scored.sort_by_key(|s| s.0);
    match scored.as_slice() {
        [(d, name), rest @ ..] if *d <= allowed && rest.first().is_none_or(|next| next.0 > *d) => Some((*name).clone()),
        _ => None,
    }
}

/// The `count` installed names nearest to `wanted`, nearest first: what to
/// offer when no app is close enough to open without asking.
pub fn near_names(names: &[String], wanted: &str, count: usize) -> Vec<String> {
    let heard = sound(wanted);
    let mut scored: Vec<(usize, &String)> = names.iter().map(|n| (sound_distance(n, &heard), n)).collect();
    scored.sort_by_key(|s| s.0);
    scored.into_iter().take(count).map(|s| s.1.clone()).collect()
}

/// The app to open for a name `open` could not find: the one it names in
/// part ([`pick_app`]), else the one it sounds like ([`closest_app`]).
pub fn resolve(names: &[String], said: &str) -> Option<String> {
    pick_app(names, said).or_else(|| closest_app(names, said))
}

/// The prompt section that names the apps on this computer, so the model
/// does not have to guess what an app is called. `running` first (front
/// first), then `installed`, each once, at most `cap` names.
pub fn apps_prompt_from(running: &[String], installed: &[String], cap: usize) -> String {
    let mut names: Vec<&String> = Vec::new();
    for n in running.iter().chain(installed) {
        if names.len() == cap {
            break;
        }
        if NOT_TARGETS.iter().any(|t| same_app(n, t)) || names.iter().any(|m| m.eq_ignore_ascii_case(n)) {
            continue;
        }
        names.push(n);
    }
    if names.is_empty() {
        return String::new();
    }
    let list = names.iter().map(|n| n.as_str()).collect::<Vec<_>>().join(", ");
    format!(
        "\n\nApps on this computer, the open ones first: {list}. For open_app use one of these names \
         exactly. A name the user says may reach you garbled, or with a case ending added to it: pick \
         the app it sounds like."
    )
}

/// How many app names the prompt carries at most. A Mac with 80 apps of
/// its own has about 145 with the system's.
const PROMPT_APPS: usize = 200;

/// [`apps_prompt_from`] for this computer: the open apps, then the user's
/// own, then the system's. One alphabetical list would lose the end of
/// the alphabet to the cap.
pub fn apps_prompt() -> String {
    let mut known = app_names(&user_app_dirs());
    known.extend(app_names(&system_app_dirs()));
    apps_prompt_from(&visible(), &known, PROMPT_APPS)
}

/// Names for a live call's vocabulary (`realtime.hear_app_names`): the
/// open apps first, then the user's own, each once, at most `cap`. The
/// apps that come with the system are left out: their names are common
/// words ("Notes", "Mail", "Music"), and a list of words to expect works
/// best when it is short.
pub fn vocabulary(cap: usize) -> Vec<String> {
    vocabulary_from(&visible(), &app_names(&user_app_dirs()), cap)
}

fn vocabulary_from(running: &[String], installed: &[String], cap: usize) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for n in running.iter().chain(installed) {
        if names.len() >= cap {
            break;
        }
        if NOT_TARGETS.iter().any(|t| same_app(n, t)) || names.iter().any(|m| m.eq_ignore_ascii_case(n)) {
            continue;
        }
        names.push(n.clone());
    }
    names
}

/// Where the user's own apps are.
fn user_app_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = vec![std::path::PathBuf::from("/Applications")];
    if let Some(h) = dirs::home_dir() {
        dirs.push(h.join("Applications"));
    }
    dirs
}

/// Where the apps that come with the system are.
fn system_app_dirs() -> Vec<std::path::PathBuf> {
    ["/Applications/Utilities", "/System/Applications", "/System/Applications/Utilities"]
        .iter()
        .map(std::path::PathBuf::from)
        .collect()
}

/// Names of the apps in `dirs`, sorted, each once.
fn app_names(dirs: &[std::path::PathBuf]) -> Vec<String> {
    let mut out = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            if let Some(n) = e.file_name().to_str().and_then(|n| n.strip_suffix(".app")) {
                out.push(n.to_string());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Names of the apps in the usual Applications folders.
pub fn installed() -> Vec<String> {
    let mut dirs = user_app_dirs();
    dirs.extend(system_app_dirs());
    app_names(&dirs)
}

/// Whether the app called `front` is the one asked for as `wanted`
/// ("Brave" matches "Brave Browser"; "Safari.app" matches "Safari").
pub fn same_app(front: &str, wanted: &str) -> bool {
    // A bare binary shows up as "open-skydive", the bundle as "Open Skydive":
    // hyphens and underscores count as spaces so both are the same app.
    let norm = |s: &str| s.trim().trim_end_matches(".app").to_lowercase().replace(['-', '_'], " ");
    let (f, w) = (norm(front), norm(wanted));
    !f.is_empty() && !w.is_empty() && (f == w || f.starts_with(&format!("{w} ")) || w.starts_with(&format!("{f} ")))
}

/// The name of the app in front, if it can be told.
#[cfg(target_os = "macos")]
pub fn front() -> Option<String> {
    use objc2_app_kit::NSWorkspace;
    let ws = NSWorkspace::sharedWorkspace();
    ws.frontmostApplication()?.localizedName().map(|n| n.to_string())
}

#[cfg(not(target_os = "macos"))]
pub fn front() -> Option<String> {
    None
}

/// The app in front and the title of its window in front, if both can be
/// told. Not Open Skydive itself: its own windows say nothing about what
/// the user is working on. While Open Skydive is in front, as it is right
/// after it starts, it is the app behind it: in a call the first sentence
/// came with nothing, because the app's own window had just come up.
/// (The system lists windows from the front to the back.)
#[cfg(target_os = "macos")]
pub fn front_window() -> Option<(String, String)> {
    let app = match front() {
        Some(app) if !same_app(&app, "Open Skydive") => app,
        _ => behind_us()?,
    };
    xcap::Window::all().ok()?.into_iter().find_map(|w| {
        let ours = w.app_name().is_ok_and(|n| same_app(&n, &app));
        if !ours || w.is_minimized().unwrap_or(false) {
            return None;
        }
        let title = w.title().ok()?;
        let title = title.trim();
        (!title.is_empty()).then(|| (app.clone(), title.to_string()))
    })
}

#[cfg(not(target_os = "macos"))]
pub fn front_window() -> Option<(String, String)> {
    None
}

/// The app that takes what is typed now, if it can be told: the one in
/// front, and while Open Skydive's own window is in front the one behind
/// it.
///
/// A run that only watches (`OPEN_SKYDIVE_HANDS_OFF`) types nothing, and
/// it may show the model a picture in place of the screen. Such a run can
/// name the app its picture shows, with `OPEN_SKYDIVE_FRONT_APP`, so that
/// what depends on the app in front can be tried there. In a run that
/// acts the name is not read: it could open the keyboard in an app where
/// it is closed.
pub fn front_app() -> Option<String> {
    let named = std::env::var("OPEN_SKYDIVE_FRONT_APP").ok();
    let watching = std::env::var_os("OPEN_SKYDIVE_HANDS_OFF").is_some();
    named_front(named.as_deref(), watching).or_else(typed_into)
}

/// See [`front_app`]: what the system says.
#[cfg(target_os = "macos")]
fn typed_into() -> Option<String> {
    match front() {
        Some(app) if !same_app(&app, "Open Skydive") => Some(app),
        _ => behind_us(),
    }
}

/// See [`front_app`]: what the compositor says, where one can be asked
/// (Hyprland, Sway). It is the window's class, not a name the app shows.
#[cfg(not(target_os = "macos"))]
fn typed_into() -> Option<String> {
    focused_class()
}

/// See [`front_app`]: the app a run names as the one in front. `watching`
/// says the run only watches.
fn named_front(named: Option<&str>, watching: bool) -> Option<String> {
    named.map(str::trim).filter(|app| watching && !app.is_empty()).map(str::to_string)
}

/// The process ID of the app in front, if it can be told.
#[cfg(target_os = "macos")]
pub fn front_pid() -> Option<i32> {
    use objc2_app_kit::NSWorkspace;
    let ws = NSWorkspace::sharedWorkspace();
    let app = ws.frontmostApplication()?;
    // (The bindings leave this property out.)
    let pid: i32 = unsafe { objc2::msg_send![&*app, processIdentifier] };
    Some(pid).filter(|pid| *pid > 0)
}

/// The class (or name) of the focused window, when it can be told:
/// Hyprland and Sway ask the compositor, macOS the system; None on
/// desktops neither covers (GNOME, KDE, ...), where the terminal guard
/// falls back to the terminals the agent opened itself. Only the terminal
/// guard reads it: the other callers compare display names with
/// `same_app`, and a Wayland class like "org.gnome.Nautilus" never
/// matches the name "Files" the model says.
pub fn focused_class() -> Option<String> {
    #[cfg(target_os = "macos")]
    let class = front();
    #[cfg(target_os = "linux")]
    let class = hyprland_front().or_else(sway_front);
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let class = None;
    class
}

/// On Hyprland, the class of the focused window ("kitty", "firefox",
/// "org.gnome.Ptyxis"), from `hyprctl activewindow -j`. None when the
/// environment doesn't say Hyprland is running, when hyprctl is missing or
/// hangs, or when the window has no class.
#[cfg(target_os = "linux")]
fn hyprland_front() -> Option<String> {
    if !std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok_and(|s| !s.trim().is_empty()) {
        return None;
    }
    let out = run_capped("hyprctl", &["activewindow", "-j"])?;
    front_class(&String::from_utf8_lossy(&out))
}

/// On Sway, the app_id (else the window class) of the focused window,
/// from `swaymsg -t get_tree`. None when the environment doesn't say Sway
/// is running, when swaymsg is missing or hangs, or when no focused
/// window can be found.
#[cfg(target_os = "linux")]
fn sway_front() -> Option<String> {
    if !std::env::var("SWAYSOCK").is_ok_and(|s| !s.trim().is_empty()) {
        return None;
    }
    let out = run_capped("swaymsg", &["-t", "get_tree"])?;
    sway_focused(&String::from_utf8_lossy(&out))
}

/// Run `program` with `args`, returning its stdout; killed after a second
/// if it hangs. None if it can't be started or exits nonzero.
#[cfg(target_os = "linux")]
fn run_capped(program: &str, args: &[&str]) -> Option<Vec<u8>> {
    let mut child = std::process::Command::new(program)
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    break;
                }
                return None;
            }
            Ok(None) => {
                if Instant::now() >= until {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => return None,
        }
    }
    let mut out = Vec::new();
    if let Some(mut pipe) = child.stdout.take() {
        let _ = std::io::Read::read_to_end(&mut pipe, &mut out);
    }
    Some(out)
}

/// The `class` of `hyprctl activewindow -j`'s JSON, if it has one.
#[cfg(target_os = "linux")]
fn front_class(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let class = v.get("class")?.as_str()?;
    if class.trim().is_empty() {
        None
    } else {
        Some(class.to_string())
    }
}

/// The `app_id`, else `window_properties.class`, of the node marked
/// `"focused": true` in `swaymsg -t get_tree`'s JSON, if there is one.
#[cfg(target_os = "linux")]
fn sway_focused(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let node = find_focused(&v)?;
    let id = node.get("app_id").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty());
    let class = node
        .get("window_properties")
        .and_then(|wp| wp.get("class"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty());
    id.or(class).map(str::to_string)
}

/// The node marked `"focused": true`, walking `nodes` and `floating_nodes`
/// down the tree.
#[cfg(target_os = "linux")]
fn find_focused(v: &serde_json::Value) -> Option<&serde_json::Value> {
    let obj = v.as_object()?;
    if obj.get("focused").and_then(|f| f.as_bool()) == Some(true) {
        return Some(v);
    }
    for key in ["nodes", "floating_nodes"] {
        let Some(children) = obj.get(key).and_then(|c| c.as_array()) else { continue };
        for child in children {
            if let Some(found) = find_focused(child) {
                return Some(found);
            }
        }
    }
    None
}

/// Not apps anyone types into.
const NOT_TARGETS: &[&str] = &[
    "Open Skydive", "loginwindow", "Dock", "Window Server", "Control Center", "Notification Center", "Spotlight",
    "SystemUIServer",
];

/// App names from `lsappinfo visibleProcessList`, front first (it writes
/// spaces as underscores).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn parse_visible(list: &str) -> Vec<String> {
    list.split("ASN:")
        .filter_map(|part| {
            let a = part.find('"')? + 1;
            let b = a + part[a..].find('"')?;
            Some(part[a..b].replace('_', " "))
        })
        .filter(|n| !n.is_empty())
        .collect()
}

/// The first app in `order` (front first) that isn't Open Skydive or part
/// of the system: the one the user was in before they typed to us.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn behind_us_in(order: &[String]) -> Option<String> {
    order.iter().find(|n| !NOT_TARGETS.iter().any(|t| same_app(n, t))).cloned()
}

/// The apps with windows, front first. LaunchServices keeps this order
/// itself, so it is always current.
#[cfg(target_os = "macos")]
pub fn visible() -> Vec<String> {
    std::process::Command::new("/usr/bin/lsappinfo")
        .arg("visibleProcessList")
        .output()
        .map(|out| parse_visible(&String::from_utf8_lossy(&out.stdout)))
        .unwrap_or_default()
}

#[cfg(not(target_os = "macos"))]
pub fn visible() -> Vec<String> {
    Vec::new()
}

/// The app the user was in before Open Skydive came to the front.
#[cfg(target_os = "macos")]
pub fn behind_us() -> Option<String> {
    behind_us_in(&visible())
}

#[cfg(not(target_os = "macos"))]
pub fn behind_us() -> Option<String> {
    None
}

/// Ask a running app to come to the front. False if it isn't running or
/// can't be activated.
#[cfg(target_os = "macos")]
pub fn activate(name: &str) -> bool {
    use objc2_app_kit::{NSApplicationActivationOptions, NSApplicationActivationPolicy, NSWorkspace};
    let apps = NSWorkspace::sharedWorkspace().runningApplications();
    // Only apps with windows and a Dock icon ("Google Chrome Helper" and
    // background copies can't come to the front); the exact name first.
    let mut best = None;
    for i in 0..apps.count() {
        let app = apps.objectAtIndex(i);
        if app.activationPolicy() != NSApplicationActivationPolicy::Regular {
            continue;
        }
        let Some(n) = app.localizedName().map(|n| n.to_string()) else { continue };
        if n.eq_ignore_ascii_case(name) {
            best = Some(app);
            break;
        }
        if best.is_none() && same_app(&n, name) {
            best = Some(app);
        }
    }
    best.is_some_and(|app| app.activateWithOptions(NSApplicationActivationOptions::empty()))
}

#[cfg(not(target_os = "macos"))]
pub fn activate(_: &str) -> bool {
    false
}

/// Wait up to `max` for `name` to come to the front; the app in front then.
pub fn wait_front(name: &str, max: Duration) -> Option<String> {
    let until = Instant::now() + max;
    loop {
        let f = front();
        if f.as_deref().is_some_and(|f| same_app(f, name)) || Instant::now() >= until {
            return f;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Quit a running app by name, the way its Quit menu does (it may still
/// ask to save). Returns a sentence for the model.
#[cfg(target_os = "macos")]
pub fn quit(name: &str) -> String {
    use objc2_app_kit::NSWorkspace;
    let ws = NSWorkspace::sharedWorkspace();
    let apps = ws.runningApplications();
    let mut targets = Vec::new();
    for i in 0..apps.count() {
        let app = apps.objectAtIndex(i);
        let Some(n) = app.localizedName().map(|n| n.to_string()) else { continue };
        // Never quit ourselves.
        if same_app(&n, "Open Skydive") {
            continue;
        }
        if same_app(&n, name) {
            targets.push((n, app));
        }
    }
    let Some(shown) = targets.first().map(|(n, _)| n.clone()) else {
        return format!("{name} isn't running; nothing to quit.");
    };
    for (_, app) in &targets {
        app.terminate();
    }
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until {
        if targets.iter().all(|(_, a)| a.isTerminated()) {
            return format!("{shown} quit.");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    format!("Asked {shown} to quit; it is still open (it may be asking to save). Look at the screen.")
}

#[cfg(not(target_os = "macos"))]
pub fn quit(name: &str) -> String {
    format!("Quitting {name} by name isn't supported here; use the app's own menu.")
}

#[cfg(test)]
mod tests {
    /// Run by hand, with a window in front:
    /// `cargo test the_front_window_is_found -- --ignored --nocapture`.
    /// It prints the app and how long the title is, not the title.
    #[test]
    #[ignore]
    fn the_front_window_is_found() {
        match super::front_window() {
            Some((app, title)) => {
                println!("in front: {app}, a title of {} letters and {} words", title.chars().count(), title.split_whitespace().count())
            }
            None => println!("in front: nothing that can be told (app: {:?})", super::front()),
        }
    }

    #[test]
    fn only_a_run_that_watches_names_the_app_in_front() {
        assert_eq!(named_front(Some("Rex"), true).as_deref(), Some("Rex"));
        assert_eq!(named_front(Some("  Rex \n"), true).as_deref(), Some("Rex"));
        // A run that acts asks the system, whatever the name says.
        assert_eq!(named_front(Some("Notes"), false), None);
        assert_eq!(named_front(Some("  "), true), None);
        assert_eq!(named_front(None, true), None);
    }

    #[test]
    fn keys_go_to_the_app_behind_us() {
        let list = r#"ASN:0x0-0x392392-"Open_Skydive": ASN:0x0-0x5a05a-"Google_Chrome": ASN:0x0-0x63063-"Code": "#;
        let order = parse_visible(list);
        assert_eq!(order, ["Open Skydive", "Google Chrome", "Code"]);
        assert_eq!(behind_us_in(&order).as_deref(), Some("Google Chrome"));
        let only_system: Vec<String> = ["Open Skydive", "Dock", "loginwindow"].map(String::from).to_vec();
        assert_eq!(behind_us_in(&only_system), None);
        assert!(parse_visible("").is_empty());
    }

    use super::*;

    #[test]
    #[cfg(target_os = "linux")]
    fn the_focused_class_comes_from_hyprctl() {
        assert_eq!(front_class(r#"{"class": "kitty", "title": "zsh"}"#).as_deref(), Some("kitty"));
        assert_eq!(front_class(r#"{"class": "org.gnome.Ptyxis"}"#).as_deref(), Some("org.gnome.Ptyxis"));
        assert_eq!(front_class(r#"{"class": ""}"#), None);
        assert_eq!(front_class(r#"{"title": "zsh"}"#), None);
        assert_eq!(front_class("not json"), None);
        assert_eq!(front_class(""), None);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_sway_focused_window_is_found_in_the_tree() {
        // A tiled Wayland window: app_id, no window properties. An
        // unfocused sibling before it is walked past.
        let tiled = r#"{
            "type": "root",
            "nodes": [{
                "type": "workspace", "focused": false,
                "nodes": [
                    {"type": "con", "focused": false, "app_id": "firefox", "window_properties": null},
                    {"type": "con", "focused": true, "app_id": "kitty", "window_properties": null}
                ],
                "floating_nodes": []
            }],
            "floating_nodes": []
        }"#;
        assert_eq!(sway_focused(tiled).as_deref(), Some("kitty"));
        // A floating X11 window: app_id null, the class in window_properties.
        let floating = r#"{
            "type": "root", "nodes": [],
            "floating_nodes": [{
                "type": "con", "focused": true, "app_id": null,
                "window_properties": {"class": "Gnome-terminal", "title": "zsh"}
            }]
        }"#;
        assert_eq!(sway_focused(floating).as_deref(), Some("Gnome-terminal"));
        // Nothing focused, nothing readable, nothing at all.
        assert_eq!(sway_focused(r#"{"nodes": [{"nodes": [{"focused": false, "app_id": "kitty"}]}]}"#), None);
        assert_eq!(sway_focused(r#"{"nodes": [{"focused": true, "app_id": ""}]}"#), None);
        assert_eq!(sway_focused("not json"), None);
    }

    #[test]
    fn apps_are_picked_by_their_name_or_its_last_or_first_words() {
        let names: Vec<String> = ["Google Chrome", "Safari", "Visual Studio Code", "System Settings", "Mail", "Notes", "Microsoft Word", "Microsoft Excel"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(pick_app(&names, "chrome").as_deref(), Some("Google Chrome"));
        assert_eq!(pick_app(&names, "Safari").as_deref(), Some("Safari"));
        assert_eq!(pick_app(&names, "code").as_deref(), Some("Visual Studio Code"));
        assert_eq!(pick_app(&names, "the settings").as_deref(), Some("System Settings"));
        assert_eq!(pick_app(&names, "word").as_deref(), Some("Microsoft Word"));
        // Two apps start with "microsoft": not instant, the model decides.
        assert_eq!(pick_app(&names, "microsoft"), None);
        assert_eq!(pick_app(&names, "photoshop"), None);
        assert_eq!(pick_app(&names, ""), None);
    }

    fn some_apps() -> Vec<String> {
        ["Rex", "Slack", "Google Chrome", "Xcode", "Safari", "Arc", "Ghostty", "Terminal", "Calculator", "Notes", "Numbers"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    #[test]
    fn a_misheard_name_finds_the_app_it_sounds_like() {
        let names = some_apps();
        // Names as speech recognition writes them for a Turkish speaker.
        for heard in ["Reks", "reks", "Lex", "Raks", "REX"] {
            assert_eq!(closest_app(&names, heard).as_deref(), Some("Rex"), "{heard}");
        }
        assert_eq!(closest_app(&names, "Slak").as_deref(), Some("Slack"));
        assert_eq!(closest_app(&names, "Slek").as_deref(), Some("Slack"));
        assert_eq!(closest_app(&names, "Safary").as_deref(), Some("Safari"));
        assert_eq!(closest_app(&names, "Kalkulator").as_deref(), Some("Calculator"));
        // One word of a longer name.
        assert_eq!(closest_app(&names, "Krome").as_deref(), Some("Google Chrome"));
    }

    #[test]
    fn a_turkish_case_ending_on_the_name_is_ignored() {
        let names = some_apps();
        assert_eq!(closest_app(&names, "Rex'i").as_deref(), Some("Rex"));
        assert_eq!(closest_app(&names, "Slack\u{2019}i").as_deref(), Some("Slack"));
        assert_eq!(closest_app(&names, "Safari'yi").as_deref(), Some("Safari"));
    }

    #[test]
    fn a_name_that_is_not_close_to_one_app_finds_nothing() {
        let names = some_apps();
        // Nothing sounds like these.
        for heard in ["Photoshop", "Regiage", "Blender", "", "x"] {
            assert_eq!(closest_app(&names, heard), None, "{heard}");
        }
        // Equally close to two apps: not ours to choose.
        let two: Vec<String> = ["Notes", "Noted"].iter().map(|s| s.to_string()).collect();
        assert_eq!(closest_app(&two, "Note"), None);
        // A name of three letters or fewer must sound exactly right: one
        // letter off is as likely to be another word as this app.
        assert_eq!(closest_app(&names, "Ark").as_deref(), Some("Arc"));
        assert_eq!(closest_app(&names, "Art"), None);
        assert_eq!(closest_app(&names, "Abc"), None);
    }

    #[test]
    fn the_nearest_names_are_offered_when_none_is_close_enough() {
        let names = some_apps();
        let near = near_names(&names, "Regi", 3);
        assert_eq!(near.len(), 3);
        assert_eq!(near[0], "Rex");
    }

    #[test]
    fn the_prompt_lists_running_apps_first_and_each_app_once() {
        let running: Vec<String> = ["Rex", "Google Chrome", "Open Skydive", "Dock"].iter().map(|s| s.to_string()).collect();
        let p = apps_prompt_from(&running, &some_apps(), 50);
        assert!(p.contains("open_app"), "says what the names are for: {p}");
        let at = |n: &str| p.find(n).unwrap_or_else(|| panic!("{n} missing in {p}"));
        assert!(at("Rex") < at("Arc"), "running apps come first");
        assert!(at("Google Chrome") < at("Calculator"));
        assert_eq!(p.matches("Rex").count(), 1, "listed once");
        assert!(!p.contains("Open Skydive") && !p.contains("Dock"), "not ourselves or the system");
        // A cap keeps the prompt short.
        let short = apps_prompt_from(&running, &some_apps(), 3);
        assert!(short.contains("Rex") && short.contains("Google Chrome") && !short.contains("Xcode"), "{short}");
        // Nothing known: no section at all.
        assert_eq!(apps_prompt_from(&[], &[], 50), "");
    }

    #[test]
    fn browsers_by_name() {
        assert!(is_browser("Brave Browser"));
        assert!(is_browser("Google Chrome"));
        assert!(is_browser("Safari"));
        assert!(is_browser("Arc"));
        for b in ["DuckDuckGo", "Floorp", "LibreWolf", "Waterfox", "Thorium", "SigmaOS", "Whale", "Yandex", "Tor Browser", "Mullvad Browser"] {
            assert!(is_browser(b), "{b}");
        }
        assert!(!is_browser("Archive Utility"));
        assert!(!is_browser("Finder"));
        assert!(!is_browser("Code"));
    }

    #[test]
    fn app_names_match_loosely() {
        assert!(same_app("Brave Browser", "Brave"));
        assert!(same_app("open-skydive", "Open Skydive"));
        assert!(same_app("Brave Browser", "brave browser"));
        assert!(same_app("Safari", "Safari.app"));
        assert!(same_app("Google Chrome", "google chrome"));
        assert!(!same_app("Safari", "Brave Browser"));
        assert!(!same_app("Brave Browser", "Bra"));
        assert!(!same_app("", "Safari"));
    }
}
