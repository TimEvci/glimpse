use super::Branch;
use super::json::Json;

fn poll_checks() -> bool {
    std::env::var("GLIMPSE_SETTLE").is_ok_and(|v| v == "off")
}

pub enum Target {
    Verify(String),
    Role(String, String),
    Query(String),
}

pub enum Action {
    Navigate(String),
    Advance(u64),
    Activate(Target, u32),
    Type(Target, String),
    Shot(String),
    Call(String, String),
    Fill(Target, String),
    Upload(Target, String),
    Expect {
        check: String,
        http: Option<(String, String)>,
    },
    Viewport(u32, u32),
    Media(String, String),
    Mark,
    Popup(String),
    ClosePopup,
    Save(String),
}

pub enum Property {
    Same {
        branches: Vec<String>,
        on: Vec<String>,
    },
    Absent {
        text: String,
        places: Vec<String>,
        branch: Option<String>,
    },
    Budget {
        metric: String,
        max: f64,
        branch: Option<String>,
    },
    Text {
        target: String,
        is: String,
        branch: Option<String>,
    },
    Logged {
        text: String,
        branch: Option<String>,
    },
    Frame {
        name: String,
        is: String,
        branch: Option<String>,
    },
}

pub struct Case {
    pub name: String,
    pub snapshot: String,
    pub world_hash: Option<String>,
    pub base: String,
    pub seed: u64,
    pub actions: Vec<Action>,
    pub forks: Vec<(String, Vec<Action>)>,
    pub properties: Vec<Property>,
}

const CASE_KEYS: &[&str] = &["case", "world", "seed", "actions", "forks", "properties"];
const ACTIONS: &[(&str, &[&str])] = &[
    ("navigate", &["do", "url"]),
    ("advance", &["do", "ms"]),
    ("activate", &["do", "target", "times"]),
    ("type", &["do", "target", "text"]),
    ("shot", &["do", "name"]),
    ("call", &["do", "fn", "arg"]),
    ("fill", &["do", "target", "text"]),
    ("upload", &["do", "target", "file"]),
    ("viewport", &["do", "width", "height"]),
    ("media", &["do", "color_scheme", "reduced_motion"]),
    ("mark", &["do"]),
    ("popup", &["do", "url"]),
    ("close_popup", &["do"]),
    ("save", &["do", "name"]),
];
const CHECKS: &[(&str, &[&str])] = &[
    ("url", &["expect", "glob", "regex"]),
    ("visible", &["expect", "target"]),
    ("enabled", &["expect", "target"]),
    ("count", &["expect", "target", "is"]),
    ("text", &["expect", "target", "is", "contains"]),
    ("value", &["expect", "target", "is"]),
    ("attr", &["expect", "target", "name", "is", "has_word"]),
    ("list", &["expect", "target", "attr", "is", "first"]),
    ("image", &["expect", "target", "width", "height"]),
    ("not_reloaded", &["expect"]),
    ("no_sideways_scroll", &["expect"]),
    (
        "http",
        &["expect", "get", "header", "path", "is", "length", "has"],
    ),
];
const TARGET_BASES: &[&str] = &[
    "verify",
    "role",
    "label",
    "text",
    "text_prefix",
    "testid",
    "attr",
    "tag",
    "page",
];
const TARGET_KEYS: &[&str] = &[
    "verify",
    "role",
    "name",
    "name_prefix",
    "name_has",
    "label",
    "text",
    "text_prefix",
    "testid",
    "attr",
    "is",
    "not",
    "tag",
    "page",
    "has_text",
    "in",
    "window",
];
const PROPERTIES: &[(&str, &[&str])] = &[
    ("same", &["same", "on"]),
    ("absent", &["absent", "in", "branch"]),
    ("budget", &["budget", "max", "branch"]),
    ("text", &["text", "is", "branch"]),
    ("logged", &["logged", "branch"]),
    ("frame", &["frame", "is", "branch"]),
];
const OBSERVABLES: &[&str] = &["text", "dom", "frame:final"];
const PLACES: &[&str] = &["console", "memory"];
const METRICS: &[&str] = &["exits", "wakes", "guest_ms", "host_ms"];

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push(
                (prev[j] + (ca != *cb) as usize)
                    .min(prev[j + 1] + 1)
                    .min(cur[j] + 1),
            );
        }
        prev = cur;
    }
    prev[b.len()]
}

fn unknown(at: &str, what: &str, got: &str, known: &[&str]) -> String {
    let alias = match got {
        "click" | "clik" | "tap" | "press" if known.contains(&"activate") => Some("activate"),
        "input" if known.contains(&"type") => Some("type"),
        "wait" | "sleep" if known.contains(&"advance") => Some("advance"),
        "goto" | "open" if known.contains(&"navigate") => Some("navigate"),
        _ => None,
    };
    if let Some(a) = alias {
        return format!(
            "{at}: unknown {what} \"{got}\"; did you mean \"{a}\"? (known: {})",
            known.join(", ")
        );
    }
    let near = known
        .iter()
        .min_by_key(|k| distance(got, k))
        .filter(|k| distance(got, k) <= 3);
    match near {
        Some(n) => format!(
            "{at}: unknown {what} \"{got}\"; did you mean \"{n}\"? (known: {})",
            known.join(", ")
        ),
        None => format!(
            "{at}: unknown {what} \"{got}\" (known: {})",
            known.join(", ")
        ),
    }
}

fn check_keys(at: &str, v: &Json, allowed: &[&str], errors: &mut Vec<String>) {
    for k in v.keys() {
        if !allowed.contains(&k) {
            errors.push(unknown(at, "key", k, allowed));
        }
    }
}

fn need_str<'a>(at: &str, v: &'a Json, key: &str, errors: &mut Vec<String>) -> Option<&'a str> {
    match v.get(key) {
        Some(Json::Str(s)) => Some(s),
        Some(_) => {
            errors.push(format!("{at}.{key}: must be a string"));
            None
        }
        None => {
            errors.push(format!("{at}: missing \"{key}\""));
            None
        }
    }
}

fn need_num(at: &str, v: &Json, key: &str, errors: &mut Vec<String>) -> Option<f64> {
    match v.get(key) {
        Some(Json::Num(n)) if *n >= 0.0 => Some(*n),
        Some(_) => {
            errors.push(format!("{at}.{key}: must be a number ≥ 0"));
            None
        }
        None => {
            errors.push(format!("{at}: missing \"{key}\""));
            None
        }
    }
}

fn opt_str<'a>(at: &str, v: &'a Json, key: &str, errors: &mut Vec<String>) -> Option<&'a str> {
    match v.get(key) {
        Some(Json::Str(s)) => Some(s),
        Some(_) => {
            errors.push(format!("{at}.{key}: must be a string"));
            None
        }
        None => None,
    }
}

fn need_nonempty_str<'a>(
    at: &str,
    v: &'a Json,
    key: &str,
    errors: &mut Vec<String>,
) -> Option<&'a str> {
    let s = need_str(at, v, key, errors)?;
    if s.is_empty() {
        errors.push(format!("{at}.{key}: must be a non-empty string"));
        return None;
    }
    Some(s)
}

fn is_nonneg_int(n: f64) -> bool {
    n.is_finite() && n >= 0.0 && n.fract() == 0.0
}

fn need_nonneg_int(at: &str, v: &Json, key: &str, errors: &mut Vec<String>) {
    match v.get(key) {
        Some(Json::Num(n)) if is_nonneg_int(*n) => {}
        Some(_) => errors.push(format!("{at}.{key}: must be a non-negative integer")),
        None => errors.push(format!("{at}: missing \"{key}\"")),
    }
}

fn opt_nonneg_int(at: &str, v: &Json, key: &str, errors: &mut Vec<String>) {
    match v.get(key) {
        Some(Json::Num(n)) if is_nonneg_int(*n) => {}
        Some(_) => errors.push(format!("{at}.{key}: must be a non-negative integer")),
        None => {}
    }
}

fn exactly_one(at: &str, v: &Json, keys: &[&str], errors: &mut Vec<String>) {
    let present: Vec<&str> = keys
        .iter()
        .copied()
        .filter(|k| v.get(k).is_some())
        .collect();
    if present.len() != 1 {
        errors.push(format!(
            "{at}: needs exactly one of {}; got {}",
            keys.join(", "),
            if present.is_empty() {
                "none".into()
            } else {
                present.join(", ")
            }
        ));
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c))
}

fn query(at: &str, t: &Json, errors: &mut Vec<String>) -> bool {
    check_keys(at, t, TARGET_KEYS, errors);
    let bases: Vec<&str> = t
        .keys()
        .into_iter()
        .filter(|k| TARGET_BASES.contains(k))
        .collect();
    if bases.len() != 1 {
        errors.push(format!(
            "{at}: needs exactly one of {}; got {}",
            TARGET_BASES.join(", "),
            if bases.is_empty() {
                "none".into()
            } else {
                bases.join(", ")
            }
        ));
        return false;
    }
    if let Some(tag) = t.get("tag")
        && !tag.str().is_some_and(|s| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
    {
        errors.push(format!(
            "{at}.tag: must be an element name such as \"time\"; CSS selectors are not allowed"
        ));
        return false;
    }
    if let Some(w) = t.get("window")
        && w.str() != Some("popup")
    {
        errors.push(format!("{at}.window: must be \"popup\""));
        return false;
    }
    match t.get("in") {
        Some(inner) => query(&format!("{at}.in"), inner, errors),
        None => true,
    }
}

fn target(at: &str, v: Option<&Json>, errors: &mut Vec<String>) -> Option<Target> {
    let Some(t) = v else {
        errors.push(format!("{at}: missing \"target\""));
        return None;
    };
    let at = format!("{at}.target");
    let keys = t.keys();
    if keys.len() == 1 && keys[0] == "verify" {
        let Some(id) = t.get("verify").and_then(Json::str) else {
            errors.push(format!("{at}.verify: must be a string"));
            return None;
        };
        if !valid_id(id) {
            errors.push(format!(
                "{at}.verify: \"{id}\" may only use letters, digits, '.', '-' and '_'"
            ));
            return None;
        }
        return Some(Target::Verify(id.to_string()));
    }
    if keys.len() == 2 && t.get("role").is_some() && t.get("name").is_some() {
        let role = t.get("role").and_then(Json::str);
        let name = t.get("name").and_then(Json::str);
        if role.is_none() {
            errors.push(format!("{at}.role: must be a string"));
        }
        if name.is_none() {
            errors.push(format!("{at}.name: must be a string"));
        }
        return role
            .zip(name)
            .map(|(role, name)| Target::Role(role.to_string(), name.to_string()));
    }
    query(&at, t, errors).then(|| Target::Query(t.canonical()))
}

fn actions(at: &str, v: &Json, errors: &mut Vec<String>) -> Vec<Action> {
    let Some(list) = v.arr() else {
        errors.push(format!("{at}: must be a list"));
        return Vec::new();
    };
    let mut out = Vec::new();
    for (i, a) in list.iter().enumerate() {
        let at = format!("{at}[{i}]");
        if let Some(kind) = a.get("expect") {
            let Some(kind) = kind.str() else {
                errors.push(format!("{at}.expect: must be a string"));
                continue;
            };
            let Some((_, keys)) = CHECKS.iter().find(|(n, _)| *n == kind) else {
                errors.push(unknown(
                    &format!("{at}.expect"),
                    "check",
                    kind,
                    &CHECKS.iter().map(|x| x.0).collect::<Vec<_>>(),
                ));
                continue;
            };
            check_keys(&at, a, keys, errors);
            if keys.contains(&"target") {
                target(&at, a.get("target"), errors);
            }
            match kind {
                "url" => {
                    exactly_one(&at, a, &["glob", "regex"], errors);
                    opt_str(&at, a, "glob", errors);
                    opt_str(&at, a, "regex", errors);
                }
                "count" => {
                    need_nonneg_int(&at, a, "is", errors);
                }
                "text" => {
                    exactly_one(&at, a, &["is", "contains"], errors);
                    opt_str(&at, a, "is", errors);
                    opt_str(&at, a, "contains", errors);
                }
                "value" => {
                    need_str(&at, a, "is", errors);
                }
                "attr" => {
                    need_nonempty_str(&at, a, "name", errors);
                    exactly_one(&at, a, &["is", "has_word"], errors);
                    opt_str(&at, a, "is", errors);
                    opt_str(&at, a, "has_word", errors);
                }
                "list" => {
                    need_nonempty_str(&at, a, "attr", errors);
                    exactly_one(&at, a, &["is", "first"], errors);
                    if let Some(is_val) = a.get("is")
                        && is_val.arr().is_none()
                    {
                        errors.push(format!("{at}.is: must be an array"));
                    }
                    opt_str(&at, a, "first", errors);
                }
                "image" => {
                    need_nonneg_int(&at, a, "width", errors);
                    opt_nonneg_int(&at, a, "height", errors);
                }
                "http" => {
                    opt_str(&at, a, "path", errors);
                    exactly_one(&at, a, &["is", "length", "has"], errors);
                    opt_nonneg_int(&at, a, "length", errors);
                    if let Some(has_val) = a.get("has")
                        && !matches!(has_val, Json::Obj(_))
                    {
                        errors.push(format!("{at}.has: must be an object"));
                    }
                }
                _ => {}
            }
            let http = (kind == "http").then(|| {
                let url = need_str(&at, a, "get", errors).unwrap_or("").to_string();
                let header = opt_str(&at, a, "header", errors).unwrap_or("").to_string();
                (url, header)
            });
            out.push(Action::Expect {
                check: a.canonical(),
                http,
            });
            continue;
        }
        let Some(verb) = need_str(&at, a, "do", errors) else {
            continue;
        };
        let Some((_, keys)) = ACTIONS.iter().find(|(n, _)| *n == verb) else {
            errors.push(unknown(
                &format!("{at}.do"),
                "action",
                verb,
                &ACTIONS.iter().map(|x| x.0).collect::<Vec<_>>(),
            ));
            continue;
        };
        check_keys(&at, a, keys, errors);
        let action = match verb {
            "navigate" => need_str(&at, a, "url", errors).map(|u| Action::Navigate(u.to_string())),
            "advance" => need_num(&at, a, "ms", errors).map(|ms| Action::Advance(ms as u64)),
            "activate" => {
                let times = a.get("times").and_then(Json::num).unwrap_or(1.0) as u32;
                target(&at, a.get("target"), errors).map(|t| Action::Activate(t, times))
            }
            "type" => {
                let t = target(&at, a.get("target"), errors);
                let text = need_str(&at, a, "text", errors);
                t.zip(text).map(|(t, s)| Action::Type(t, s.to_string()))
            }
            "shot" => need_str(&at, a, "name", errors).map(|n| Action::Shot(n.to_string())),
            "fill" => {
                let t = target(&at, a.get("target"), errors);
                let text = need_str(&at, a, "text", errors);
                t.zip(text).map(|(t, s)| Action::Fill(t, s.to_string()))
            }
            "upload" => {
                let t = target(&at, a.get("target"), errors);
                let file = match a.get("file") {
                    Some(f @ Json::Obj(_)) => {
                        check_keys(
                            &format!("{at}.file"),
                            f,
                            &["name", "type", "text", "png"],
                            errors,
                        );
                        Some(f.canonical())
                    }
                    _ => {
                        errors.push(format!(
                            "{at}.file: must be {{\"name\", \"type\", \"text\" or \"png\"}}"
                        ));
                        None
                    }
                };
                t.zip(file).map(|(t, f)| Action::Upload(t, f))
            }
            "viewport" => {
                let w = need_num(&at, a, "width", errors);
                let h = need_num(&at, a, "height", errors);
                w.zip(h).map(|(w, h)| Action::Viewport(w as u32, h as u32))
            }
            "media" => Some(Action::Media(
                a.get("color_scheme")
                    .and_then(Json::str)
                    .unwrap_or("light")
                    .to_string(),
                a.get("reduced_motion")
                    .and_then(Json::str)
                    .unwrap_or("reduce")
                    .to_string(),
            )),
            "mark" => Some(Action::Mark),
            "popup" => need_str(&at, a, "url", errors).map(|u| Action::Popup(u.to_string())),
            "close_popup" => Some(Action::ClosePopup),
            "save" => need_str(&at, a, "name", errors).map(|n| Action::Save(n.to_string())),
            "call" => {
                let f = need_str(&at, a, "fn", errors);
                let arg = a.get("arg").and_then(Json::str).unwrap_or("");
                f.map(|f| Action::Call(f.to_string(), arg.to_string()))
            }
            _ => None,
        };
        out.extend(action);
    }
    out
}

fn str_list(
    at: &str,
    v: Option<&Json>,
    known: &[&str],
    what: &str,
    errors: &mut Vec<String>,
) -> Vec<String> {
    let Some(list) = v.and_then(Json::arr) else {
        errors.push(format!("{at}: must be a list of {what}s"));
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in list {
        match item.str() {
            Some(s) if known.is_empty() || known.contains(&s) => out.push(s.to_string()),
            Some(s) => errors.push(unknown(at, what, s, known)),
            None => errors.push(format!("{at}: items must be strings")),
        }
    }
    out
}

impl Case {
    pub fn from_json(v: &Json) -> Result<Case, Vec<String>> {
        let mut errors = Vec::new();
        check_keys("case", v, CASE_KEYS, &mut errors);
        let name = v
            .get("case")
            .and_then(Json::str)
            .unwrap_or("unnamed")
            .to_string();
        let world = v.get("world");
        let snapshot = world.and_then(|w| w.get("snapshot")).and_then(Json::str);
        if snapshot.is_none() {
            errors.push("world: missing \"snapshot\"".into());
        }
        if let Some(w) = world {
            check_keys("world", w, &["snapshot", "hash", "base"], &mut errors);
        }
        let base = world
            .and_then(|w| w.get("base"))
            .and_then(Json::str)
            .unwrap_or("")
            .trim_end_matches('/')
            .to_string();
        let world_hash = world
            .and_then(|w| w.get("hash"))
            .and_then(Json::str)
            .map(str::to_string);
        let seed = v.get("seed").and_then(Json::num).unwrap_or(0.0) as u64;
        let acts = v
            .get("actions")
            .map(|a| actions("actions", a, &mut errors))
            .unwrap_or_default();
        let mut forks = Vec::new();
        if let Some(f) = v.get("forks") {
            match f {
                Json::Obj(fields) => {
                    for (k, list) in fields {
                        forks.push((k.clone(), actions(&format!("forks.{k}"), list, &mut errors)));
                    }
                }
                _ => errors.push("forks: must be an object of named action lists".into()),
            }
        }
        let branch_names: Vec<String> = if forks.is_empty() {
            vec!["main".to_string()]
        } else {
            forks.iter().map(|f| f.0.clone()).collect()
        };
        let names: Vec<&str> = branch_names.iter().map(String::as_str).collect();
        let mut properties = Vec::new();
        for (i, p) in v
            .get("properties")
            .and_then(Json::arr)
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            let at = format!("properties[{i}]");
            let kind = PROPERTIES.iter().find(|(k, _)| p.get(k).is_some());
            let Some((kind, keys)) = kind else {
                let got = p.keys().first().copied().unwrap_or("");
                errors.push(unknown(
                    &at,
                    "property",
                    got,
                    &PROPERTIES.iter().map(|x| x.0).collect::<Vec<_>>(),
                ));
                continue;
            };
            check_keys(&at, p, keys, &mut errors);
            let branch = p.get("branch").and_then(Json::str).map(str::to_string);
            if let Some(b) = &branch
                && !names.contains(&b.as_str())
            {
                errors.push(unknown(&format!("{at}.branch"), "branch", b, &names));
            }
            let prop = match *kind {
                "same" => {
                    let branches = str_list(
                        &format!("{at}.same"),
                        p.get("same"),
                        &names,
                        "branch",
                        &mut errors,
                    );
                    if branches.len() < 2 {
                        errors.push(format!("{at}.same: needs at least two branches"));
                    }
                    let on = str_list(
                        &format!("{at}.on"),
                        p.get("on"),
                        OBSERVABLES,
                        "observable",
                        &mut errors,
                    );
                    Some(Property::Same { branches, on })
                }
                "absent" => {
                    let text = need_str(&at, p, "absent", &mut errors)
                        .unwrap_or("")
                        .to_string();
                    let places = str_list(
                        &format!("{at}.in"),
                        p.get("in"),
                        PLACES,
                        "place",
                        &mut errors,
                    );
                    Some(Property::Absent {
                        text,
                        places,
                        branch,
                    })
                }
                "budget" => {
                    let metric = need_str(&at, p, "budget", &mut errors)
                        .unwrap_or("")
                        .to_string();
                    if !METRICS.contains(&metric.as_str()) {
                        errors.push(unknown(&format!("{at}.budget"), "metric", &metric, METRICS));
                    }
                    let max = need_num(&at, p, "max", &mut errors).unwrap_or(0.0);
                    Some(Property::Budget {
                        metric,
                        max,
                        branch,
                    })
                }
                "text" => {
                    let t = target(&at, p.get("text"), &mut errors);
                    let id = match t {
                        Some(Target::Verify(id)) => id,
                        _ => {
                            errors.push(format!("{at}.text: needs {{\"verify\": id}}"));
                            String::new()
                        }
                    };
                    let is = need_str(&at, p, "is", &mut errors)
                        .unwrap_or("")
                        .to_string();
                    Some(Property::Text {
                        target: id,
                        is,
                        branch,
                    })
                }
                "logged" => {
                    let text = need_str(&at, p, "logged", &mut errors)
                        .unwrap_or("")
                        .to_string();
                    Some(Property::Logged { text, branch })
                }
                "frame" => {
                    let name = need_str(&at, p, "frame", &mut errors)
                        .unwrap_or("")
                        .to_string();
                    let is = need_str(&at, p, "is", &mut errors)
                        .unwrap_or("")
                        .to_string();
                    if is != "?" && (is.len() != 16 || !is.chars().all(|c| c.is_ascii_hexdigit())) {
                        errors.push(format!(
                            "{at}.is: must be a 16-digit frame hash, or \"?\" to record one"
                        ));
                    }
                    Some(Property::Frame { name, is, branch })
                }
                _ => None,
            };
            properties.extend(prop);
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        Ok(Case {
            name,
            snapshot: snapshot.unwrap().to_string(),
            world_hash,
            base,
            seed,
            actions: acts,
            forks,
            properties,
        })
    }

    fn url(&self, u: &str) -> String {
        if u.starts_with('/') {
            format!("{}{u}", self.base)
        } else {
            u.to_string()
        }
    }

    fn line(&self, a: &Action) -> String {
        let t = |t: &Target| match t {
            Target::Verify(id) => format!("verify {id}"),
            Target::Role(role, name) => format!("role {role} {name}"),
            Target::Query(q) => q.clone(),
        };
        let q = |t: &Target| match t {
            Target::Query(q) => q.clone(),
            Target::Role(role, name) => format!(
                "{{\"name\":{},\"role\":{}}}",
                super::json::quote(name),
                super::json::quote(role)
            ),
            Target::Verify(id) => format!(
                "{{\"attr\":\"data-verify\",\"is\":{}}}",
                super::json::quote(id)
            ),
        };
        match a {
            Action::Navigate(u) => format!("navigate {}", self.url(u)),
            Action::Advance(ms) => format!("advance {ms}"),
            Action::Activate(target @ Target::Verify(_), times) => {
                format!("activate {times} {}", t(target))
            }
            Action::Activate(target, times) => format!("tap {times} {}", q(target)),
            Action::Type(Target::Verify(id), text) => format!("type verify {id} {text}"),
            Action::Type(Target::Role(role, name), text) => {
                format!("type role {role} {name}\t{text}")
            }
            Action::Type(target, text) => format!("fill {}\t{text}", q(target)),
            Action::Fill(target, text) => format!("fill {}\t{text}", q(target)),
            Action::Upload(target, file) => format!("upload {}\t{file}", q(target)),
            Action::Expect { check, http: None } if poll_checks() => {
                format!("expect 10000 {check}")
            }
            Action::Expect {
                check,
                http: Some((url, header)),
            } if poll_checks() => format!("expecthttp 10000 {}\t{header}\t{check}", self.url(url)),
            Action::Expect { check, http: None } => format!("check {check}"),
            Action::Expect {
                check,
                http: Some((url, header)),
            } => format!("checkhttp {}\t{header}\t{check}", self.url(url)),
            Action::Viewport(w, h) => format!("viewport {w} {h}"),
            Action::Media(scheme, motion) => {
                format!("media prefers-color-scheme={scheme} prefers-reduced-motion={motion}")
            }
            Action::Mark => "mark".into(),
            Action::Popup(u) => format!("popup {}", self.url(u)),
            Action::ClosePopup => "closepopup".into(),
            Action::Save(n) => format!("savefull {n}"),
            Action::Shot(n) => format!("shot {n}"),
            Action::Call(f, arg) => format!("call {f} {arg}"),
        }
    }

    fn lines(&self, actions: &[Action]) -> Vec<String> {
        let mut out = Vec::new();
        for a in actions {
            out.push(self.line(a));
            if !self.base.is_empty()
                && !poll_checks()
                && !matches!(
                    a,
                    Action::Expect { .. } | Action::Mark | Action::Save(_) | Action::Shot(_)
                )
            {
                out.push("settle".into());
            }
        }
        out
    }

    pub fn branch_lines(&self) -> Vec<(String, Vec<String>)> {
        let base = self.lines(&self.actions);
        let forks: Vec<(String, Vec<String>)> = if self.forks.is_empty() {
            vec![("main".to_string(), Vec::new())]
        } else {
            self.forks
                .iter()
                .map(|(n, a)| (n.clone(), self.lines(a)))
                .collect()
        };
        forks
            .into_iter()
            .map(|(name, extra)| {
                let web = !self.base.is_empty();
                let mut lines = if web {
                    vec!["netwatch".to_string()]
                } else {
                    Vec::new()
                };
                lines.extend(base.clone());
                lines.extend(extra);
                if web {
                    lines.push("offsite".into());
                }
                let mut textof: Vec<&str> = Vec::new();
                let mut need_text = false;
                let mut need_dom = false;
                let mut need_final_shot = false;
                for p in &self.properties {
                    match p {
                        Property::Text { target, branch, .. }
                            if branch.as_ref().is_none_or(|b| *b == name) =>
                        {
                            if !textof.contains(&target.as_str()) {
                                textof.push(target.as_str());
                            }
                        }
                        Property::Same { branches, on } if branches.contains(&name) => {
                            need_text |= on.iter().any(|o| o == "text");
                            need_dom |= on.iter().any(|o| o == "dom");
                            need_final_shot |= on.iter().any(|o| o == "frame:final");
                        }
                        Property::Frame {
                            name: frame_name,
                            branch,
                            ..
                        } if frame_name == "final"
                            && branch.as_ref().is_none_or(|b| *b == name) =>
                        {
                            need_final_shot = true;
                        }
                        _ => {}
                    }
                }
                for target in textof {
                    lines.push(format!("observe textof {target}"));
                }
                if need_text {
                    lines.push("observe text".into());
                }
                if need_dom {
                    lines.push("observe dom".into());
                }
                if need_final_shot {
                    lines.push("shot final".into());
                }
                (name, lines)
            })
            .collect()
    }

    pub fn memory_needles(&self, branch: &str) -> Vec<String> {
        self.properties
            .iter()
            .filter_map(|p| match p {
                Property::Absent {
                    text,
                    places,
                    branch: b,
                } if places.iter().any(|p| p == "memory")
                    && b.as_ref().is_none_or(|b| b == branch) =>
                {
                    Some(text.clone())
                }
                _ => None,
            })
            .collect()
    }
}

fn scope<'a>(
    branches: &'a [(&'a str, &'a Branch)],
    only: &Option<String>,
) -> Vec<&'a (&'a str, &'a Branch)> {
    branches
        .iter()
        .filter(|(n, _)| only.as_ref().is_none_or(|b| b == n))
        .collect()
}

impl Property {
    pub fn check(&self, branches: &[(&str, &Branch)]) -> (bool, String) {
        match self {
            Property::Same {
                branches: names,
                on,
            } => {
                let mut diffs = Vec::new();
                for o in on {
                    let key = if o == "frame:final" {
                        "frame:final".to_string()
                    } else {
                        o.clone()
                    };
                    let values: Vec<(&str, String)> = names
                        .iter()
                        .map(|n| {
                            let b = branches.iter().find(|(bn, _)| bn == n).map(|x| x.1);
                            (
                                n.as_str(),
                                b.and_then(|b| b.obs.get(&key).cloned())
                                    .unwrap_or_else(|| "<missing>".into()),
                            )
                        })
                        .collect();
                    if values.iter().any(|v| v.1 != values[0].1) {
                        diffs.push(format!(
                            "{o} differs ({})",
                            values
                                .iter()
                                .map(|(n, v)| format!("{n}={v}"))
                                .collect::<Vec<_>>()
                                .join(" ")
                        ));
                    }
                }
                let what = format!("same [{}] on {}", names.join(" "), on.join(","));
                if diffs.is_empty() {
                    (true, what)
                } else {
                    (false, format!("{what}: {}", diffs.join("; ")))
                }
            }
            Property::Absent {
                text,
                places,
                branch,
            } => {
                let mut found = Vec::new();
                for (n, b) in scope(branches, branch) {
                    if places.iter().any(|p| p == "console") {
                        let hits = b
                            .console
                            .iter()
                            .filter(|l| l.contains(text.as_str()))
                            .count();
                        if hits > 0 {
                            found.push(format!("{n}: {hits} console line(s)"));
                        }
                    }
                    if let Some(&hits) = b.memory_hits.get(text)
                        && hits > 0
                    {
                        found.push(format!("{n}: {hits} copies in guest memory"));
                    }
                }
                let what = format!("absent \"{text}\" in {}", places.join(","));
                if found.is_empty() {
                    (true, what)
                } else {
                    (false, format!("{what}: found {}", found.join("; ")))
                }
            }
            Property::Budget {
                metric,
                max,
                branch,
            } => {
                let mut over = Vec::new();
                let mut seen = Vec::new();
                for (n, b) in scope(branches, branch) {
                    let v = match metric.as_str() {
                        "exits" => b.exits as f64,
                        "wakes" => b.wakes as f64,
                        "guest_ms" => b.guest_ms,
                        _ => b.host_ms,
                    };
                    seen.push(format!("{n}={v:.1}"));
                    if v > *max {
                        over.push(format!("{n}={v:.1}"));
                    }
                }
                let what = format!("budget {metric} <= {max} ({})", seen.join(" "));
                if over.is_empty() {
                    (true, what)
                } else {
                    (false, format!("{what}: over in {}", over.join(" ")))
                }
            }
            Property::Logged { text, branch } => {
                let missing: Vec<&str> = scope(branches, branch)
                    .iter()
                    .filter(|(_, b)| !b.console.iter().any(|l| l.contains(text.as_str())))
                    .map(|(n, _)| *n)
                    .collect();
                let what = format!("logged \"{text}\"");
                if missing.is_empty() {
                    (true, what)
                } else {
                    (false, format!("{what}: not in {}", missing.join(", ")))
                }
            }
            Property::Frame { name, is, branch } => {
                let key = format!("frame:{name}");
                let got: Vec<(&str, &str)> = scope(branches, branch)
                    .iter()
                    .map(|(n, b)| {
                        (
                            *n,
                            b.obs.get(&key).map(String::as_str).unwrap_or("<missing>"),
                        )
                    })
                    .collect();
                let list = got
                    .iter()
                    .map(|(n, v)| format!("{n}={v}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                if is == "?" {
                    return (true, format!("frame {name} recorded: {list}"));
                }
                let wrong: Vec<_> = got.iter().filter(|(_, v)| v != is).collect();
                let what = format!("frame {name} is {is}");
                if wrong.is_empty() {
                    (true, what)
                } else {
                    (false, format!("{what}: got {list}"))
                }
            }
            Property::Text { target, is, branch } => {
                let key = format!("textof:{target}");
                let mut wrong = Vec::new();
                for (n, b) in scope(branches, branch) {
                    let got = b.obs.get(&key).map(String::as_str).unwrap_or("<missing>");
                    if got != is {
                        wrong.push(format!("{n}: \"{got}\""));
                    }
                }
                let what = format!("text of {target} is \"{is}\"");
                if wrong.is_empty() {
                    (true, what)
                } else {
                    (false, format!("{what}: got {}", wrong.join("; ")))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_case(src: &str) -> Case {
        let json = Json::parse(src).expect("valid JSON");
        Case::from_json(&json).expect("valid case")
    }

    #[test]
    fn logged_and_final_frame_emits_only_shot_final() {
        for is in ["?", "0123456789abcdef"] {
            let case = parse_case(&format!(
                r#"{{
                    "case": "journey",
                    "world": {{ "snapshot": "target/snap-warm" }},
                    "actions": [
                        {{ "do": "call", "fn": "start", "arg": "clean" }},
                        {{ "do": "advance", "ms": 8000 }}
                    ],
                    "properties": [
                        {{ "logged": "GLIMPSE VERDICT pass" }},
                        {{ "frame": "final", "is": "{is}" }}
                    ]
                }}"#
            ));
            let branches = case.branch_lines();
            assert_eq!(branches.len(), 1);
            assert_eq!(branches[0].0, "main");
            assert_eq!(
                branches[0].1,
                vec!["call start clean", "advance 8000", "shot final"]
            );
        }
    }

    #[test]
    fn same_on_all_observables_and_text_preserves_order() {
        let case = parse_case(
            r#"{
                "case": "pay-double-click",
                "world": { "snapshot": "target/snap-warm" },
                "actions": [
                    { "do": "navigate", "url": "file:///pay.html" },
                    { "do": "type", "target": { "verify": "checkout.card" }, "text": "4242" }
                ],
                "forks": {
                    "once": [
                        { "do": "activate", "target": { "role": "button", "name": "Pay" } },
                        { "do": "advance", "ms": 1000 }
                    ],
                    "twice": [
                        { "do": "activate", "target": { "role": "button", "name": "Pay" }, "times": 2 },
                        { "do": "advance", "ms": 1000 }
                    ]
                },
                "properties": [
                    { "same": ["once", "twice"], "on": ["text", "dom", "frame:final"] },
                    { "text": { "verify": "checkout.status" }, "is": "Charged 1 time" },
                    { "absent": "4242", "in": ["console"] },
                    { "budget": "host_ms", "max": 500 }
                ]
            }"#,
        );
        let branches = case.branch_lines();
        assert_eq!(branches.len(), 2);
        assert_eq!(branches[0].0, "once");
        assert_eq!(
            branches[0].1,
            vec![
                "navigate file:///pay.html",
                "type verify checkout.card 4242",
                "tap 1 {\"name\":\"Pay\",\"role\":\"button\"}",
                "advance 1000",
                "observe textof checkout.status",
                "observe text",
                "observe dom",
                "shot final",
            ]
        );
        assert_eq!(branches[1].0, "twice");
        assert_eq!(
            branches[1].1,
            vec![
                "navigate file:///pay.html",
                "type verify checkout.card 4242",
                "tap 2 {\"name\":\"Pay\",\"role\":\"button\"}",
                "advance 1000",
                "observe textof checkout.status",
                "observe text",
                "observe dom",
                "shot final",
            ]
        );
    }

    #[test]
    fn absent_and_budget_only_emit_no_end_of_branch_observables() {
        let case = parse_case(
            r#"{
                "case": "budget-and-absent",
                "world": { "snapshot": "target/snap-warm" },
                "actions": [
                    { "do": "navigate", "url": "file:///pay.html" },
                    { "do": "advance", "ms": 500 }
                ],
                "properties": [
                    { "absent": "secret", "in": ["console", "memory"] },
                    { "budget": "host_ms", "max": 500 }
                ]
            }"#,
        );
        let branches = case.branch_lines();
        assert_eq!(branches.len(), 1);
        assert_eq!(branches[0].0, "main");
        assert_eq!(
            branches[0].1,
            vec!["navigate file:///pay.html", "advance 500"]
        );
    }

    #[test]
    fn multi_branch_subset_scopes_observables_per_branch() {
        let case = parse_case(
            r#"{
                "case": "multi-branch-subset",
                "world": { "snapshot": "target/snap-warm" },
                "actions": [
                    { "do": "navigate", "url": "file:///app.html" }
                ],
                "forks": {
                    "a": [{ "do": "advance", "ms": 100 }],
                    "b": [{ "do": "advance", "ms": 200 }],
                    "c": [{ "do": "shot", "name": "mid" }, { "do": "advance", "ms": 300 }]
                },
                "properties": [
                    { "same": ["a", "b"], "on": ["text"] },
                    { "frame": "final", "is": "?", "branch": "b" },
                    { "frame": "mid", "is": "0123456789abcdef", "branch": "c" },
                    { "text": { "verify": "status.a" }, "is": "ok", "branch": "a" },
                    { "logged": "done", "branch": "c" }
                ]
            }"#,
        );
        let branches = case.branch_lines();
        assert_eq!(branches.len(), 3);
        assert_eq!(branches[0].0, "a");
        assert_eq!(
            branches[0].1,
            vec![
                "navigate file:///app.html",
                "advance 100",
                "observe textof status.a",
                "observe text"
            ]
        );
        assert_eq!(branches[1].0, "b");
        assert_eq!(
            branches[1].1,
            vec![
                "navigate file:///app.html",
                "advance 200",
                "observe text",
                "shot final"
            ]
        );
        assert_eq!(branches[2].0, "c");
        assert_eq!(
            branches[2].1,
            vec!["navigate file:///app.html", "shot mid", "advance 300"]
        );
    }

    #[test]
    fn textof_deduplicates_preserving_first_seen_order() {
        let case = parse_case(
            r#"{
                "case": "dedup-textof",
                "world": { "snapshot": "target/snap-warm" },
                "actions": [
                    { "do": "advance", "ms": 10 }
                ],
                "properties": [
                    { "text": { "verify": "second" }, "is": "2" },
                    { "text": { "verify": "first" }, "is": "1" },
                    { "text": { "verify": "second" }, "is": "2" },
                    { "text": { "verify": "third" }, "is": "3" },
                    { "text": { "verify": "first" }, "is": "1", "branch": "main" }
                ]
            }"#,
        );
        let branches = case.branch_lines();
        assert_eq!(branches.len(), 1);
        assert_eq!(
            branches[0].1,
            vec![
                "advance 10",
                "observe textof second",
                "observe textof first",
                "observe textof third"
            ]
        );
    }

    #[test]
    fn regression_never_emits_unused_end_of_branch_observables() {
        let case = parse_case(
            r#"{
                "case": "no-unused-observables",
                "world": { "snapshot": "target/snap-warm" },
                "actions": [
                    { "do": "advance", "ms": 50 }
                ],
                "forks": {
                    "only_dom": [],
                    "only_text": [],
                    "only_frame": [],
                    "none": []
                },
                "properties": [
                    { "same": ["only_dom", "only_text"], "on": ["dom"] },
                    { "same": ["only_text", "only_frame"], "on": ["text"] },
                    { "frame": "final", "is": "?", "branch": "only_frame" },
                    { "logged": "ok", "branch": "none" },
                    { "absent": "err", "in": ["console"], "branch": "none" },
                    { "budget": "exits", "max": 1000, "branch": "none" },
                    { "text": { "verify": "el" }, "is": "v", "branch": "none" }
                ]
            }"#,
        );
        let by_name: std::collections::BTreeMap<String, Vec<String>> =
            case.branch_lines().into_iter().collect();

        assert!(!by_name["only_dom"].contains(&"observe text".to_string()));
        assert!(by_name["only_dom"].contains(&"observe dom".to_string()));
        assert!(!by_name["only_dom"].contains(&"shot final".to_string()));

        assert!(by_name["only_text"].contains(&"observe text".to_string()));
        assert!(by_name["only_text"].contains(&"observe dom".to_string()));
        assert!(!by_name["only_text"].contains(&"shot final".to_string()));

        assert!(by_name["only_frame"].contains(&"observe text".to_string()));
        assert!(!by_name["only_frame"].contains(&"observe dom".to_string()));
        assert!(by_name["only_frame"].contains(&"shot final".to_string()));

        assert!(!by_name["none"].contains(&"observe text".to_string()));
        assert!(!by_name["none"].contains(&"observe dom".to_string()));
        assert!(!by_name["none"].contains(&"shot final".to_string()));
    }

    #[test]
    fn web_case_settles_and_observes_only_what_properties_need() {
        let case = parse_case(
            r#"{
                "case": "web",
                "world": { "snapshot": "target/snap-warm", "base": "http://app.test/" },
                "actions": [
                    { "do": "navigate", "url": "/pay" },
                    { "expect": "visible", "target": { "verify": "pay.status" } },
                    { "do": "shot", "name": "mid" }
                ],
                "properties": [
                    { "text": { "verify": "pay.status" }, "is": "Paid" },
                    { "frame": "final", "is": "?" }
                ]
            }"#,
        );
        let branches = case.branch_lines();
        assert_eq!(branches.len(), 1);
        let lines = &branches[0].1;
        assert_eq!(lines[0], "netwatch");
        assert_eq!(lines[1], "navigate http://app.test/pay");
        assert_eq!(lines[2], "settle");
        assert!(lines[3].starts_with("check "));
        assert_eq!(
            lines[4..],
            [
                "shot mid",
                "offsite",
                "observe textof pay.status",
                "shot final"
            ]
        );
    }

    fn parse_case_errors(action_json: &str) -> Vec<String> {
        let src = format!(
            r#"{{
                "case": "check-test",
                "world": {{ "snapshot": "target/snap-warm", "base": "http://app.test" }},
                "actions": [ {action_json} ]
            }}"#
        );
        let json = Json::parse(&src).expect("valid JSON");
        match Case::from_json(&json) {
            Ok(_) => panic!("expected validation failure for {action_json}"),
            Err(errors) => errors,
        }
    }

    fn parse_case_ok(action_json: &str) -> Case {
        let src = format!(
            r#"{{
                "case": "check-test",
                "world": {{ "snapshot": "target/snap-warm", "base": "http://app.test" }},
                "actions": [ {action_json} ]
            }}"#
        );
        parse_case(&src)
    }

    #[test]
    fn expect_checks_reject_missing_conflicting_and_mistyped_matchers() {
        let cases: &[(&str, &str)] = &[
            // url
            (
                r#"{ "expect": "url" }"#,
                "actions[0]: needs exactly one of glob, regex",
            ),
            (
                r#"{ "expect": "url", "glob": "**/a", "regex": "a" }"#,
                "actions[0]: needs exactly one of glob, regex",
            ),
            (
                r#"{ "expect": "url", "glob": 123 }"#,
                "actions[0].glob: must be a string",
            ),
            (
                r#"{ "expect": "url", "regex": true }"#,
                "actions[0].regex: must be a string",
            ),
            // count
            (
                r#"{ "expect": "count", "target": { "role": "alert" } }"#,
                "actions[0]: missing \"is\"",
            ),
            (
                r#"{ "expect": "count", "target": { "role": "alert" }, "is": -1 }"#,
                "actions[0].is: must be a non-negative integer",
            ),
            (
                r#"{ "expect": "count", "target": { "role": "alert" }, "is": 1.5 }"#,
                "actions[0].is: must be a non-negative integer",
            ),
            (
                r#"{ "expect": "count", "target": { "role": "alert" }, "is": "1" }"#,
                "actions[0].is: must be a non-negative integer",
            ),
            // text
            (
                r#"{ "expect": "text", "target": { "role": "alert" } }"#,
                "actions[0]: needs exactly one of is, contains",
            ),
            (
                r#"{ "expect": "text", "target": { "role": "alert" }, "is": "a", "contains": "b" }"#,
                "actions[0]: needs exactly one of is, contains",
            ),
            (
                r#"{ "expect": "text", "target": { "role": "alert" }, "is": 42 }"#,
                "actions[0].is: must be a string",
            ),
            (
                r#"{ "expect": "text", "target": { "role": "alert" }, "contains": false }"#,
                "actions[0].contains: must be a string",
            ),
            // value
            (
                r#"{ "expect": "value", "target": { "label": "Email" } }"#,
                "actions[0]: missing \"is\"",
            ),
            (
                r#"{ "expect": "value", "target": { "label": "Email" }, "is": 7 }"#,
                "actions[0].is: must be a string",
            ),
            // attr
            (
                r#"{ "expect": "attr", "target": { "page": true }, "is": "true" }"#,
                "actions[0]: missing \"name\"",
            ),
            (
                r#"{ "expect": "attr", "target": { "page": true }, "name": "", "is": "true" }"#,
                "actions[0].name: must be a non-empty string",
            ),
            (
                r#"{ "expect": "attr", "target": { "page": true }, "name": 1, "is": "true" }"#,
                "actions[0].name: must be a string",
            ),
            (
                r#"{ "expect": "attr", "target": { "page": true }, "name": "class" }"#,
                "actions[0]: needs exactly one of is, has_word",
            ),
            (
                r#"{ "expect": "attr", "target": { "page": true }, "name": "class", "is": "dark", "has_word": "dark" }"#,
                "actions[0]: needs exactly one of is, has_word",
            ),
            (
                r#"{ "expect": "attr", "target": { "page": true }, "name": "class", "is": true }"#,
                "actions[0].is: must be a string",
            ),
            (
                r#"{ "expect": "attr", "target": { "page": true }, "name": "class", "has_word": 5 }"#,
                "actions[0].has_word: must be a string",
            ),
            // list
            (
                r#"{ "expect": "list", "target": { "tag": "li" }, "first": "a" }"#,
                "actions[0]: missing \"attr\"",
            ),
            (
                r#"{ "expect": "list", "target": { "tag": "li" }, "attr": "", "first": "a" }"#,
                "actions[0].attr: must be a non-empty string",
            ),
            (
                r#"{ "expect": "list", "target": { "tag": "li" }, "attr": "id" }"#,
                "actions[0]: needs exactly one of is, first",
            ),
            (
                r#"{ "expect": "list", "target": { "tag": "li" }, "attr": "id", "is": ["a"], "first": "a" }"#,
                "actions[0]: needs exactly one of is, first",
            ),
            (
                r#"{ "expect": "list", "target": { "tag": "li" }, "attr": "id", "is": "a" }"#,
                "actions[0].is: must be an array",
            ),
            (
                r#"{ "expect": "list", "target": { "tag": "li" }, "attr": "id", "first": 1 }"#,
                "actions[0].first: must be a string",
            ),
            // image
            (
                r#"{ "expect": "image", "target": { "tag": "img" } }"#,
                "actions[0]: missing \"width\"",
            ),
            (
                r#"{ "expect": "image", "target": { "tag": "img" }, "width": -10 }"#,
                "actions[0].width: must be a non-negative integer",
            ),
            (
                r#"{ "expect": "image", "target": { "tag": "img" }, "width": 12.5 }"#,
                "actions[0].width: must be a non-negative integer",
            ),
            (
                r#"{ "expect": "image", "target": { "tag": "img" }, "width": 64, "height": "64" }"#,
                "actions[0].height: must be a non-negative integer",
            ),
            (
                r#"{ "expect": "image", "target": { "tag": "img" }, "width": 64, "height": -1 }"#,
                "actions[0].height: must be a non-negative integer",
            ),
            // http
            (
                r#"{ "expect": "http", "is": { "ok": true } }"#,
                "actions[0]: missing \"get\"",
            ),
            (
                r#"{ "expect": "http", "get": 123, "is": { "ok": true } }"#,
                "actions[0].get: must be a string",
            ),
            (
                r#"{ "expect": "http", "get": "/api/health", "header": 123, "is": true }"#,
                "actions[0].header: must be a string",
            ),
            (
                r#"{ "expect": "http", "get": "/api/health", "path": 123, "is": true }"#,
                "actions[0].path: must be a string",
            ),
            (
                r#"{ "expect": "http", "get": "/api/health" }"#,
                "actions[0]: needs exactly one of is, length, has",
            ),
            (
                r#"{ "expect": "http", "get": "/api/health", "is": [], "length": 0 }"#,
                "actions[0]: needs exactly one of is, length, has",
            ),
            (
                r#"{ "expect": "http", "get": "/api/health", "length": -1 }"#,
                "actions[0].length: must be a non-negative integer",
            ),
            (
                r#"{ "expect": "http", "get": "/api/health", "length": 1.2 }"#,
                "actions[0].length: must be a non-negative integer",
            ),
            (
                r#"{ "expect": "http", "get": "/api/health", "has": ["not-obj"] }"#,
                "actions[0].has: must be an object",
            ),
        ];

        for (action_json, want) in cases {
            let errors = parse_case_errors(action_json);
            assert!(
                errors.iter().any(|e| e.contains(want)),
                "for {action_json}, expected error containing {want:?}, got {errors:?}"
            );
        }
    }

    #[test]
    fn expect_checks_accept_valid_forms_and_preserve_wire_format() {
        let valid = [
            r#"{ "expect": "url", "glob": "**/dashboard" }"#,
            r#"{ "expect": "url", "regex": "^https?://" }"#,
            r#"{ "expect": "count", "target": { "role": "alert" }, "is": 0 }"#,
            r#"{ "expect": "text", "target": { "role": "alert" }, "is": "" }"#,
            r#"{ "expect": "text", "target": { "role": "alert" }, "contains": "ok" }"#,
            r#"{ "expect": "value", "target": { "label": "Email" }, "is": "a@b.test" }"#,
            r#"{ "expect": "attr", "target": { "page": true }, "name": "data-ready", "is": "true" }"#,
            r#"{ "expect": "attr", "target": { "page": true }, "name": "class", "has_word": "dark" }"#,
            r#"{ "expect": "list", "target": { "tag": "li" }, "attr": "id", "is": [] }"#,
            r#"{ "expect": "list", "target": { "tag": "li" }, "attr": "id", "first": "a" }"#,
            r#"{ "expect": "image", "target": { "tag": "img" }, "width": 256 }"#,
            r#"{ "expect": "image", "target": { "tag": "img" }, "width": 256, "height": 128 }"#,
            r#"{ "expect": "http", "get": "/api/health", "is": null }"#,
            r#"{ "expect": "http", "get": "/api/items", "header": "x-test: 1", "path": "data", "length": 0 }"#,
            r#"{ "expect": "http", "get": "/api/items", "path": "data", "has": { "id": 1 } }"#,
        ];
        for action_json in valid {
            let case = parse_case_ok(action_json);
            let lines = &case.branch_lines()[0].1;
            assert!(
                lines[1].starts_with("check ") || lines[1].starts_with("checkhttp "),
                "unexpected wire line for {action_json}: {}",
                lines[1]
            );
        }
    }

    #[test]
    fn target_routing_accepts_nameless_role_and_rejects_dual_base() {
        let case = parse_case_ok(r#"{ "expect": "visible", "target": { "role": "alert" } }"#);
        let lines = &case.branch_lines()[0].1;
        assert_eq!(
            lines[1],
            r#"check {"expect":"visible","target":{"role":"alert"}}"#
        );

        let tap_case = parse_case_ok(r#"{ "do": "activate", "target": { "role": "alert" } }"#);
        assert_eq!(tap_case.branch_lines()[0].1[1], r#"tap 1 {"role":"alert"}"#);

        let dual_errors = parse_case_errors(
            r#"{ "expect": "visible", "target": { "verify": "x", "role": "button" } }"#,
        );
        assert!(
            dual_errors
                .iter()
                .any(|e| e.contains("actions[0].target: needs exactly one of")
                    && e.contains("got verify, role")),
            "unexpected errors: {dual_errors:?}"
        );

        let bad_verify = parse_case_errors(r#"{ "do": "activate", "target": { "verify": 123 } }"#);
        assert!(
            bad_verify
                .iter()
                .any(|e| e.contains("actions[0].target.verify: must be a string")),
            "unexpected errors: {bad_verify:?}"
        );

        let bad_role_name = parse_case_errors(
            r#"{ "do": "activate", "target": { "role": "button", "name": 123 } }"#,
        );
        assert!(
            bad_role_name
                .iter()
                .any(|e| e.contains("actions[0].target.name: must be a string")),
            "unexpected errors: {bad_role_name:?}"
        );
    }

    #[test]
    fn unknown_does_not_alias_fill_to_type_but_keeps_input() {
        let known = &["type", "activate"];
        let fill_msg = unknown("actions[0].do", "action", "fill", known);
        assert!(
            !fill_msg.contains("did you mean \"type\""),
            "unexpected suggestion for fill: {fill_msg}"
        );
        let input_msg = unknown("actions[0].do", "action", "input", known);
        assert!(
            input_msg.contains("did you mean \"type\""),
            "expected suggestion for input: {input_msg}"
        );
    }

    #[test]
    fn all_quayside_cases_validate_cleanly() {
        fn collect_json(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).expect("read case dir") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    collect_json(&path, out);
                } else if path.extension().and_then(|e| e.to_str()) == Some("json") {
                    out.push(path);
                }
            }
        }

        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("worlds/quayside/app/cases");
        let mut files = Vec::new();
        collect_json(&dir, &mut files);
        files.sort();
        assert_eq!(files.len(), 28, "expected 28 Quayside case files");

        for path in &files {
            let text = std::fs::read_to_string(path).expect("read case file");
            let json = Json::parse(&text)
                .unwrap_or_else(|e| panic!("failed to parse {}: {e}", path.display()));
            Case::from_json(&json)
                .unwrap_or_else(|errs| panic!("failed to validate {}: {errs:?}", path.display()));
        }
    }
}
