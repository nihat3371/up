use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::error::Error;
use std::sync::OnceLock;

use regex::Regex;
use rusqlite::{params, Connection};
use serde::Serialize;

use crate::db::build_own_spans;
use crate::timeutil::{
    day_dk_from_ts, day_key_from_dk, day_shift_sec, for_each_day_piece, py_round_i64,
};

/// Match Python's `str.isspace()` (Unicode whitespace + ASCII file/group/record/unit separators).
#[inline]
fn is_py_space(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\x1c'..='\x1f')
}

#[inline]
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(is_py_space)
}

/// Literal port of `metrics.py:fold`.
pub fn fold(s: &str) -> String {
    let mut mapped = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            'İ' | 'I' | 'ı' => mapped.push('i'),
            '\u{0307}' => {}
            'Ş' | 'ş' => mapped.push('s'),
            'Ğ' | 'ğ' => mapped.push('g'),
            'Ç' | 'ç' => mapped.push('c'),
            'Ö' | 'ö' => mapped.push('o'),
            'Ü' | 'ü' => mapped.push('u'),
            _ => mapped.push(ch),
        }
    }
    mapped.to_lowercase()
}

struct Rules {
    browser_apps: HashSet<&'static str>,
    sys_apps: HashSet<&'static str>,
    work_apps: HashSet<&'static str>,
    office_apps: HashSet<&'static str>,
    game_apps: HashSet<&'static str>,
    video_apps: HashSet<&'static str>,
    social_apps: HashSet<&'static str>,
    torrent_apps: HashSet<&'static str>,
    game_re: Regex,
    suffix_re: Regex,
    split_re: Regex,
    work_title: Vec<String>,
    office_title: Vec<String>,
    career_title: Vec<String>,
    game_title: Vec<String>,
    video_title: Vec<String>,
    social_title: Vec<String>,
    shop_title: Vec<String>,
}

fn kw(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| fold(s)).collect()
}

fn rules() -> &'static Rules {
    static RULES: OnceLock<Rules> = OnceLock::new();
    RULES.get_or_init(|| Rules {
        browser_apps: [
            "firefox.exe",
            "chrome.exe",
            "zen.exe",
            "opera.exe",
            "msedge.exe",
            "brave.exe",
        ]
        .into_iter()
        .collect(),
        sys_apps: [
            "explorer.exe",
            "lockapp.exe",
            "startmenuexperiencehost.exe",
            "shellexperiencehost.exe",
            "searchapp.exe",
            "searchhost.exe",
            "applicationframehost.exe",
            "nvidia overlay.exe",
            "creative cloud helper.exe",
            "taskmgr.exe",
            "systemsettings.exe",
        ]
        .into_iter()
        .collect(),
        work_apps: [
            "claude.exe",
            "code.exe",
            "antigravity.exe",
            "windowsterminal.exe",
            "powershell.exe",
            "pwsh.exe",
            "cmd.exe",
            "hermes.exe",
            "node.exe",
            "studio64.exe",
            "cursor.exe",
        ]
        .into_iter()
        .collect(),
        office_apps: [
            "excel.exe",
            "winword.exe",
            "powerpnt.exe",
            "afterfx.exe",
            "photoshop.exe",
            "adobe premiere pro.exe",
            "illustrator.exe",
            "canva.exe",
            "acrobat.exe",
            "acrord32.exe",
        ]
        .into_iter()
        .collect(),
        game_apps: [
            "league of legends.exe",
            "leagueclientux.exe",
            "leagueclient.exe",
            "riotclientservices.exe",
            "riot client.exe",
            "victoria3.exe",
            "eu4.exe",
            "ck3.exe",
            "hoi4.exe",
            "dontstarve_steam_x64.exe",
            "tld.exe",
            "kingdomcome.exe",
            "lor.exe",
            "kenshi_gog_x64.exe",
            "re_kenshi.exe",
            "mb_warband.exe",
            "speed2.exe",
            "eldenring.exe",
            "bf1.exe",
            "cyberpunk2077.exe",
            "suzerain.exe",
            "oriwotw.exe",
            "steam.exe",
            "steamwebhelper.exe",
            "epicgameslauncher.exe",
            "galaxyclient.exe",
        ]
        .into_iter()
        .collect(),
        video_apps: ["vlc.exe", "mpc-hc64.exe", "netflix.exe"]
            .into_iter()
            .collect(),
        social_apps: ["discord.exe", "whatsapp.exe", "telegram.exe"]
            .into_iter()
            .collect(),
        torrent_apps: [
            "qbittorrent.exe",
            "btweb.exe",
            "utorrent.exe",
            "bittorrent.exe",
        ]
        .into_iter()
        .collect(),
        game_re: Regex::new(r"(game|bannerlord|witcher|skyrim|fallout|stellaris|rimworld|tft)")
            .unwrap(),
        suffix_re: Regex::new(
            r"(?i)\s*[—–-]\s*(?:Mozilla Firefox|Google Chrome|Zen Browser|Opera)\s*$",
        )
        .unwrap(),
        split_re: Regex::new(r" - | — | \| | · ").unwrap(),
        work_title: kw(&[
            "Claude",
            "ChatGPT",
            "Gemini",
            "AI Studio",
            "OpenCode",
            "GitHub",
            "Expo",
            "Firebase",
            "Netlify",
            "Stack Overflow",
            "localhost",
            "DeepSeek",
            "Anthropic",
            "ElevenLabs",
        ]),
        office_title: kw(&[
            "Etsy",
            "Google Sheets",
            "E-Tablolar",
            "Google Docs",
            "Dokümanlar",
            "Google Slides",
            "Slaytlar",
            "Sunum",
            "Google Drive",
            "Meta Business",
            "Ads Manager",
            "Reklam Yöneticisi",
            "Meta ads",
            "Google Ads",
            "Canva",
            "Outlook",
            "Gmail",
            ".pdf",
            "LinkedIn Learning",
            "Udemy",
            "Coursera",
            "Learn new skills",
            "Üniversitesi",
            "Case Study",
            "Marketing",
        ]),
        career_title: kw(&["LinkedIn", "Kariyer.net", "Indeed", "Glassdoor"]),
        game_title: kw(&[
            "Nexus Mods",
            "Fandom",
            "Mods and community",
            "Torrent Oyun",
            "Full ve kaliteli oyun",
            "Steam",
            "op.gg",
            "u.gg",
            "mobalytics",
            "metatft",
            "tactics.tools",
        ]),
        video_title: kw(&[
            "YouTube",
            "dizi",
            "film izle",
            "Film İzle",
            "HD Film",
            "Dublaj",
            "Altyazı",
            "yabancidizi",
            "Hdfilmcehennemi",
            "Dizilla",
            "Dizigom",
            "DiziBOX",
            "Sezon",
            "Bölüm",
            "Netflix",
            "Disney",
            "Prime Video",
            "BluTV",
            "Exxen",
            "Twitch",
            "Kick",
        ]),
        social_title: kw(&[
            "Reddit",
            "The heart of the internet",
            "Dive into anything",
            "Twitter",
            " / X",
            "Instagram",
            "Facebook",
            "WhatsApp",
            "Ekşi",
            "Donanım Arşivi",
        ]),
        shop_title: kw(&[
            "Trendyol",
            "Hepsiburada",
            "sahibinden",
            "Epey",
            "Amazon",
            "obilet",
            "Özkaymak",
            "Otobüs",
            "n11",
            "Akakce",
            "Kampanya",
        ]),
    })
}

/// Literal port of `metrics.py:extract_site`.
pub fn extract_site(title: &str) -> String {
    let r = rules();
    let stripped = r.suffix_re.replace(title, "");
    let t = py_strip(&stripped);
    if t.is_empty() {
        return "(no-suffix)".to_string();
    }
    let mut parts = r.split_re.split(t);
    let first = parts.next();
    let mut last = match first {
        Some(f) => f,
        None => return "(no-suffix)".to_string(),
    };
    let mut count = 1usize;
    for p in parts {
        count += 1;
        last = p;
    }
    if count < 2 {
        return "(no-suffix)".to_string();
    }
    let site = py_strip(last);
    if site.is_empty() {
        "(no-suffix)".to_string()
    } else {
        site.to_string()
    }
}

/// Literal port of `metrics.py:categorize`. Returns `(category, Option<site>, folded_app)`.
pub fn categorize(app: &str, title: &str) -> (&'static str, Option<String>, String) {
    let r = rules();
    let af = py_strip(&fold(app)).to_string();
    if r.sys_apps.contains(af.as_str()) || af.is_empty() || af == "unknown" {
        return ("system_idle", None, af);
    }
    if r.work_apps.contains(af.as_str())
        || af.starts_with("opencode")
        || (af.starts_with("python") && af.ends_with(".exe"))
    {
        return ("work_ai_dev", None, af);
    }
    if r.office_apps.contains(af.as_str()) {
        return ("work_office_ads_etsy", None, af);
    }
    if r.game_apps.contains(af.as_str()) || r.game_re.is_match(&af) {
        return ("games", None, af);
    }
    if r.video_apps.contains(af.as_str()) || (af.starts_with("potplayer") && af.ends_with(".exe"))
    {
        return ("video_series", None, af);
    }
    if r.social_apps.contains(af.as_str()) {
        return ("social_chat", None, af);
    }
    if !r.browser_apps.contains(af.as_str()) {
        if af == "spotify.exe" || fold(title).contains("spotify") {
            return ("music", None, af);
        }
        if r.torrent_apps.contains(af.as_str()) {
            return ("torrent", None, af);
        }
        return ("other_app", None, af);
    }

    let site = extract_site(title);
    let tf = fold(title);
    if r.work_title.iter().any(|k| tf.contains(k.as_str())) {
        return ("work_ai_dev", Some(site), af);
    }
    if r.office_title.iter().any(|k| tf.contains(k.as_str())) {
        return ("work_office_ads_etsy", Some(site), af);
    }
    if r.career_title.iter().any(|k| tf.contains(k.as_str())) {
        return ("career_linkedin", Some(site), af);
    }
    if r.game_title.iter().any(|k| tf.contains(k.as_str())) {
        return ("games", Some(site), af);
    }
    if r.video_title.iter().any(|k| tf.contains(k.as_str())) {
        return ("video_series", Some(site), af);
    }
    if r.social_title.iter().any(|k| tf.contains(k.as_str())) {
        return ("social_chat", Some(site), af);
    }
    if r.shop_title.iter().any(|k| tf.contains(k.as_str())) {
        return ("shopping", Some(site), af);
    }
    if tf.contains("spotify") {
        return ("music", Some(site), af);
    }
    ("browser_other", Some(site), af)
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct CategoryMeta {
    pub id: &'static str,
    pub group: &'static str,
    pub label_en: &'static str,
    pub label_tr: &'static str,
}

pub const CATEGORIES: [CategoryMeta; 12] = [
    CategoryMeta {
        id: "work_ai_dev",
        group: "work",
        label_en: "AI & Dev",
        label_tr: "Yapay Zeka & Geliştirme",
    },
    CategoryMeta {
        id: "work_office_ads_etsy",
        group: "work",
        label_en: "Office / Ads",
        label_tr: "Ofis / Reklam",
    },
    CategoryMeta {
        id: "career_linkedin",
        group: "work",
        label_en: "Career",
        label_tr: "Kariyer",
    },
    CategoryMeta {
        id: "games",
        group: "games",
        label_en: "Games",
        label_tr: "Oyun",
    },
    CategoryMeta {
        id: "video_series",
        group: "video",
        label_en: "Video / Series",
        label_tr: "Video / Dizi",
    },
    CategoryMeta {
        id: "social_chat",
        group: "social",
        label_en: "Social / Chat",
        label_tr: "Sosyal / Sohbet",
    },
    CategoryMeta {
        id: "shopping",
        group: "social",
        label_en: "Shopping",
        label_tr: "Alışveriş",
    },
    CategoryMeta {
        id: "music",
        group: "other",
        label_en: "Music",
        label_tr: "Müzik",
    },
    CategoryMeta {
        id: "torrent",
        group: "other",
        label_en: "Torrent",
        label_tr: "Torrent",
    },
    CategoryMeta {
        id: "other_app",
        group: "other",
        label_en: "Other Apps",
        label_tr: "Diğer Uygulamalar",
    },
    CategoryMeta {
        id: "browser_other",
        group: "other",
        label_en: "Browser (Other)",
        label_tr: "Tarayıcı (Diğer)",
    },
    CategoryMeta {
        id: "system_idle",
        group: "other",
        label_en: "System / Idle",
        label_tr: "Sistem / Boşta",
    },
];

/// Validate and canonicalize a built-in category id (strips BOM and surrounding whitespace).
pub fn canonical_category(id: &str) -> Option<&'static str> {
    let cleaned = py_strip(py_strip(id).trim_start_matches('\u{feff}'));
    CATEGORIES.iter().find(|c| c.id == cleaned).map(|c| c.id)
}

/// Validate a user rule kind (`"app"`, `"site"`, or `"title"`).
pub fn canonical_rule_kind(kind: &str) -> Option<&'static str> {
    let cleaned = py_strip(py_strip(kind).trim_start_matches('\u{feff}')).to_ascii_lowercase();
    match cleaned.as_str() {
        "app" => Some("app"),
        "site" => Some("site"),
        "title" => Some("title"),
        _ => None,
    }
}

/// Clean a user rule value (strip UTF-8 BOM, normalize CR/LF to space, trim surrounding spaces).
pub fn clean_rule_value(raw: &str) -> String {
    let no_bom = py_strip(raw).trim_start_matches('\u{feff}');
    if no_bom.contains(['\r', '\n']) {
        let replaced = no_bom.replace(['\r', '\n'], " ");
        py_strip(&replaced).to_string()
    } else {
        py_strip(no_bom).to_string()
    }
}

/// Remove trailing browser name suffix (e.g. " - Mozilla Firefox") and trim.
pub fn strip_browser_suffix(title: &str) -> String {
    let r = rules();
    let stripped = r.suffix_re.replace(title, "");
    py_strip(&stripped).to_string()
}

#[derive(Clone, Debug, Serialize)]
pub struct CatRule {
    pub id: i64,
    pub kind: String,
    pub value: String,
    pub category: String,
    pub created_ts: f64,
}

#[derive(Clone, Debug)]
struct CompiledRule {
    id: i64,
    folded: String,
    char_len: usize,
    category: &'static str,
}

/// Pre-compiled user category rules, sorted within each kind by longest value first.
#[derive(Clone, Debug, Default)]
pub struct UserRules {
    app_rules: Vec<CompiledRule>,
    site_rules: Vec<CompiledRule>,
    title_rules: Vec<CompiledRule>,
}

impl UserRules {
    pub fn from_rules(rows: &[CatRule]) -> Self {
        let mut out = Self::default();
        for row in rows {
            let Some(kind) = canonical_rule_kind(&row.kind) else {
                continue;
            };
            let Some(category) = canonical_category(&row.category) else {
                continue;
            };
            let cleaned = clean_rule_value(&row.value);
            let folded = py_strip(&fold(&cleaned)).to_string();
            if folded.is_empty() {
                continue;
            }
            let char_len = folded.chars().count();
            let compiled = CompiledRule {
                id: row.id,
                folded,
                char_len,
                category,
            };
            match kind {
                "app" => out.app_rules.push(compiled),
                "site" => out.site_rules.push(compiled),
                "title" => out.title_rules.push(compiled),
                _ => {}
            }
        }
        let cmp = |a: &CompiledRule, b: &CompiledRule| {
            b.char_len
                .cmp(&a.char_len)
                .then_with(|| b.folded.len().cmp(&a.folded.len()))
                .then_with(|| a.id.cmp(&b.id))
        };
        out.app_rules.sort_by(cmp);
        out.site_rules.sort_by(cmp);
        out.title_rules.sort_by(cmp);
        out
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.app_rules.is_empty() && self.site_rules.is_empty() && self.title_rules.is_empty()
    }
}

/// Categorize `(app, title)` checking user rules BEFORE built-in `categorize()`.
/// Priority order: `app` -> `site` -> `title`; within each kind, longest value first.
/// When `user_rules` is empty, delegates directly to built-in `categorize()`.
pub fn categorize_with_rules(
    app: &str,
    title: &str,
    user_rules: &UserRules,
) -> (&'static str, Option<String>, String) {
    if user_rules.is_empty() {
        return categorize(app, title);
    }

    let r = rules();
    let af = py_strip(&fold(app)).to_string();
    let is_browser = r.browser_apps.contains(af.as_str());

    // 1. app rules (exact match on folded/lowercased exe name, longest first)
    if !user_rules.app_rules.is_empty() {
        for rule in &user_rules.app_rules {
            if af == rule.folded {
                let site = if is_browser {
                    Some(extract_site(title))
                } else {
                    None
                };
                return (rule.category, site, af);
            }
        }
    }

    // 2. site rules (browser window and extract_site(title) equals value, case/Turkish-folded)
    let mut cached_site: Option<String> = None;
    if is_browser && !user_rules.site_rules.is_empty() {
        let site = extract_site(title);
        if site != "(no-suffix)" {
            let sf = py_strip(&fold(&site)).to_string();
            for rule in &user_rules.site_rules {
                if sf == rule.folded {
                    return (rule.category, Some(site), af);
                }
            }
        }
        cached_site = Some(site);
    }

    // 3. title rules (folded title contains folded value, longest first)
    if !user_rules.title_rules.is_empty() {
        let tf = fold(title);
        for rule in &user_rules.title_rules {
            if tf.contains(rule.folded.as_str()) {
                let site = if is_browser {
                    Some(cached_site.unwrap_or_else(|| extract_site(title)))
                } else {
                    None
                };
                return (rule.category, site, af);
            }
        }
    }

    categorize(app, title)
}

/// Load all persisted user category rules from `cat_rules` (newest first).
pub fn load_cat_rules(conn: &Connection) -> Result<Vec<CatRule>, Box<dyn Error>> {
    let mut stmt = conn.prepare(
        "SELECT id, kind, value, category, created_ts FROM cat_rules ORDER BY id DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(CatRule {
            id: r.get(0)?,
            kind: r.get(1)?,
            value: r.get(2)?,
            category: r.get(3)?,
            created_ts: r.get(4)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Load and compile user category rules once per computation.
pub fn load_user_rules(conn: &Connection) -> Result<UserRules, Box<dyn Error>> {
    let rows = load_cat_rules(conn)?;
    Ok(UserRules::from_rules(&rows))
}

/// Upsert a user category rule, deduplicating case/fold-equivalent rules of the same kind.
/// Returns the rule `id`.
pub fn upsert_cat_rule(
    conn: &mut Connection,
    kind: &str,
    value: &str,
    category: &str,
    created_ts: f64,
) -> Result<i64, Box<dyn Error>> {
    let target_folded = py_strip(&fold(value)).to_string();
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;

    // Check if an existing rule of the same kind matches case/Turkish-insensitively.
    let mut matching_ids: Vec<i64> = Vec::new();
    {
        let mut stmt = tx.prepare("SELECT id, value FROM cat_rules WHERE kind=?1 ORDER BY id ASC")?;
        let mut rows = stmt.query(params![kind])?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            let existing_val: String = r.get(1)?;
            if py_strip(&fold(&existing_val)) == target_folded {
                matching_ids.push(id);
            }
        }
    }

    let rule_id = if let Some(&keep_id) = matching_ids.first() {
        for &dup_id in matching_ids.iter().skip(1) {
            tx.execute("DELETE FROM cat_rules WHERE id=?1", params![dup_id])?;
        }
        tx.execute(
            "UPDATE cat_rules SET value=?1, category=?2, created_ts=?3 WHERE id=?4",
            params![value, category, created_ts, keep_id],
        )?;
        keep_id
    } else {
        tx.execute(
            "INSERT INTO cat_rules(kind, value, category, created_ts) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(kind, value) DO UPDATE SET category=excluded.category, created_ts=excluded.created_ts",
            params![kind, value, category, created_ts],
        )?;
        tx.query_row(
            "SELECT id FROM cat_rules WHERE kind=?1 AND value=?2",
            params![kind, value],
            |r| r.get(0),
        )?
    };

    tx.commit()?;
    Ok(rule_id)
}

/// Delete a user category rule by `id`. Returns `true` if a row was deleted.
pub fn delete_cat_rule(conn: &Connection, id: i64) -> Result<bool, Box<dyn Error>> {
    let n = conn.execute("DELETE FROM cat_rules WHERE id=?1", params![id])?;
    Ok(n > 0)
}

/// Literal port of `metrics.py:group_of`.
pub fn group_of(cat: &str) -> &'static str {
    match cat {
        "work_ai_dev" | "work_office_ads_etsy" | "career_linkedin" => "work",
        "games" => "games",
        "video_series" => "video",
        "social_chat" | "shopping" => "social",
        _ => "other",
    }
}

#[inline]
fn group_idx(grp: &str) -> usize {
    match grp {
        "work" => 0,
        "games" => 1,
        "video" => 2,
        "social" => 3,
        _ => 4,
    }
}

/// Exact Python 3 `round(x, 2)` (ties-to-even on exact decimal representation of IEEE 754 f64).
#[inline]
pub fn round2(x: f64) -> f64 {
    let v: f64 = format!("{:.2}", x).parse().unwrap_or(0.0);
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

#[derive(Clone, Debug)]
pub struct WinEvent {
    pub ts: f64,
    pub dur: f64,
    pub app: String,
    pub title: String,
}

#[derive(Clone, Debug)]
pub struct AfkEvent {
    pub ts: f64,
    pub dur: f64,
    pub status: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct DayRow {
    pub day: String,
    pub active_sec: f64,
    pub raw_sec: f64,
    pub work_sec: f64,
    pub games_sec: f64,
    pub video_sec: f64,
    pub social_sec: f64,
    pub other_sec: f64,
    pub youtube_raw_sec: f64,
    pub lol_matches: i64,
    pub last_active_min: Option<f64>,
    pub first_active_min: Option<f64>,
    pub longest_work_min: f64,
    pub daywork_sec: f64,
    pub longest_nonstop_min: f64,
    pub switches: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct DayCatRow {
    pub day: String,
    pub category: String,
    pub active_sec: f64,
    pub raw_sec: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ComputeOutput {
    pub days: Vec<DayRow>,
    pub day_cat: Vec<DayCatRow>,
}

/// Literal port of `metrics.py:merge_intervals`.
pub fn merge_intervals(mut intervals: Vec<(f64, f64)>, max_gap: f64) -> Vec<(f64, f64)> {
    if intervals.is_empty() {
        return Vec::new();
    }
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged = Vec::with_capacity(intervals.len());
    merged.push(intervals[0]);
    for (s, e) in intervals.into_iter().skip(1) {
        let last = merged.last_mut().unwrap();
        if s - last.1 < max_gap || (max_gap == 0.0 && s <= last.1) {
            if e > last.1 {
                last.1 = e;
            }
        } else {
            merged.push((s, e));
        }
    }
    merged
}

/// Literal port of `metrics.py:intersect_intervals`.
pub fn intersect_intervals(
    start: f64,
    end: f64,
    merged_afk: &[(f64, f64)],
    afk_idx: &mut usize,
    out: &mut Vec<(f64, f64)>,
) {
    let n = merged_afk.len();
    while *afk_idx < n && merged_afk[*afk_idx].1 <= start {
        *afk_idx += 1;
    }
    let mut k = *afk_idx;
    out.clear();
    while k < n && merged_afk[k].0 < end {
        let a_s = if merged_afk[k].0 > start {
            merged_afk[k].0
        } else {
            start
        };
        let a_e = if merged_afk[k].1 < end {
            merged_afk[k].1
        } else {
            end
        };
        if a_e > a_s {
            out.push((a_s, a_e));
        }
        k += 1;
    }
}

/// Literal port of `metrics.py:compute_days` (with no user rules).
#[allow(dead_code)]
pub fn compute_days(
    win_events: &[WinEvent],
    afk_events: &[AfkEvent],
    target_days: Option<&HashSet<String>>,
    tz_offset_sec: i64,
) -> ComputeOutput {
    compute_days_with_rules(
        win_events,
        afk_events,
        target_days,
        tz_offset_sec,
        &UserRules::default(),
    )
}

/// Compute per-day and per-category metrics applying `user_rules` before built-in `categorize()`.
pub fn compute_days_with_rules(
    win_events: &[WinEvent],
    afk_events: &[AfkEvent],
    target_days: Option<&HashSet<String>>,
    tz_offset_sec: i64,
    user_rules: &UserRules,
) -> ComputeOutput {
    let not_afk: Vec<(f64, f64)> = afk_events
        .iter()
        .filter(|e| e.status == "not-afk" && e.dur > 0.0)
        .map(|e| (e.ts, e.ts + e.dur))
        .collect();
    let merged_afk = merge_intervals(not_afk, 0.0);

    // Stable sort by ts (matching Python's Timsort).
    let mut win_order: Vec<usize> = (0..win_events.len()).collect();
    win_order.sort_by(|&i, &j| win_events[i].ts.total_cmp(&win_events[j].ts));

    let shift = day_shift_sec(tz_offset_sec);

    let mut raw_sec: HashMap<i64, f64> = HashMap::new();
    let mut active_sec: HashMap<i64, f64> = HashMap::new();
    let mut group_sec: HashMap<i64, [f64; 5]> = HashMap::new();
    let mut cat_sec: HashMap<i64, BTreeMap<&'static str, (f64, f64)>> = HashMap::new();
    let mut youtube_raw: HashMap<i64, f64> = HashMap::new();
    let mut daywork_sec: HashMap<i64, f64> = HashMap::new();
    let mut day_first: HashMap<i64, f64> = HashMap::new();
    let mut day_last: HashMap<i64, f64> = HashMap::new();
    let mut switches: HashMap<i64, i64> = HashMap::new();
    let mut work_intervals: HashMap<i64, Vec<(f64, f64)>> = HashMap::new();
    let mut all_active_intervals: HashMap<i64, Vec<(f64, f64)>> = HashMap::new();
    let mut lol_events: Vec<(f64, f64)> = Vec::new();

    // Cache (app, title) -> (cat, af, is_yt) for fast repeat lookups.
    let mut cat_cache: HashMap<(&str, &str), (&'static str, String, bool)> = HashMap::new();

    // Cache dk -> allowed when target_days is provided.
    let mut target_dk_cache: HashMap<i64, bool> = HashMap::new();
    let mut is_target_dk = |dk: i64| -> bool {
        match target_days {
            None => true,
            Some(set) => *target_dk_cache
                .entry(dk)
                .or_insert_with(|| set.contains(&day_key_from_dk(dk))),
        }
    };

    let mut afk_idx: usize = 0;
    let mut act_pieces: Vec<(f64, f64)> = Vec::new();
    let mut prev: Option<(String, &'static str, f64)> = None;

    for idx in win_order {
        let ev = &win_events[idx];
        let ts = ev.ts;
        let dur = if ev.dur < 0.0 { 0.0 } else { ev.dur };
        let end = ts + dur;

        let (cat, af, is_yt) = if let Some((c, a, yt)) =
            cat_cache.get(&(ev.app.as_str(), ev.title.as_str()))
        {
            (*c, a.clone(), *yt)
        } else {
            let (c, _site, a) = categorize_with_rules(&ev.app, &ev.title, user_rules);
            let yt = fold(&ev.title).contains("youtube");
            cat_cache.insert((ev.app.as_str(), ev.title.as_str()), (c, a.clone(), yt));
            (c, a, yt)
        };
        let grp = group_of(cat);
        let gidx = group_idx(grp);

        if dur > 0.0 {
            for_each_day_piece(ts, end, tz_offset_sec, |dk, ps, pe| {
                if !is_target_dk(dk) {
                    return;
                }
                let plen = pe - ps;
                *raw_sec.entry(dk).or_insert(0.0) += plen;
                cat_sec
                    .entry(dk)
                    .or_default()
                    .entry(cat)
                    .or_insert((0.0, 0.0))
                    .1 += plen;
                if is_yt {
                    *youtube_raw.entry(dk).or_insert(0.0) += plen;
                }
            });
        }

        intersect_intervals(ts, end, &merged_afk, &mut afk_idx, &mut act_pieces);
        let mut ev_act = 0.0;
        for &(a_s, a_e) in &act_pieces {
            ev_act += a_e - a_s;
            for_each_day_piece(a_s, a_e, tz_offset_sec, |dk, ps, pe| {
                if !is_target_dk(dk) {
                    return;
                }
                let plen = pe - ps;
                *active_sec.entry(dk).or_insert(0.0) += plen;
                group_sec.entry(dk).or_insert([0.0; 5])[gidx] += plen;
                cat_sec
                    .entry(dk)
                    .or_default()
                    .entry(cat)
                    .or_insert((0.0, 0.0))
                    .0 += plen;
                day_first
                    .entry(dk)
                    .and_modify(|v| {
                        if ps < *v {
                            *v = ps;
                        }
                    })
                    .or_insert(ps);
                day_last
                    .entry(dk)
                    .and_modify(|v| {
                        if pe > *v {
                            *v = pe;
                        }
                    })
                    .or_insert(pe);
                all_active_intervals.entry(dk).or_default().push((ps, pe));
                if grp == "work" {
                    work_intervals.entry(dk).or_default().push((ps, pe));
                    // 10:00..18:00 local is [day_start + 5h, day_start + 13h)
                    let d_start = dk as f64 * 86400.0 + shift;
                    let dw_s = d_start + 18000.0;
                    let dw_e = d_start + 46800.0;
                    let os_ = if ps > dw_s { ps } else { dw_s };
                    let oe = if pe < dw_e { pe } else { dw_e };
                    if oe > os_ {
                        *daywork_sec.entry(dk).or_insert(0.0) += oe - os_;
                    }
                }
            });
        }

        if let Some((ref p_app, p_cat, p_act)) = prev {
            if *p_app != af
                && p_act > 0.0
                && ev_act > 0.0
                && p_cat != "system_idle"
                && cat != "system_idle"
            {
                let dk = day_dk_from_ts(ts, tz_offset_sec);
                if is_target_dk(dk) {
                    *switches.entry(dk).or_insert(0) += 1;
                }
            }
        }
        let is_lol = af == "league of legends.exe";
        prev = Some((af, cat, ev_act));

        if is_lol {
            lol_events.push((ts, end));
        }
    }

    // LoL matches: merge gaps < 120s, count >= 900s, assign to match start day.
    let lol_runs = merge_intervals(lol_events, 120.0);
    let mut lol_matches: HashMap<i64, i64> = HashMap::new();
    for (s, e) in lol_runs {
        if e - s >= 900.0 {
            let dk = day_dk_from_ts(s, tz_offset_sec);
            if is_target_dk(dk) {
                *lol_matches.entry(dk).or_insert(0) += 1;
            }
        }
    }

    let mut all_dks: BTreeSet<i64> = BTreeSet::new();
    for &dk in raw_sec.keys() {
        all_dks.insert(dk);
    }
    for &dk in active_sec.keys() {
        all_dks.insert(dk);
    }
    for &dk in lol_matches.keys() {
        all_dks.insert(dk);
    }
    if target_days.is_some() {
        all_dks.retain(|&dk| is_target_dk(dk));
    }

    let mut days = Vec::with_capacity(all_dks.len());
    let mut day_cat = Vec::new();

    for dk in all_dks {
        let d_str = day_key_from_dk(dk);
        let d_start = dk as f64 * 86400.0 + shift;

        let w_merged = merge_intervals(work_intervals.remove(&dk).unwrap_or_default(), 120.0);
        let longest_work = w_merged
            .iter()
            .map(|&(s, e)| (e - s) / 60.0)
            .fold(0.0_f64, f64::max);

        let ns_merged =
            merge_intervals(all_active_intervals.remove(&dk).unwrap_or_default(), 300.0);
        let longest_nonstop = ns_merged
            .iter()
            .map(|&(s, e)| (e - s) / 60.0)
            .fold(0.0_f64, f64::max);

        let first_min = day_first.get(&dk).map(|&v| round2((v - d_start) / 60.0));
        let last_min = day_last.get(&dk).map(|&v| round2((v - d_start) / 60.0));

        let g = group_sec.get(&dk).copied().unwrap_or([0.0; 5]);

        days.push(DayRow {
            day: d_str.clone(),
            active_sec: round2(active_sec.get(&dk).copied().unwrap_or(0.0)),
            raw_sec: round2(raw_sec.get(&dk).copied().unwrap_or(0.0)),
            work_sec: round2(g[0]),
            games_sec: round2(g[1]),
            video_sec: round2(g[2]),
            social_sec: round2(g[3]),
            other_sec: round2(g[4]),
            youtube_raw_sec: round2(youtube_raw.get(&dk).copied().unwrap_or(0.0)),
            lol_matches: lol_matches.get(&dk).copied().unwrap_or(0),
            last_active_min: last_min,
            first_active_min: first_min,
            longest_work_min: round2(longest_work),
            daywork_sec: round2(daywork_sec.get(&dk).copied().unwrap_or(0.0)),
            longest_nonstop_min: round2(longest_nonstop),
            switches: switches.get(&dk).copied().unwrap_or(0),
        });

        if let Some(cats) = cat_sec.get(&dk) {
            for (&cat, &(act_s, raw_s)) in cats {
                day_cat.push(DayCatRow {
                    day: d_str.clone(),
                    category: cat.to_string(),
                    active_sec: round2(act_s),
                    raw_sec: round2(raw_s),
                });
            }
        }
    }

    ComputeOutput { days, day_cat }
}

/// Load `own_spans` (or derive from `gu-window`/`gu-afk` if empty/missing) and merge overlapping spans.
pub fn load_own_spans(conn: &Connection) -> Result<Vec<(f64, f64)>, Box<dyn Error>> {
    let mut raw_spans: Vec<(f64, f64)> = Vec::new();
    if let Ok(mut stmt) = conn.prepare("SELECT start_ts, end_ts FROM own_spans ORDER BY start_ts") {
        let rows = stmt.query_map([], |r| Ok((r.get::<_, f64>(0)?, r.get::<_, f64>(1)?)))?;
        for row in rows {
            raw_spans.push(row?);
        }
    }
    if raw_spans.is_empty() {
        let mut stmt = conn.prepare(
            "SELECT ts, dur FROM events WHERE bucket IN ('gu-window','gu-afk')",
        )?;
        let rows = stmt.query_map([], |r| {
            let ts: f64 = r.get(0)?;
            let dur: f64 = r.get(1)?;
            Ok((ts, ts + dur))
        })?;
        let mut iv = Vec::new();
        for row in rows {
            iv.push(row?);
        }
        return Ok(build_own_spans(iv));
    }
    // Merge overlapping/touching spans to guarantee disjointness (preserves union semantics of `minus`).
    Ok(merge_intervals(raw_spans, 0.0))
}

/// `[s, e)` minus the union of sorted disjoint `spans`, invoking `f(a, b)` for each remaining piece.
/// Matches `minus()` in `tasks/parity/py_ref.py`.
#[inline]
fn minus_spans<F>(s: f64, e: f64, spans: &[(f64, f64)], mut f: F)
where
    F: FnMut(f64, f64),
{
    if e <= s {
        return;
    }
    if spans.is_empty() {
        f(s, e);
        return;
    }
    let mut cur = s;
    let start_idx = spans.partition_point(|sp| sp.1 <= cur);
    for &(a, b) in &spans[start_idx..] {
        if a >= e {
            break;
        }
        if b <= cur {
            continue;
        }
        if a > cur {
            f(cur, a);
        }
        if b > cur {
            cur = b;
        }
        if cur >= e {
            break;
        }
    }
    if cur < e {
        f(cur, e);
    }
}

/// Load all window & afk events with the `own_spans` precedence rule (AW clipped minus own_spans, gu-* as is).
pub fn load_all_events_with_precedence(
    conn: &Connection,
) -> Result<(Vec<WinEvent>, Vec<AfkEvent>), Box<dyn Error>> {
    let spans = load_own_spans(conn)?;
    let mut win = Vec::new();
    let mut afk = Vec::new();

    {
        let mut stmt =
            conn.prepare("SELECT ts, dur, app, title FROM events WHERE bucket='win'")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let ts: f64 = r.get(0)?;
            let dur: f64 = r.get(1)?;
            let app: String = r.get::<_, Option<String>>(2)?.unwrap_or_default();
            let title: String = r.get::<_, Option<String>>(3)?.unwrap_or_default();
            minus_spans(ts, ts + dur, &spans, |a, b| {
                win.push(WinEvent {
                    ts: a,
                    dur: b - a,
                    app: app.clone(),
                    title: title.clone(),
                });
            });
        }
    }
    {
        let mut stmt = conn.prepare("SELECT ts, dur, status FROM events WHERE bucket='afk'")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let ts: f64 = r.get(0)?;
            let dur: f64 = r.get(1)?;
            let status: String = r.get::<_, Option<String>>(2)?.unwrap_or_default();
            minus_spans(ts, ts + dur, &spans, |a, b| {
                afk.push(AfkEvent {
                    ts: a,
                    dur: b - a,
                    status: status.clone(),
                });
            });
        }
    }
    {
        let mut stmt =
            conn.prepare("SELECT ts, dur, app, title FROM events WHERE bucket='gu-window'")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let ts: f64 = r.get(0)?;
            let dur: f64 = r.get(1)?;
            if dur > 0.0 {
                let app: String = r.get::<_, Option<String>>(2)?.unwrap_or_default();
                let title: String = r.get::<_, Option<String>>(3)?.unwrap_or_default();
                win.push(WinEvent { ts, dur, app, title });
            }
        }
    }
    {
        let mut stmt = conn.prepare("SELECT ts, dur, status FROM events WHERE bucket='gu-afk'")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let ts: f64 = r.get(0)?;
            let dur: f64 = r.get(1)?;
            if dur > 0.0 {
                let status: String = r.get::<_, Option<String>>(2)?.unwrap_or_default();
                afk.push(AfkEvent { ts, dur, status });
            }
        }
    }

    Ok((win, afk))
}

/// Recompute all days & day_cat in the DB and rewrite the `days` and `day_cat` tables.
pub fn recompute_all_days(
    conn: &mut Connection,
    tz_offset_sec: i64,
) -> Result<ComputeOutput, Box<dyn Error>> {
    let user_rules = load_user_rules(conn)?;
    let (win, afk) = load_all_events_with_precedence(conn)?;
    let out = compute_days_with_rules(&win, &afk, None, tz_offset_sec, &user_rules);

    let tx = conn.transaction()?;
    tx.execute("DELETE FROM days", [])?;
    tx.execute("DELETE FROM day_cat", [])?;

    {
        let mut stmt = tx.prepare(
            "INSERT OR REPLACE INTO days(day, active_sec, raw_sec, work_sec, games_sec, \
             video_sec, social_sec, other_sec, youtube_raw_sec, lol_matches, \
             last_active_min, first_active_min, longest_work_min, daywork_sec, \
             longest_nonstop_min, switches) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
        )?;
        for d in &out.days {
            stmt.execute(params![
                d.day,
                d.active_sec,
                d.raw_sec,
                d.work_sec,
                d.games_sec,
                d.video_sec,
                d.social_sec,
                d.other_sec,
                d.youtube_raw_sec,
                d.lol_matches,
                d.last_active_min,
                d.first_active_min,
                d.longest_work_min,
                d.daywork_sec,
                d.longest_nonstop_min,
                d.switches,
            ])?;
        }
    }
    {
        let mut stmt = tx.prepare(
            "INSERT OR REPLACE INTO day_cat(day, category, active_sec, raw_sec) \
             VALUES (?1, ?2, ?3, ?4)",
        )?;
        for c in &out.day_cat {
            stmt.execute(params![c.day, c.category, c.active_sec, c.raw_sec])?;
        }
    }
    tx.commit()?;

    Ok(out)
}

fn bucket_lookback_cache() -> &'static std::sync::Mutex<HashMap<String, (std::time::Instant, f64)>>
{
    static CACHE: OnceLock<std::sync::Mutex<HashMap<String, (std::time::Instant, f64)>>> =
        OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

/// Clear the cached per-bucket max event duration (call after bulk/AW imports).
pub fn invalidate_bucket_lookback_cache() {
    if let Ok(mut guard) = bucket_lookback_cache().lock() {
        guard.clear();
    }
}

/// Keep the cached per-bucket max duration fresh when the tracker writes a longer event.
pub fn note_bucket_dur(bucket: &str, dur: f64) {
    if let Ok(mut guard) = bucket_lookback_cache().lock() {
        if let Some((_, max_dur)) = guard.get_mut(bucket) {
            if dur > *max_dur {
                *max_dur = dur;
            }
        }
    }
}

/// Cached max event duration per bucket to keep range queries indexed on `(bucket, ts)`.
fn bucket_lookback_ts(conn: &Connection, bucket: &str, start_ts: f64) -> f64 {
    use std::time::Instant;

    let cache = bucket_lookback_cache();
    let now = Instant::now();

    if let Ok(guard) = cache.lock() {
        if let Some(&(ts, max_dur)) = guard.get(bucket) {
            if now.duration_since(ts).as_secs() < 300 {
                return start_ts - max_dur - 86_400.0;
            }
        }
    }

    let max_dur: f64 = conn
        .query_row(
            "SELECT COALESCE(MAX(dur), 0.0) FROM events WHERE bucket=?1",
            params![bucket],
            |r| r.get(0),
        )
        .unwrap_or(0.0);

    if let Ok(mut guard) = cache.lock() {
        guard.insert(bucket.to_string(), (now, max_dur));
    }
    start_ts - max_dur - 86_400.0
}

/// Load window & afk events overlapping `[start_ts, end_ts)` (with `afk_pad` before `start_ts` for AFK)
/// using the `own_spans` precedence rule and the `(bucket, ts)` index.
pub fn load_events_range_with_precedence(
    conn: &Connection,
    start_ts: f64,
    end_ts: f64,
    afk_pad: f64,
) -> Result<(Vec<WinEvent>, Vec<AfkEvent>), Box<dyn Error>> {
    let spans = load_own_spans(conn)?;
    let a_start = start_ts - afk_pad;
    let mut win = Vec::new();
    let mut afk = Vec::new();

    {
        let lo = bucket_lookback_ts(conn, "win", start_ts);
        let mut stmt = conn.prepare(
            "SELECT ts, dur, app, title FROM events \
             WHERE bucket='win' AND ts > ?1 AND ts < ?2 AND ts + dur > ?3",
        )?;
        let mut rows = stmt.query(params![lo, end_ts, start_ts])?;
        while let Some(r) = rows.next()? {
            let ts: f64 = r.get(0)?;
            let dur: f64 = r.get(1)?;
            let app: String = r.get::<_, Option<String>>(2)?.unwrap_or_default();
            let title: String = r.get::<_, Option<String>>(3)?.unwrap_or_default();
            minus_spans(ts, ts + dur, &spans, |a, b| {
                win.push(WinEvent {
                    ts: a,
                    dur: b - a,
                    app: app.clone(),
                    title: title.clone(),
                });
            });
        }
    }
    {
        let lo = bucket_lookback_ts(conn, "afk", a_start);
        let mut stmt = conn.prepare(
            "SELECT ts, dur, status FROM events \
             WHERE bucket='afk' AND ts > ?1 AND ts < ?2 AND ts + dur > ?3",
        )?;
        let mut rows = stmt.query(params![lo, end_ts, a_start])?;
        while let Some(r) = rows.next()? {
            let ts: f64 = r.get(0)?;
            let dur: f64 = r.get(1)?;
            let status: String = r.get::<_, Option<String>>(2)?.unwrap_or_default();
            minus_spans(ts, ts + dur, &spans, |a, b| {
                afk.push(AfkEvent {
                    ts: a,
                    dur: b - a,
                    status: status.clone(),
                });
            });
        }
    }
    {
        let lo = bucket_lookback_ts(conn, "gu-window", start_ts);
        let mut stmt = conn.prepare(
            "SELECT ts, dur, app, title FROM events \
             WHERE bucket='gu-window' AND ts > ?1 AND ts < ?2 AND ts + dur > ?3",
        )?;
        let mut rows = stmt.query(params![lo, end_ts, start_ts])?;
        while let Some(r) = rows.next()? {
            let ts: f64 = r.get(0)?;
            let dur: f64 = r.get(1)?;
            if dur > 0.0 {
                let app: String = r.get::<_, Option<String>>(2)?.unwrap_or_default();
                let title: String = r.get::<_, Option<String>>(3)?.unwrap_or_default();
                win.push(WinEvent { ts, dur, app, title });
            }
        }
    }
    {
        let lo = bucket_lookback_ts(conn, "gu-afk", a_start);
        let mut stmt = conn.prepare(
            "SELECT ts, dur, status FROM events \
             WHERE bucket='gu-afk' AND ts > ?1 AND ts < ?2 AND ts + dur > ?3",
        )?;
        let mut rows = stmt.query(params![lo, end_ts, a_start])?;
        while let Some(r) = rows.next()? {
            let ts: f64 = r.get(0)?;
            let dur: f64 = r.get(1)?;
            if dur > 0.0 {
                let status: String = r.get::<_, Option<String>>(2)?.unwrap_or_default();
                afk.push(AfkEvent { ts, dur, status });
            }
        }
    }

    win.sort_by(|a, b| a.ts.total_cmp(&b.ts));
    afk.sort_by(|a, b| a.ts.total_cmp(&b.ts));
    Ok((win, afk))
}

/// Recompute only the specified `target_days` and update their rows in `days` and `day_cat`.
pub fn recompute_days_subset(
    conn: &mut Connection,
    target_days: &HashSet<String>,
    tz_offset_sec: i64,
) -> Result<usize, Box<dyn Error>> {
    if target_days.is_empty() {
        return Ok(0);
    }
    let mut min_start = f64::INFINITY;
    let mut max_end = f64::NEG_INFINITY;
    for d in target_days {
        if let Some((s, e)) = crate::timeutil::day_bounds(d, tz_offset_sec) {
            if s < min_start {
                min_start = s;
            }
            if e > max_end {
                max_end = e;
            }
        }
    }
    if !min_start.is_finite() || !max_end.is_finite() {
        return Ok(0);
    }

    let user_rules = load_user_rules(conn)?;
    let (win, afk) = load_events_range_with_precedence(
        conn,
        min_start - 7_200.0,
        max_end + 7_200.0,
        6.0 * 86_400.0,
    )?;
    let out = compute_days_with_rules(&win, &afk, Some(target_days), tz_offset_sec, &user_rules);

    let tx = conn.transaction()?;
    {
        let mut del_day = tx.prepare("DELETE FROM days WHERE day=?1")?;
        let mut del_cat = tx.prepare("DELETE FROM day_cat WHERE day=?1")?;
        for d in target_days {
            del_day.execute(params![d])?;
            del_cat.execute(params![d])?;
        }
    }
    {
        let mut stmt = tx.prepare(
            "INSERT OR REPLACE INTO days(day, active_sec, raw_sec, work_sec, games_sec, \
             video_sec, social_sec, other_sec, youtube_raw_sec, lol_matches, \
             last_active_min, first_active_min, longest_work_min, daywork_sec, \
             longest_nonstop_min, switches) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
        )?;
        for d in &out.days {
            stmt.execute(params![
                d.day,
                d.active_sec,
                d.raw_sec,
                d.work_sec,
                d.games_sec,
                d.video_sec,
                d.social_sec,
                d.other_sec,
                d.youtube_raw_sec,
                d.lol_matches,
                d.last_active_min,
                d.first_active_min,
                d.longest_work_min,
                d.daywork_sec,
                d.longest_nonstop_min,
                d.switches,
            ])?;
        }
    }
    {
        let mut stmt = tx.prepare(
            "INSERT OR REPLACE INTO day_cat(day, category, active_sec, raw_sec) \
             VALUES (?1, ?2, ?3, ?4)",
        )?;
        for c in &out.day_cat {
            stmt.execute(params![c.day, c.category, c.active_sec, c.raw_sec])?;
        }
    }
    tx.commit()?;

    Ok(out.days.len())
}

/// Read a single `DayRow` from the `days` table.
#[allow(dead_code)]
pub fn query_day_row(conn: &Connection, day: &str) -> Result<Option<DayRow>, Box<dyn Error>> {
    let mut stmt = conn.prepare(
        "SELECT day, active_sec, raw_sec, work_sec, games_sec, video_sec, social_sec, other_sec, \
         youtube_raw_sec, lol_matches, last_active_min, first_active_min, longest_work_min, \
         daywork_sec, longest_nonstop_min, switches FROM days WHERE day=?1",
    )?;
    let mut rows = stmt.query(params![day])?;
    if let Some(r) = rows.next()? {
        Ok(Some(day_row_from_sql(r)?))
    } else {
        Ok(None)
    }
}

/// Read all `DayRow`s from `days` matching an optional inclusive `[from, to]` filter, ordered ASC.
pub fn query_days_range(
    conn: &Connection,
    from: Option<&str>,
    to: Option<&str>,
) -> Result<Vec<DayRow>, Box<dyn Error>> {
    let mut out = Vec::new();
    match (from, to) {
        (Some(f), Some(t)) => {
            let mut stmt = conn.prepare(
                "SELECT day, active_sec, raw_sec, work_sec, games_sec, video_sec, social_sec, other_sec, \
                 youtube_raw_sec, lol_matches, last_active_min, first_active_min, longest_work_min, \
                 daywork_sec, longest_nonstop_min, switches \
                 FROM days WHERE day >= ?1 AND day <= ?2 ORDER BY day ASC",
            )?;
            let mut rows = stmt.query(params![f, t])?;
            while let Some(r) = rows.next()? {
                out.push(day_row_from_sql(r)?);
            }
        }
        (None, Some(t)) => {
            let mut stmt = conn.prepare(
                "SELECT day, active_sec, raw_sec, work_sec, games_sec, video_sec, social_sec, other_sec, \
                 youtube_raw_sec, lol_matches, last_active_min, first_active_min, longest_work_min, \
                 daywork_sec, longest_nonstop_min, switches \
                 FROM days WHERE day <= ?1 ORDER BY day ASC",
            )?;
            let mut rows = stmt.query(params![t])?;
            while let Some(r) = rows.next()? {
                out.push(day_row_from_sql(r)?);
            }
        }
        _ => {
            let mut stmt = conn.prepare(
                "SELECT day, active_sec, raw_sec, work_sec, games_sec, video_sec, social_sec, other_sec, \
                 youtube_raw_sec, lol_matches, last_active_min, first_active_min, longest_work_min, \
                 daywork_sec, longest_nonstop_min, switches \
                 FROM days ORDER BY day ASC",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                out.push(day_row_from_sql(r)?);
            }
        }
    }
    Ok(out)
}

fn day_row_from_sql(r: &rusqlite::Row<'_>) -> Result<DayRow, rusqlite::Error> {
    Ok(DayRow {
        day: r.get(0)?,
        active_sec: r.get(1)?,
        raw_sec: r.get(2)?,
        work_sec: r.get(3)?,
        games_sec: r.get(4)?,
        video_sec: r.get(5)?,
        social_sec: r.get(6)?,
        other_sec: r.get(7)?,
        youtube_raw_sec: r.get(8)?,
        lol_matches: r.get(9)?,
        last_active_min: r.get(10)?,
        first_active_min: r.get(11)?,
        longest_work_min: r.get(12)?,
        daywork_sec: r.get(13)?,
        longest_nonstop_min: r.get(14)?,
        switches: r.get(15)?,
    })
}

/// Sum `active_sec` per category from `day_cat` over inclusive `[from, to]`.
pub fn query_day_cat_range(
    conn: &Connection,
    from: &str,
    to: &str,
) -> Result<Vec<(String, f64)>, Box<dyn Error>> {
    let mut stmt = conn.prepare(
        "SELECT category, SUM(active_sec) FROM day_cat \
         WHERE day >= ?1 AND day <= ?2 \
         GROUP BY category",
    )?;
    let mut rows = stmt.query(params![from, to])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let cat: String = r.get(0)?;
        let sec: f64 = r.get(1)?;
        out.push((cat, sec));
    }
    Ok(out)
}

const GROUP_NAMES: [&str; 5] = ["work", "games", "video", "social", "other"];

/// Resolved top-app or top-site entry shared by single-day and period payloads.
#[derive(Clone, Debug)]
pub struct TopAppEntry {
    pub name: String,
    pub group: &'static str,
    pub sec: f64,
    pub kind: &'static str,
    pub category: &'static str,
}

/// Resolve display name and kind (`"site"` for browser tabs with a site, else `"app"`).
#[inline]
pub fn resolve_top_app_display<'a>(app: &'a str, site_opt: Option<&'a str>) -> (&'a str, &'static str) {
    match site_opt {
        Some(site) if site != "(no-suffix)" => (site, "site"),
        _ => {
            if app.is_empty() {
                ("(empty)", "app")
            } else {
                (app, "app")
            }
        }
    }
}

struct TopAppAcc {
    sec: f64,
    group_sec: [f64; 5],
    cat_sec: HashMap<&'static str, f64>,
    kind: &'static str,
}

/// Accumulator for active seconds per app/site with dominant group & category selection.
#[derive(Default)]
pub struct TopAppsAcc {
    entries: HashMap<String, TopAppAcc>,
}

impl TopAppsAcc {
    pub fn add(
        &mut self,
        name: &str,
        kind: &'static str,
        grp: &'static str,
        cat: &'static str,
        sec: f64,
    ) {
        if sec <= 0.0 {
            return;
        }
        let gidx = group_idx(grp);
        if let Some(acc) = self.entries.get_mut(name) {
            acc.sec += sec;
            acc.group_sec[gidx] += sec;
            *acc.cat_sec.entry(cat).or_insert(0.0) += sec;
        } else {
            let mut group_sec = [0.0; 5];
            group_sec[gidx] = sec;
            let mut cat_sec = HashMap::new();
            cat_sec.insert(cat, sec);
            self.entries.insert(
                name.to_string(),
                TopAppAcc {
                    sec,
                    group_sec,
                    cat_sec,
                    kind,
                },
            );
        }
    }

    pub fn into_top(self, limit: usize) -> Vec<TopAppEntry> {
        let mut items: Vec<(String, TopAppAcc)> = self.entries.into_iter().collect();
        items.sort_by(|a, b| b.1.sec.total_cmp(&a.1.sec).then_with(|| a.0.cmp(&b.0)));
        items
            .into_iter()
            .take(limit)
            .map(|(name, acc)| {
                let mut best_g = "other";
                let mut best_g_sec = 0.0_f64;
                for (i, &v) in acc.group_sec.iter().enumerate() {
                    if v > best_g_sec {
                        best_g_sec = v;
                        best_g = GROUP_NAMES[i];
                    }
                }
                let category = acc
                    .cat_sec
                    .iter()
                    .max_by(|a, b| a.1.total_cmp(b.1).then_with(|| b.0.cmp(a.0)))
                    .map(|(&c, _)| c)
                    .unwrap_or(if acc.kind == "site" {
                        "browser_other"
                    } else {
                        "other_app"
                    });
                TopAppEntry {
                    name,
                    group: best_g,
                    sec: acc.sec,
                    kind: acc.kind,
                    category,
                }
            })
            .collect()
    }
}

/// Maximum Unicode character length for display titles in timeline items and `top_titles`.
pub const MAX_DISPLAY_TITLE_CHARS: usize = 120;

/// Truncate `s` to at most `max_chars` Unicode scalar values, appending `'…'` when truncated.
pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    let prefix: String = s.chars().take(max_chars - 1).collect();
    let mut out = prefix.trim_end().to_string();
    out.push('…');
    out
}

/// Clean a window title for display: strip UTF-8 BOM, normalize CR/LF to spaces, trim,
/// remove trailing browser suffix for browser apps, and truncate to `max_chars` chars.
pub fn clean_display_title(app: &str, raw_title: &str, max_chars: usize) -> String {
    let cleaned = clean_rule_value(raw_title);
    let base = if is_browser_app(app) {
        let stripped = strip_browser_suffix(&cleaned);
        if stripped.is_empty() {
            cleaned
        } else {
            stripped
        }
    } else {
        cleaned
    };
    truncate_chars(&base, max_chars)
}

/// Round item durations (in seconds) to 0.1-minute increments (tenths of a minute),
/// guaranteeing `sum(item_tenths) <= cap_tenths` and monotonic non-increasing order.
fn round_items_capped_tenths<T>(items: Vec<(T, f64)>, cap_tenths: i64) -> Vec<(T, f64)> {
    if items.is_empty() || cap_tenths <= 0 {
        return Vec::new();
    }
    struct Entry<T> {
        payload: T,
        sec: f64,
        tenths: i64,
    }
    let mut entries: Vec<Entry<T>> = items
        .into_iter()
        .filter(|(_, sec)| *sec > 0.0)
        .map(|(payload, sec)| Entry {
            payload,
            sec,
            tenths: py_round_i64(sec / 6.0).max(0),
        })
        .collect();
    if entries.is_empty() {
        return Vec::new();
    }
    // If all items were < 3s (rounded to 0.0 min) inside a positive cap, keep the top item at 0.1 min.
    if entries.iter().all(|e| e.tenths == 0) {
        entries[0].tenths = 1;
    }

    let mut sum_tenths: i64 = entries.iter().map(|e| e.tenths).sum();
    while sum_tenths > cap_tenths {
        let mut best_idx: Option<usize> = None;
        let mut best_over = f64::NEG_INFINITY;
        for (i, e) in entries.iter().enumerate() {
            if e.tenths <= 0 {
                continue;
            }
            let over = (e.tenths as f64) - (e.sec / 6.0);
            if over > best_over || (over == best_over && best_idx.is_some()) {
                best_over = over;
                best_idx = Some(i);
            }
        }
        match best_idx {
            Some(idx) => {
                entries[idx].tenths -= 1;
                sum_tenths -= 1;
            }
            None => break,
        }
    }

    entries.retain(|e| e.tenths > 0);
    entries.sort_by(|a, b| {
        b.tenths
            .cmp(&a.tenths)
            .then_with(|| b.sec.total_cmp(&a.sec))
    });
    entries
        .into_iter()
        .map(|e| (e.payload, e.tenths as f64 / 10.0))
        .collect()
}

/// Active piece of a non-idle window event contributing to the day's timeline.
#[derive(Clone, Debug)]
pub struct TimelinePiece {
    pub start: f64,
    pub end: f64,
    pub group: &'static str,
    pub display_app: String,
    pub item_app: String,
    pub item_title: String,
}

/// Top `(app, title)` item inside a merged timeline segment.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TimelineSegItem {
    pub app: String,
    pub title: String,
    pub min: f64,
}

/// Merged timeline segment with exact start/end timestamps, active minutes, and top items.
#[derive(Clone, Debug)]
pub struct TimelineSegData {
    pub start: f64,
    pub end: f64,
    pub group: &'static str,
    pub app: String,
    pub active_min: f64,
    pub items: Vec<TimelineSegItem>,
}

/// Merge consecutive same-group timeline pieces separated by `< 60 s`, filter to spans `>= 60 s`,
/// and aggregate each segment's `active_min` and top `max_items` `(app, title)` pairs by active time.
pub fn build_timeline_segments(
    mut pieces: Vec<TimelinePiece>,
    max_items: usize,
) -> Vec<TimelineSegData> {
    pieces.sort_by(|a, b| a.start.total_cmp(&b.start));

    struct SegAcc {
        start: f64,
        end: f64,
        group: &'static str,
        app: String,
        active_sec: f64,
        item_sec: HashMap<(String, String), f64>,
    }

    let mut merged: Vec<SegAcc> = Vec::new();
    for p in pieces {
        let plen = p.end - p.start;
        if plen <= 0.0 {
            continue;
        }
        if let Some(last) = merged.last_mut() {
            if last.group == p.group && (p.start - last.end) < 60.0 {
                if p.end > last.end {
                    last.end = p.end;
                }
                last.active_sec += plen;
                *last
                    .item_sec
                    .entry((p.item_app, p.item_title))
                    .or_insert(0.0) += plen;
                continue;
            }
        }
        let mut item_sec = HashMap::new();
        item_sec.insert((p.item_app, p.item_title), plen);
        merged.push(SegAcc {
            start: p.start,
            end: p.end,
            group: p.group,
            app: p.display_app,
            active_sec: plen,
            item_sec,
        });
    }

    merged
        .into_iter()
        .filter(|s| (s.end - s.start) >= 60.0)
        .map(|s| {
            let active_tenths = py_round_i64(s.active_sec / 6.0).max(0);
            let active_min = active_tenths as f64 / 10.0;
            let mut raw_items: Vec<((String, String), f64)> = s.item_sec.into_iter().collect();
            raw_items.sort_by(|a, b| {
                b.1.total_cmp(&a.1)
                    .then_with(|| a.0 .0.cmp(&b.0 .0))
                    .then_with(|| a.0 .1.cmp(&b.0 .1))
            });
            raw_items.truncate(max_items);
            let items = round_items_capped_tenths(raw_items, active_tenths)
                .into_iter()
                .map(|((app, title), min)| TimelineSegItem { app, title, min })
                .collect();
            TimelineSegData {
                start: s.start,
                end: s.end,
                group: s.group,
                app: s.app,
                active_min,
                items,
            }
        })
        .collect()
}

/// Resolved top `(app, title)` entry for the day payload.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TopTitleEntry {
    pub app: String,
    pub title: String,
    pub category: &'static str,
    pub group: &'static str,
    pub min: f64,
}

struct TopTitleAcc {
    sec: f64,
    cat_sec: HashMap<&'static str, f64>,
}

/// Accumulator for active seconds per `(app, cleaned_title)` with dominant category/group selection.
#[derive(Default)]
pub struct TopTitlesAcc {
    entries: HashMap<String, HashMap<String, TopTitleAcc>>,
}

impl TopTitlesAcc {
    pub fn add(&mut self, app: &str, title: &str, cat: &'static str, sec: f64) {
        if sec <= 0.0 {
            return;
        }
        if let Some(by_title) = self.entries.get_mut(app) {
            if let Some(acc) = by_title.get_mut(title) {
                acc.sec += sec;
                *acc.cat_sec.entry(cat).or_insert(0.0) += sec;
                return;
            }
            let mut cat_sec = HashMap::new();
            cat_sec.insert(cat, sec);
            by_title.insert(title.to_string(), TopTitleAcc { sec, cat_sec });
            return;
        }
        let mut cat_sec = HashMap::new();
        cat_sec.insert(cat, sec);
        let mut by_title = HashMap::new();
        by_title.insert(title.to_string(), TopTitleAcc { sec, cat_sec });
        self.entries.insert(app.to_string(), by_title);
    }

    pub fn into_top(self, limit: usize, cap_tenths: i64) -> Vec<TopTitleEntry> {
        if limit == 0 || cap_tenths <= 0 {
            return Vec::new();
        }
        let mut items: Vec<((String, String), TopTitleAcc)> = Vec::new();
        for (app, by_title) in self.entries {
            for (title, acc) in by_title {
                items.push(((app.clone(), title), acc));
            }
        }
        items.sort_by(|a, b| {
            b.1.sec
                .total_cmp(&a.1.sec)
                .then_with(|| a.0 .0.cmp(&b.0 .0))
                .then_with(|| a.0 .1.cmp(&b.0 .1))
        });
        items.truncate(limit);
        let raw: Vec<((String, String, &'static str), f64)> = items
            .into_iter()
            .map(|((app, title), acc)| {
                let category = acc
                    .cat_sec
                    .iter()
                    .max_by(|a, b| a.1.total_cmp(b.1).then_with(|| b.0.cmp(a.0)))
                    .map(|(&c, _)| c)
                    .unwrap_or("other_app");
                ((app, title, category), acc.sec)
            })
            .collect();
        round_items_capped_tenths(raw, cap_tenths)
            .into_iter()
            .map(|((app, title, category), min)| TopTitleEntry {
                app,
                title,
                category,
                group: group_of(category),
                min,
            })
            .collect()
    }
}

/// Compute top apps/sites over `[start_ts, end_ts)` using the same logic as `/api/day`.
pub fn compute_top_apps_range(
    conn: &Connection,
    start_ts: f64,
    end_ts: f64,
    user_rules: &UserRules,
    limit: usize,
) -> Result<Vec<TopAppEntry>, Box<dyn Error>> {
    if end_ts <= start_ts || limit == 0 {
        return Ok(Vec::new());
    }
    let (win_rows, afk_rows) =
        load_events_range_with_precedence(conn, start_ts - 7_200.0, end_ts, 6.0 * 86_400.0)?;

    let not_afk: Vec<(f64, f64)> = afk_rows
        .iter()
        .filter(|e| e.status == "not-afk" && e.dur > 0.0)
        .map(|e| (e.ts, e.ts + e.dur))
        .collect();
    let merged_afk = merge_intervals(not_afk, 0.0);

    let mut acc = TopAppsAcc::default();
    let mut cat_cache: HashMap<(&str, &str), (&'static str, Option<String>)> = HashMap::new();
    let mut afk_idx = 0usize;
    let mut pieces: Vec<(f64, f64)> = Vec::new();

    for ev in &win_rows {
        if ev.dur <= 0.0 {
            continue;
        }
        let end = ev.ts + ev.dur;
        if end <= start_ts || ev.ts >= end_ts {
            continue;
        }
        intersect_intervals(ev.ts, end, &merged_afk, &mut afk_idx, &mut pieces);
        let mut ev_act = 0.0_f64;
        for &(a_s, a_e) in &pieces {
            let cs = a_s.max(start_ts);
            let ce = a_e.min(end_ts);
            if ce > cs {
                ev_act += ce - cs;
            }
        }
        if ev_act <= 0.0 {
            continue;
        }
        let (cat, site_opt) = cat_cache
            .entry((ev.app.as_str(), ev.title.as_str()))
            .or_insert_with(|| {
                let (c, s, _af) = categorize_with_rules(&ev.app, &ev.title, user_rules);
                (c, s)
            });
        let cat = *cat;
        if cat == "system_idle" {
            continue;
        }
        let grp = group_of(cat);
        let (dname, dkind) = resolve_top_app_display(&ev.app, site_opt.as_deref());
        acc.add(dname, dkind, grp, cat, ev_act);
    }

    Ok(acc.into_top(limit))
}

#[derive(Clone, Debug, Serialize)]
pub struct UncategorizedItem {
    pub kind: &'static str,
    pub value: String,
    pub active_sec: f64,
    pub sample_title: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct UncategorizedResult {
    pub active_sec_total: f64,
    pub uncategorized_sec: f64,
    pub pct: f64,
    pub items: Vec<UncategorizedItem>,
}

struct UncatAcc {
    active_sec: f64,
    best_val: String,
    best_val_sec: f64,
    sample_title: String,
    sample_title_sec: f64,
}

/// Compute top-30 biggest sources of ACTIVE time (`window ∩ not-afk`) currently landing in
/// `browser_other` or `other_app` within `[start_ts, end_ts)`.
pub fn compute_uncategorized(
    conn: &Connection,
    start_ts: f64,
    end_ts: f64,
) -> Result<UncategorizedResult, Box<dyn Error>> {
    let user_rules = load_user_rules(conn)?;
    let (win_rows, afk_rows) =
        load_events_range_with_precedence(conn, start_ts, end_ts, 6.0 * 86_400.0)?;

    let not_afk: Vec<(f64, f64)> = afk_rows
        .iter()
        .filter(|e| e.status == "not-afk" && e.dur > 0.0)
        .map(|e| (e.ts, e.ts + e.dur))
        .collect();
    let merged_afk = merge_intervals(not_afk, 0.0);

    let mut active_sec_total = 0.0_f64;
    let mut uncategorized_sec = 0.0_f64;
    let mut groups: HashMap<(&'static str, String), UncatAcc> = HashMap::new();
    let mut cat_cache: HashMap<(&str, &str), (&'static str, Option<String>, String)> =
        HashMap::new();

    let mut afk_idx = 0usize;
    let mut pieces: Vec<(f64, f64)> = Vec::new();

    for ev in &win_rows {
        if ev.dur <= 0.0 {
            continue;
        }
        let end = ev.ts + ev.dur;
        if end <= start_ts || ev.ts >= end_ts {
            continue;
        }

        intersect_intervals(ev.ts, end, &merged_afk, &mut afk_idx, &mut pieces);
        let mut ev_act = 0.0_f64;
        for &(a_s, a_e) in &pieces {
            let cs = a_s.max(start_ts);
            let ce = a_e.min(end_ts);
            if ce > cs {
                ev_act += ce - cs;
            }
        }
        if ev_act <= 0.0 {
            continue;
        }

        active_sec_total += ev_act;

        let (cat, site_opt, af) = if let Some(cached) =
            cat_cache.get(&(ev.app.as_str(), ev.title.as_str()))
        {
            cached.clone()
        } else {
            let res = categorize_with_rules(&ev.app, &ev.title, &user_rules);
            cat_cache.insert((ev.app.as_str(), ev.title.as_str()), res.clone());
            res
        };

        if cat != "other_app" && cat != "browser_other" {
            continue;
        }
        uncategorized_sec += ev_act;

        let (kind, display_val, norm_key) = if cat == "other_app" {
            let val = py_strip(&ev.app);
            if val.is_empty() {
                continue;
            }
            ("app", val.to_string(), af)
        } else {
            let site = site_opt.as_deref().unwrap_or("(no-suffix)");
            if site != "(no-suffix)" {
                let val = py_strip(site);
                if val.is_empty() {
                    continue;
                }
                ("site", val.to_string(), py_strip(&fold(val)).to_string())
            } else {
                let stripped = strip_browser_suffix(&ev.title);
                if stripped.is_empty() {
                    continue;
                }
                let norm = py_strip(&fold(&stripped)).to_string();
                if norm.is_empty() {
                    continue;
                }
                ("title", stripped, norm)
            }
        };

        let sample = py_strip(&ev.title);
        let entry = groups
            .entry((kind, norm_key))
            .or_insert_with(|| UncatAcc {
                active_sec: 0.0,
                best_val: display_val.clone(),
                best_val_sec: -1.0,
                sample_title: String::new(),
                sample_title_sec: -1.0,
            });
        entry.active_sec += ev_act;
        if ev_act > entry.best_val_sec {
            entry.best_val_sec = ev_act;
            entry.best_val = display_val;
        }
        if !sample.is_empty() && ev_act > entry.sample_title_sec {
            entry.sample_title_sec = ev_act;
            entry.sample_title = sample.to_string();
        }
    }

    let mut items: Vec<UncategorizedItem> = groups
        .into_iter()
        .map(|((kind, _), acc)| UncategorizedItem {
            kind,
            value: acc.best_val,
            active_sec: acc.active_sec,
            sample_title: acc.sample_title,
        })
        .collect();
    items.sort_by(|a, b| {
        b.active_sec
            .total_cmp(&a.active_sec)
            .then_with(|| a.value.cmp(&b.value))
    });
    items.truncate(30);
    for it in &mut items {
        it.active_sec = round2(it.active_sec);
    }

    let pct = if active_sec_total > 0.0 {
        round2(uncategorized_sec / active_sec_total * 100.0)
    } else {
        0.0
    };

    Ok(UncategorizedResult {
        active_sec_total: round2(active_sec_total),
        uncategorized_sec: round2(uncategorized_sec),
        pct,
        items,
    })
}

/// Return true if `app` is one of the built-in browser executables.
pub fn is_browser_app(app: &str) -> bool {
    let af = py_strip(&fold(app)).to_string();
    rules().browser_apps.contains(af.as_str())
}

/// Clean raw search query: strip UTF-8 BOM, normalize CR/LF to spaces, trim surrounding spaces.
pub fn clean_search_query(raw: &str) -> String {
    clean_rule_value(raw)
}

/// Parse a search query into `(cleaned_query, folded_terms)`.
/// Splits on whitespace; double-quoted `"foo bar"` is treated as a single phrase term.
/// Enforces a minimum query length of 2 characters (Unicode scalar values).
pub fn parse_search_terms(raw: &str) -> Result<(String, Vec<String>), String> {
    let cleaned = clean_search_query(raw);
    if cleaned.chars().count() < 2 {
        return Err("query must be at least 2 characters".to_string());
    }

    let chars: Vec<char> = cleaned.chars().collect();
    let n = chars.len();
    let mut i = 0usize;
    let mut terms: Vec<String> = Vec::new();

    while i < n {
        while i < n && is_py_space(chars[i]) {
            i += 1;
        }
        if i >= n {
            break;
        }
        if chars[i] == '"' {
            i += 1;
            let start = i;
            while i < n && chars[i] != '"' {
                i += 1;
            }
            let slice: String = chars[start..i].iter().collect();
            if i < n && chars[i] == '"' {
                i += 1;
            }
            let folded = fold(&slice);
            if !py_strip(&folded).is_empty() {
                terms.push(folded);
            }
        } else {
            let start = i;
            while i < n && !is_py_space(chars[i]) {
                i += 1;
            }
            let slice: String = chars[start..i].iter().collect();
            let folded = fold(&slice);
            if !py_strip(&folded).is_empty() {
                terms.push(folded);
            }
        }
    }

    let content_chars: usize = terms.iter().map(|t| py_strip(t).chars().count()).sum();
    if terms.is_empty() || content_chars < 2 {
        return Err("query must be at least 2 characters".to_string());
    }

    Ok((cleaned, terms))
}

/// Build the folded search haystack `fold(app + " " + title)`.
pub fn search_haystack(app: &str, title: &str) -> String {
    let mut combined = String::with_capacity(app.len() + 1 + title.len());
    combined.push_str(app);
    combined.push(' ');
    combined.push_str(title);
    fold(&combined)
}

/// Return true if EVERY term is a substring of `folded_haystack`.
#[inline]
pub fn matches_folded(folded_haystack: &str, terms: &[String]) -> bool {
    !terms.is_empty() && terms.iter().all(|t| folded_haystack.contains(t.as_str()))
}

/// Return true if `(app, title)` matches all folded search terms.
#[allow(dead_code)]
pub fn matches_event(app: &str, title: &str, terms: &[String]) -> bool {
    matches_folded(&search_haystack(app, title), terms)
}

#[derive(Clone, Debug, Serialize)]
pub struct SearchDay {
    pub day: String,
    pub active_sec: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct SearchMonth {
    pub month: String,
    pub active_sec: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct SearchCategory {
    pub category: &'static str,
    pub group: &'static str,
    pub active_sec: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct SearchTitle {
    pub app: String,
    pub title: String,
    pub active_sec: f64,
    pub raw_sec: f64,
    pub first_day: String,
    pub last_day: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct SearchResult {
    pub q: String,
    pub took_ms: u64,
    pub active_sec: f64,
    pub raw_sec: f64,
    pub days_count: usize,
    pub first_day: Option<String>,
    pub last_day: Option<String>,
    pub by_day: Vec<SearchDay>,
    pub by_month: Vec<SearchMonth>,
    pub by_category: Vec<SearchCategory>,
    pub titles: Vec<SearchTitle>,
}

#[derive(Clone, Debug)]
struct SearchPair {
    app: String,
    title: String,
    display_title: String,
    folded: String,
}

#[derive(Clone, Copy, Debug)]
struct CompactWinEvent {
    ts: f64,
    end: f64,
    pair_idx: u32,
}

/// In-memory index of all precedence-resolved window events + merged not-AFK intervals for fast full-history search.
#[derive(Clone, Debug)]
pub struct SearchIndex {
    pairs: Vec<SearchPair>,
    events: Vec<CompactWinEvent>,
    merged_afk: Vec<(f64, f64)>,
}

struct TitleAcc {
    active_sec: f64,
    raw_sec: f64,
    act_first_dk: Option<i64>,
    act_last_dk: Option<i64>,
    raw_first_dk: Option<i64>,
    raw_last_dk: Option<i64>,
}

impl SearchIndex {
    /// Load all events using `load_all_events_with_precedence` and build the compact search index.
    pub fn from_db(conn: &Connection) -> Result<Self, Box<dyn Error>> {
        let (win, afk) = load_all_events_with_precedence(conn)?;
        Ok(Self::from_events(win, afk))
    }

    /// Build a search index from already-loaded window and AFK events.
    pub fn from_events(win: Vec<WinEvent>, afk: Vec<AfkEvent>) -> Self {
        let not_afk: Vec<(f64, f64)> = afk
            .into_iter()
            .filter(|e| e.status == "not-afk" && e.dur > 0.0)
            .map(|e| (e.ts, e.ts + e.dur))
            .collect();
        let merged_afk = merge_intervals(not_afk, 0.0);

        let mut pair_map: HashMap<(String, String), u32> = HashMap::new();
        let mut pairs: Vec<SearchPair> = Vec::new();
        let mut events: Vec<CompactWinEvent> = Vec::with_capacity(win.len());

        for ev in win {
            if ev.dur <= 0.0 {
                continue;
            }
            let end = ev.ts + ev.dur;
            let key = (ev.app, ev.title);
            let pair_idx = if let Some(&idx) = pair_map.get(&key) {
                idx
            } else {
                let idx = pairs.len() as u32;
                let (app, title) = key;
                let display_title = if is_browser_app(&app) {
                    let stripped = strip_browser_suffix(&title);
                    if stripped.is_empty() {
                        py_strip(&title).to_string()
                    } else {
                        stripped
                    }
                } else {
                    py_strip(&title).to_string()
                };
                let folded = search_haystack(&app, &title);
                pair_map.insert((app.clone(), title.clone()), idx);
                pairs.push(SearchPair {
                    app,
                    title,
                    display_title,
                    folded,
                });
                idx
            };
            events.push(CompactWinEvent {
                ts: ev.ts,
                end,
                pair_idx,
            });
        }

        events.sort_by(|a, b| a.ts.total_cmp(&b.ts));

        Self {
            pairs,
            events,
            merged_afk,
        }
    }

    /// Execute a search query over the index, optionally bounded by `[from_ts, to_ts)`.
    pub fn search(
        &self,
        q_clean: &str,
        terms: &[String],
        from_ts: Option<f64>,
        to_ts: Option<f64>,
        tz_offset_sec: i64,
        user_rules: &UserRules,
    ) -> SearchResult {
        let pair_match: Vec<bool> = self
            .pairs
            .iter()
            .map(|p| matches_folded(&p.folded, terms))
            .collect();

        let mut pair_cat: Vec<Option<&'static str>> = vec![None; self.pairs.len()];

        let mut raw_sec_total = 0.0_f64;
        let mut active_sec_total = 0.0_f64;
        let mut day_active: BTreeMap<i64, f64> = BTreeMap::new();
        let mut cat_active: HashMap<&'static str, f64> = HashMap::new();
        let mut title_acc: HashMap<(&str, &str), TitleAcc> = HashMap::new();

        let mut afk_idx = match from_ts {
            Some(f) => self.merged_afk.partition_point(|a| a.1 <= f),
            None => 0usize,
        };
        let mut pieces: Vec<(f64, f64)> = Vec::new();

        for ev in &self.events {
            if let Some(t) = to_ts {
                if ev.ts >= t {
                    break;
                }
            }
            if let Some(f) = from_ts {
                if ev.end <= f {
                    continue;
                }
            }
            let pidx = ev.pair_idx as usize;
            if !pair_match[pidx] {
                continue;
            }

            let r_s = match from_ts {
                Some(f) => ev.ts.max(f),
                None => ev.ts,
            };
            let r_e = match to_ts {
                Some(t) => ev.end.min(t),
                None => ev.end,
            };
            if r_e <= r_s {
                continue;
            }
            let raw_len = r_e - r_s;
            raw_sec_total += raw_len;

            let mut raw_min_dk: Option<i64> = None;
            let mut raw_max_dk: Option<i64> = None;
            for_each_day_piece(r_s, r_e, tz_offset_sec, |dk, _ps, _pe| {
                raw_min_dk = Some(match raw_min_dk {
                    Some(m) => m.min(dk),
                    None => dk,
                });
                raw_max_dk = Some(match raw_max_dk {
                    Some(m) => m.max(dk),
                    None => dk,
                });
            });

            intersect_intervals(ev.ts, ev.end, &self.merged_afk, &mut afk_idx, &mut pieces);
            let mut ev_act = 0.0_f64;
            let mut act_min_dk: Option<i64> = None;
            let mut act_max_dk: Option<i64> = None;

            for &(a_s, a_e) in &pieces {
                let cs = match from_ts {
                    Some(f) => a_s.max(f),
                    None => a_s,
                };
                let ce = match to_ts {
                    Some(t) => a_e.min(t),
                    None => a_e,
                };
                if ce <= cs {
                    continue;
                }
                for_each_day_piece(cs, ce, tz_offset_sec, |dk, ps, pe| {
                    let plen = pe - ps;
                    ev_act += plen;
                    *day_active.entry(dk).or_insert(0.0) += plen;
                    act_min_dk = Some(match act_min_dk {
                        Some(m) => m.min(dk),
                        None => dk,
                    });
                    act_max_dk = Some(match act_max_dk {
                        Some(m) => m.max(dk),
                        None => dk,
                    });
                });
            }

            let pair = &self.pairs[pidx];
            if ev_act > 0.0 {
                active_sec_total += ev_act;
                let cat = match pair_cat[pidx] {
                    Some(c) => c,
                    None => {
                        let (c, _site, _af) =
                            categorize_with_rules(&pair.app, &pair.title, user_rules);
                        pair_cat[pidx] = Some(c);
                        c
                    }
                };
                *cat_active.entry(cat).or_insert(0.0) += ev_act;
            }

            let entry = title_acc
                .entry((pair.app.as_str(), pair.display_title.as_str()))
                .or_insert_with(|| TitleAcc {
                    active_sec: 0.0,
                    raw_sec: 0.0,
                    act_first_dk: None,
                    act_last_dk: None,
                    raw_first_dk: None,
                    raw_last_dk: None,
                });
            entry.raw_sec += raw_len;
            entry.active_sec += ev_act;
            if let Some(d) = raw_min_dk {
                entry.raw_first_dk = Some(match entry.raw_first_dk {
                    Some(m) => m.min(d),
                    None => d,
                });
            }
            if let Some(d) = raw_max_dk {
                entry.raw_last_dk = Some(match entry.raw_last_dk {
                    Some(m) => m.max(d),
                    None => d,
                });
            }
            if let Some(d) = act_min_dk {
                entry.act_first_dk = Some(match entry.act_first_dk {
                    Some(m) => m.min(d),
                    None => d,
                });
            }
            if let Some(d) = act_max_dk {
                entry.act_last_dk = Some(match entry.act_last_dk {
                    Some(m) => m.max(d),
                    None => d,
                });
            }
        }

        let mut by_day: Vec<SearchDay> = Vec::with_capacity(day_active.len());
        let mut month_raw: BTreeMap<String, f64> = BTreeMap::new();
        for (dk, sec) in day_active {
            let day_str = day_key_from_dk(dk);
            let rounded = round2(sec);
            if rounded > 0.0 {
                by_day.push(SearchDay {
                    day: day_str.clone(),
                    active_sec: rounded,
                });
            }
            if sec > 0.0 {
                let month = day_str[..7].to_string();
                *month_raw.entry(month).or_insert(0.0) += sec;
            }
        }

        let by_month: Vec<SearchMonth> = month_raw
            .into_iter()
            .filter_map(|(month, sec)| {
                let r = round2(sec);
                if r > 0.0 {
                    Some(SearchMonth {
                        month,
                        active_sec: r,
                    })
                } else {
                    None
                }
            })
            .collect();

        let days_count = by_day.len();
        let first_day = by_day.first().map(|d| d.day.clone());
        let last_day = by_day.last().map(|d| d.day.clone());

        let mut by_category: Vec<SearchCategory> = cat_active
            .into_iter()
            .filter_map(|(category, sec)| {
                let r = round2(sec);
                if r > 0.0 {
                    Some(SearchCategory {
                        category,
                        group: group_of(category),
                        active_sec: r,
                    })
                } else {
                    None
                }
            })
            .collect();
        by_category.sort_by(|a, b| {
            b.active_sec
                .total_cmp(&a.active_sec)
                .then_with(|| a.category.cmp(b.category))
        });

        let mut titles: Vec<SearchTitle> = title_acc
            .into_iter()
            .filter_map(|((app, title), acc)| {
                let first_dk = acc.act_first_dk.or(acc.raw_first_dk)?;
                let last_dk = acc.act_last_dk.or(acc.raw_last_dk)?;
                if round2(acc.active_sec) <= 0.0 && round2(acc.raw_sec) <= 0.0 {
                    return None;
                }
                Some(SearchTitle {
                    app: app.to_string(),
                    title: title.to_string(),
                    active_sec: acc.active_sec,
                    raw_sec: acc.raw_sec,
                    first_day: day_key_from_dk(first_dk),
                    last_day: day_key_from_dk(last_dk),
                })
            })
            .collect();
        titles.sort_by(|a, b| {
            b.active_sec
                .total_cmp(&a.active_sec)
                .then_with(|| b.raw_sec.total_cmp(&a.raw_sec))
                .then_with(|| a.app.cmp(&b.app))
                .then_with(|| a.title.cmp(&b.title))
        });
        titles.truncate(30);
        for t in &mut titles {
            t.active_sec = round2(t.active_sec);
            t.raw_sec = round2(t.raw_sec);
        }

        SearchResult {
            q: q_clean.to_string(),
            took_ms: 0,
            active_sec: round2(active_sec_total),
            raw_sec: round2(raw_sec_total),
            days_count,
            first_day,
            last_day,
            by_day,
            by_month,
            by_category,
            titles,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_rule(id: i64, kind: &str, value: &str, category: &str) -> CatRule {
        CatRule {
            id,
            kind: kind.to_string(),
            value: value.to_string(),
            category: category.to_string(),
            created_ts: 1_700_000_000.0,
        }
    }

    #[test]
    fn test_rule_matching_each_kind() {
        let ur = UserRules::from_rules(&[
            mk_rule(1, "app", "credentialuibroker.exe", "system_idle"),
            mk_rule(2, "site", "Activity", "work_ai_dev"),
            mk_rule(3, "title", "Jane Doe —", "work_ai_dev"),
        ]);

        // app rule matches case-insensitively and overrides built-in other_app
        let (cat, site, af) =
            categorize_with_rules("CredentialUIBroker.exe", "Windows Security", &ur);
        assert_eq!(cat, "system_idle");
        assert_eq!(site, None);
        assert_eq!(af, "credentialuibroker.exe");

        // site rule matches browser window with matching extract_site (case-insensitive)
        let (cat, site, _) =
            categorize_with_rules("zen.exe", "Logs | activity - Zen Browser", &ur);
        assert_eq!(cat, "work_ai_dev");
        assert_eq!(site.as_deref(), Some("activity"));

        // site rule does NOT match non-browser window
        let (cat, site, _) = categorize_with_rules("notepad.exe", "Logs | Activity", &ur);
        assert_eq!(cat, "other_app");
        assert_eq!(site, None);

        // title rule matches contains with Turkish folding on browser and non-browser
        let (cat, site, _) = categorize_with_rules(
            "firefox.exe",
            "Jane Doe — Portfolio - Mozilla Firefox",
            &ur,
        );
        assert_eq!(cat, "work_ai_dev");
        assert_eq!(site.as_deref(), Some("Portfolio"));

        // Unmatched falls back to built-in categorize()
        let (cat, _, _) = categorize_with_rules("code.exe", "main.rs - Visual Studio Code", &ur);
        assert_eq!(cat, "work_ai_dev");
    }

    #[test]
    fn test_rule_priority_order_and_longest_first() {
        // Priority: app > site > title
        let ur = UserRules::from_rules(&[
            mk_rule(1, "title", "Docs", "shopping"),
            mk_rule(2, "site", "MySite", "social_chat"),
            mk_rule(3, "app", "firefox.exe", "games"),
        ]);
        let (cat, site, _) =
            categorize_with_rules("firefox.exe", "Docs - MySite - Mozilla Firefox", &ur);
        assert_eq!(cat, "games");
        assert_eq!(site.as_deref(), Some("MySite"));

        // Without app rule, site beats title
        let ur2 = UserRules::from_rules(&[
            mk_rule(1, "title", "Docs", "shopping"),
            mk_rule(2, "site", "MySite", "social_chat"),
        ]);
        let (cat, _, _) =
            categorize_with_rules("firefox.exe", "Docs - MySite - Mozilla Firefox", &ur2);
        assert_eq!(cat, "social_chat");

        // Within a kind (title), longest value wins regardless of insertion order / id
        let ur3 = UserRules::from_rules(&[
            mk_rule(1, "title", "Jane Doe", "social_chat"),
            mk_rule(2, "title", "Jane Doe — Portfolio", "work_ai_dev"),
            mk_rule(3, "title", "Portfolio", "games"),
        ]);
        let (cat, _, _) = categorize_with_rules(
            "zen.exe",
            "Jane Doe — Portfolio — Zen Browser",
            &ur3,
        );
        assert_eq!(cat, "work_ai_dev");
    }

    #[test]
    fn test_rule_turkish_fold_case_and_whitespace_bom() {
        let ur = UserRules::from_rules(&[
            mk_rule(1, "title", "\u{feff}  Şehir İstatistikleri — Öğrenci  \r\n", "work_office_ads_etsy"),
            mk_rule(2, "site", "  Çalışma  ", "work_ai_dev"),
            mk_rule(3, "app", "  İSTATİSTİK.EXE  ", "work_ai_dev"),
        ]);

        // Turkish I/İ/ı, Ş/ş, Ğ/ğ, Ç/ç, Ö/ö, Ü/ü folding
        let (cat, _, _) = categorize_with_rules(
            "chrome.exe",
            "SEHIR ISTATISTIKLERI — OGRENCI - Google Chrome",
            &ur,
        );
        assert_eq!(cat, "work_office_ads_etsy");

        let (cat, _, _) = categorize_with_rules(
            "firefox.exe",
            "Rapor | CALISMA - Mozilla Firefox",
            &ur,
        );
        assert_eq!(cat, "work_ai_dev");

        let (cat, _, _) = categorize_with_rules("istatistik.exe", "Window", &ur);
        assert_eq!(cat, "work_ai_dev");

        // User rule overrides built-in YouTube rule
        let ur_override = UserRules::from_rules(&[mk_rule(1, "title", "Rust Tutorial", "work_ai_dev")]);
        let (cat, _, _) = categorize_with_rules(
            "chrome.exe",
            "Rust Tutorial - YouTube - Google Chrome",
            &ur_override,
        );
        assert_eq!(cat, "work_ai_dev");
    }

    #[test]
    fn test_canonical_helpers_and_empty_rules_parity() {
        assert_eq!(CATEGORIES.len(), 12);
        for c in CATEGORIES {
            assert_eq!(canonical_category(c.id), Some(c.id));
            assert_eq!(group_of(c.id), c.group);
        }
        assert_eq!(canonical_category("  \u{feff}work_ai_dev  "), Some("work_ai_dev"));
        assert_eq!(canonical_category("not_a_cat"), None);
        assert_eq!(canonical_rule_kind(" APP "), Some("app"));
        assert_eq!(canonical_rule_kind("bad"), None);

        let empty = UserRules::default();
        assert!(empty.is_empty());
        assert_eq!(
            categorize_with_rules("zen.exe", "Logs | Activity - Zen Browser", &empty),
            categorize("zen.exe", "Logs | Activity - Zen Browser")
        );
    }

    #[test]
    fn test_db_rules_upsert_delete_and_uncategorized() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE events (bucket TEXT NOT NULL, id INTEGER NOT NULL, ts REAL NOT NULL, dur REAL NOT NULL, app TEXT, title TEXT, status TEXT, PRIMARY KEY (bucket, id));
             CREATE TABLE own_spans (start_ts REAL NOT NULL, end_ts REAL NOT NULL);
             CREATE TABLE cat_rules (id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, value TEXT NOT NULL, category TEXT NOT NULL, created_ts REAL NOT NULL, UNIQUE(kind, value));",
        )
        .unwrap();

        let t0 = 1_700_000_000.0;
        conn.execute(
            "INSERT INTO events VALUES ('gu-afk', 1, ?1, 3600.0, NULL, NULL, 'not-afk')",
            params![t0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO events VALUES ('gu-window', 1, ?1, 600.0, 'CredentialUIBroker.exe', 'Windows Security', NULL)",
            params![t0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO events VALUES ('gu-window', 2, ?1, 1200.0, 'zen.exe', 'Logs | Activity - Zen Browser', NULL)",
            params![t0 + 600.0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO events VALUES ('gu-window', 3, ?1, 900.0, 'firefox.exe', 'SinglePageApp - Mozilla Firefox', NULL)",
            params![t0 + 1800.0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO events VALUES ('gu-window', 4, ?1, 900.0, 'code.exe', 'main.rs', NULL)",
            params![t0 + 2700.0],
        )
        .unwrap();

        let res0 = compute_uncategorized(&conn, t0, t0 + 3600.0).unwrap();
        assert_eq!(res0.active_sec_total, 3600.0);
        assert_eq!(res0.uncategorized_sec, 2700.0);
        assert_eq!(res0.pct, 75.0);
        assert_eq!(res0.items.len(), 3);
        assert_eq!(res0.items[0].kind, "site");
        assert_eq!(res0.items[0].value, "Activity");
        assert_eq!(res0.items[1].kind, "title");
        assert_eq!(res0.items[1].value, "SinglePageApp");
        assert_eq!(res0.items[2].kind, "app");
        assert_eq!(res0.items[2].value, "CredentialUIBroker.exe");

        // Upsert rules (including case-insensitive update on same app)
        let id1 = upsert_cat_rule(&mut conn, "app", "credentialuibroker.exe", "games", t0).unwrap();
        let id1b = upsert_cat_rule(&mut conn, "app", "CredentialUIBroker.exe", "system_idle", t0 + 1.0).unwrap();
        assert_eq!(id1, id1b);
        let id2 = upsert_cat_rule(&mut conn, "site", "Activity", "work_ai_dev", t0 + 2.0).unwrap();
        assert_ne!(id1, id2);
        assert_eq!(load_cat_rules(&conn).unwrap().len(), 2);

        let res1 = compute_uncategorized(&conn, t0, t0 + 3600.0).unwrap();
        assert_eq!(res1.uncategorized_sec, 900.0);
        assert_eq!(res1.pct, 25.0);
        assert_eq!(res1.items.len(), 1);
        assert_eq!(res1.items[0].kind, "title");

        assert!(delete_cat_rule(&conn, id2).unwrap());
        assert!(!delete_cat_rule(&conn, 99999).unwrap());
        let res2 = compute_uncategorized(&conn, t0, t0 + 3600.0).unwrap();
        assert_eq!(res2.uncategorized_sec, 2100.0);
    }

    #[test]
    fn test_search_terms_and_matching() {
        // Min length 2 chars (including Turkish 2-byte UTF-8 single char)
        assert!(parse_search_terms("").is_err());
        assert!(parse_search_terms("   ").is_err());
        assert!(parse_search_terms("a").is_err());
        assert!(parse_search_terms("ı").is_err());
        assert!(parse_search_terms("  İ  ").is_err());
        assert!(parse_search_terms("\"a\"").is_err());
        assert!(parse_search_terms("\"   \"").is_err());

        // Basic AND terms + case insensitivity + surrounding spaces + BOM/CRLF
        let (clean, terms) = parse_search_terms("\u{feff}  Growth   UP \r\n").unwrap();
        assert_eq!(clean, "Growth   UP");
        assert_eq!(terms, vec!["growth", "up"]);
        assert!(matches_event(
            "firefox.exe",
            "Growth Up! — Alışkanlık & Zaman Takibi — Mozilla Firefox",
            &terms
        ));
        assert!(matches_event("growth.exe", "Keep it up!", &terms));
        assert!(!matches_event("firefox.exe", "Growth Analytics", &terms));

        // Quoted phrase = one term (order & spacing matter)
        let (clean_q, terms_q) = parse_search_terms("  \"Weekly Report\"  ").unwrap();
        assert_eq!(clean_q, "\"Weekly Report\"");
        assert_eq!(terms_q, vec!["weekly report"]);
        assert!(matches_event(
            "chrome.exe",
            "WEEKLY REPORT — Yapay Zekâ - Google Chrome",
            &terms_q
        ));
        assert!(!matches_event(
            "chrome.exe",
            "Face is Clean - Google Chrome",
            &terms_q
        ));

        // Mixed quoted phrase + normal term
        let (_, mixed) = parse_search_terms("\"weekly report\" yapay").unwrap();
        assert_eq!(mixed, vec!["weekly report", "yapay"]);
        assert!(matches_event(
            "chrome.exe",
            "Weekly Report — Yapay Zekâ",
            &mixed
        ));
        assert!(!matches_event("chrome.exe", "Weekly Report App", &mixed));

        // Turkish fold (İ/I/ı, Ş/ş, Ğ/ğ, Ü/ü, Ö/ö, Ç/ç)
        let (_, tr_terms) = parse_search_terms("İSTANBUL çağrı öğrenci").unwrap();
        assert_eq!(tr_terms, vec!["istanbul", "cagri", "ogrenci"]);
        assert!(matches_event(
            "zen.exe",
            "istanbul CAGRI OGRENCI portalı",
            &tr_terms
        ));
        let (_, tr_terms2) = parse_search_terms("şifre ğüöç").unwrap();
        assert!(matches_event("app.exe", "SIFRE GUOC", &tr_terms2));

        // Emoji and very long title
        let long_title = format!("{} 🚀 Rust Search {}", "x".repeat(5000), "🎯".repeat(50));
        let (_, emoji_terms) = parse_search_terms("🚀 rust").unwrap();
        assert!(matches_event("code.exe", &long_title, &emoji_terms));
    }

    #[test]
    fn test_search_index_active_raw_precedence_and_browser_suffix() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE events (bucket TEXT NOT NULL, id INTEGER NOT NULL, ts REAL NOT NULL, dur REAL NOT NULL, app TEXT, title TEXT, status TEXT, PRIMARY KEY (bucket, id));
             CREATE TABLE own_spans (start_ts REAL NOT NULL, end_ts REAL NOT NULL);
             CREATE TABLE cat_rules (id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, value TEXT NOT NULL, category TEXT NOT NULL, created_ts REAL NOT NULL, UNIQUE(kind, value));",
        )
        .unwrap();

        // Day 2025-05-01 starts at 2025-05-01 05:00+03:00 = 2025-05-01 02:00Z
        let (d1_s, _d1_e) = crate::timeutil::day_bounds("2025-05-01", 10_800).unwrap();
        let (d2_s, _d2_e) = crate::timeutil::day_bounds("2025-05-02", 10_800).unwrap();

        // Day 1 AW: 1000s raw on YouTube, but only first 600s not-afk
        conn.execute(
            "INSERT INTO events VALUES ('afk', 1, ?1, 600.0, NULL, NULL, 'not-afk')",
            params![d1_s + 3600.0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO events VALUES ('win', 1, ?1, 1000.0, 'firefox.exe', 'Rust Video - YouTube — Mozilla Firefox', NULL)",
            params![d1_s + 3600.0],
        )
        .unwrap();

        // Day 2: AW has 500s overlapping own_spans; gu-window has 300s inside own_spans (precedence!)
        conn.execute(
            "INSERT INTO own_spans VALUES (?1, ?2)",
            params![d2_s + 3600.0, d2_s + 4200.0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO events VALUES ('afk', 2, ?1, 600.0, NULL, NULL, 'not-afk')",
            params![d2_s + 3600.0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO events VALUES ('win', 2, ?1, 500.0, 'firefox.exe', 'Rust Video - YouTube — Mozilla Firefox', NULL)",
            params![d2_s + 3600.0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO events VALUES ('gu-afk', 1, ?1, 300.0, NULL, NULL, 'not-afk')",
            params![d2_s + 3600.0],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO events VALUES ('gu-window', 1, ?1, 300.0, 'firefox.exe', 'Rust Video - YouTube — Mozilla Firefox', NULL)",
            params![d2_s + 3600.0],
        )
        .unwrap();

        // User rule recategorizes Rust Video as work_ai_dev
        upsert_cat_rule(&mut conn, "title", "Rust Video", "work_ai_dev", d2_s).unwrap();
        let rules = load_user_rules(&conn).unwrap();

        let idx = SearchIndex::from_db(&conn).unwrap();
        let (clean, terms) = parse_search_terms("youtube").unwrap();
        let res = idx.search(&clean, &terms, None, None, 10_800, &rules);

        assert_eq!(res.raw_sec, 1300.0); // 1000 (AW d1) + 300 (gu d2; AW d2 clipped by own_spans)
        assert_eq!(res.active_sec, 900.0); // 600 (d1) + 300 (d2)
        assert_eq!(res.days_count, 2);
        assert_eq!(res.first_day.as_deref(), Some("2025-05-01"));
        assert_eq!(res.last_day.as_deref(), Some("2025-05-02"));
        assert_eq!(res.by_day.len(), 2);
        assert_eq!(res.by_month.len(), 1);
        assert_eq!(res.by_month[0].month, "2025-05");
        assert_eq!(res.by_month[0].active_sec, 900.0);
        assert_eq!(res.by_category.len(), 1);
        assert_eq!(res.by_category[0].category, "work_ai_dev");
        assert_eq!(res.by_category[0].group, "work");
        assert_eq!(res.titles.len(), 1);
        assert_eq!(res.titles[0].title, "Rust Video - YouTube"); // browser suffix stripped
        assert_eq!(res.titles[0].app, "firefox.exe");
        assert_eq!(res.titles[0].first_day, "2025-05-01");
        assert_eq!(res.titles[0].last_day, "2025-05-02");

        // Date range filter: day 2 only
        let res_d2 = idx.search(&clean, &terms, Some(d2_s), Some(d2_s + 86_400.0), 10_800, &rules);
        assert_eq!(res_d2.raw_sec, 300.0);
        assert_eq!(res_d2.active_sec, 300.0);
        assert_eq!(res_d2.days_count, 1);
        assert_eq!(res_d2.first_day.as_deref(), Some("2025-05-02"));
    }

    #[test]
    fn test_compute_top_apps_range_site_and_idle_exclusion() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE events (bucket TEXT NOT NULL, id INTEGER NOT NULL, ts REAL NOT NULL, dur REAL NOT NULL, app TEXT, title TEXT, status TEXT, PRIMARY KEY (bucket, id));
             CREATE TABLE own_spans (start_ts REAL NOT NULL, end_ts REAL NOT NULL);
             CREATE TABLE cat_rules (id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, value TEXT NOT NULL, category TEXT NOT NULL, created_ts REAL NOT NULL, UNIQUE(kind, value));",
        )
        .unwrap();

        let (d1_s, d1_e) = crate::timeutil::day_bounds("2026-12-01", 10_800).unwrap();
        conn.execute(
            "INSERT INTO events VALUES ('gu-afk', 1, ?1, 3600.0, NULL, NULL, 'not-afk')",
            params![d1_s + 3600.0],
        )
        .unwrap();
        // Browser with site -> grouped under "YouTube"
        conn.execute(
            "INSERT INTO events VALUES ('gu-window', 1, ?1, 1200.0, 'firefox.exe', 'Rust Video - YouTube — Mozilla Firefox', NULL)",
            params![d1_s + 3600.0],
        )
        .unwrap();
        // Regular app -> grouped under app name
        conn.execute(
            "INSERT INTO events VALUES ('gu-window', 2, ?1, 900.0, 'code.exe', 'server.rs - Visual Studio Code', NULL)",
            params![d1_s + 4800.0],
        )
        .unwrap();
        // System idle -> excluded
        conn.execute(
            "INSERT INTO events VALUES ('gu-window', 3, ?1, 1500.0, 'explorer.exe', 'Desktop', NULL)",
            params![d1_s + 5700.0],
        )
        .unwrap();

        let rules = load_user_rules(&conn).unwrap();
        let top = compute_top_apps_range(&conn, d1_s, d1_e, &rules, 10).unwrap();
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].name, "YouTube");
        assert_eq!(top[0].group, "video");
        assert_eq!(top[0].kind, "site");
        assert_eq!(round2(top[0].sec), 1200.0);
        assert_eq!(top[1].name, "code.exe");
        assert_eq!(top[1].group, "work");
        assert_eq!(top[1].kind, "app");
        assert_eq!(round2(top[1].sec), 900.0);
    }

    #[test]
    fn test_timeline_segment_item_aggregation_and_top_titles() {
        let base = 1_700_000_000.0;
        let long_tr_title = format!(
            "\u{feff}  Şehir İstatistikleri — {} — Mozilla Firefox  \r\n",
            "çğıöşüİ".repeat(25)
        );
        let cleaned_long = clean_display_title("firefox.exe", &long_tr_title, MAX_DISPLAY_TITLE_CHARS);
        assert!(cleaned_long.chars().count() <= MAX_DISPLAY_TITLE_CHARS);
        assert!(!cleaned_long.contains("Mozilla Firefox"));
        assert!(!cleaned_long.starts_with('\u{feff}'));
        assert!(cleaned_long.ends_with('…'));

        // Segment 1 (work): 6 distinct items merged across <60s AFK gaps; spans 640s, active = 600s (10.0 min)
        let mut pieces = vec![
            TimelinePiece {
                start: base,
                end: base + 240.0,
                group: "work",
                display_app: "code.exe".to_string(),
                item_app: "code.exe".to_string(),
                item_title: clean_display_title("code.exe", "  server.rs — growth-up  ", 120),
            },
            // 20s AFK gap (<60s -> stays in same segment, but NOT counted in active_min)
            TimelinePiece {
                start: base + 260.0,
                end: base + 380.0,
                group: "work",
                display_app: "GitHub".to_string(),
                item_app: "firefox.exe".to_string(),
                item_title: clean_display_title(
                    "firefox.exe",
                    "Pull Requests - GitHub — Mozilla Firefox",
                    120,
                ),
            },
            // Same title with different dash/browser suffix -> aggregates together
            TimelinePiece {
                start: base + 380.0,
                end: base + 440.0,
                group: "work",
                display_app: "GitHub".to_string(),
                item_app: "firefox.exe".to_string(),
                item_title: clean_display_title(
                    "firefox.exe",
                    "Pull Requests - GitHub - Mozilla Firefox",
                    120,
                ),
            },
            // 20s gap (<60s), then 4 more titles so segment has 6 total items (should keep top 5)
            TimelinePiece {
                start: base + 460.0,
                end: base + 530.0,
                group: "work",
                display_app: "claude.exe".to_string(),
                item_app: "claude.exe".to_string(),
                item_title: "Claude".to_string(),
            },
            TimelinePiece {
                start: base + 530.0,
                end: base + 580.0,
                group: "work",
                display_app: "firefox.exe".to_string(),
                item_app: "firefox.exe".to_string(),
                item_title: cleaned_long.clone(),
            },
            TimelinePiece {
                start: base + 580.0,
                end: base + 620.0,
                group: "work",
                display_app: "windowsterminal.exe".to_string(),
                item_app: "windowsterminal.exe".to_string(),
                item_title: "PowerShell".to_string(),
            },
            TimelinePiece {
                start: base + 620.0,
                end: base + 640.0,
                group: "work",
                display_app: "code.exe".to_string(),
                item_app: "code.exe".to_string(),
                item_title: "metrics.rs — growth-up".to_string(),
            },
            // Brief 25s video blip (filtered out since span < 60s)
            TimelinePiece {
                start: base + 700.0,
                end: base + 725.0,
                group: "video",
                display_app: "YouTube".to_string(),
                item_app: "firefox.exe".to_string(),
                item_title: "Short Clip - YouTube".to_string(),
            },
            // Segment 2 (video): 3 equal items of 33.33s each inside 100s active -> tests rounding cap invariant
            TimelinePiece {
                start: base + 1000.0,
                end: base + 1033.333,
                group: "video",
                display_app: "YouTube".to_string(),
                item_app: "chrome.exe".to_string(),
                item_title: clean_display_title("chrome.exe", "Video A - YouTube - Google Chrome", 120),
            },
            TimelinePiece {
                start: base + 1033.333,
                end: base + 1066.666,
                group: "video",
                display_app: "YouTube".to_string(),
                item_app: "chrome.exe".to_string(),
                item_title: clean_display_title("chrome.exe", "Video B - YouTube - Google Chrome", 120),
            },
            TimelinePiece {
                start: base + 1066.666,
                end: base + 1100.0,
                group: "video",
                display_app: "YouTube".to_string(),
                item_app: "chrome.exe".to_string(),
                item_title: clean_display_title("chrome.exe", "Video C - YouTube - Google Chrome", 120),
            },
        ];

        // Reverse input to verify sorting by start timestamp
        pieces.reverse();
        let segs = build_timeline_segments(pieces, 5);
        assert_eq!(segs.len(), 2);

        // Segment 1 checks
        let s1 = &segs[0];
        assert_eq!(s1.group, "work");
        assert_eq!(s1.app, "code.exe");
        assert_eq!(s1.start, base);
        assert_eq!(s1.end, base + 640.0);
        // Active time is 240 + 120 + 60 + 70 + 50 + 40 + 20 = 600s = 10.0 min (not 640s wall span!)
        assert_eq!(s1.active_min, 10.0);
        assert_eq!(s1.items.len(), 5);
        assert_eq!(s1.items[0].app, "code.exe");
        assert_eq!(s1.items[0].title, "server.rs — growth-up");
        assert_eq!(s1.items[0].min, 4.0);
        assert_eq!(s1.items[1].app, "firefox.exe");
        assert_eq!(s1.items[1].title, "Pull Requests - GitHub");
        assert_eq!(s1.items[1].min, 3.0);
        assert_eq!(s1.items[2].title, "Claude");
        assert_eq!(s1.items[3].title, cleaned_long);
        assert_eq!(s1.items[4].title, "PowerShell");
        let s1_sum_tenths: i64 = s1.items.iter().map(|i| (i.min * 10.0).round() as i64).sum();
        assert!(s1_sum_tenths <= (s1.active_min * 10.0).round() as i64);

        // Segment 2 checks: 3 * 33.33s = 100s (1.7 min); un-capped round1 would be 0.6*3 = 1.8 > 1.7
        let s2 = &segs[1];
        assert_eq!(s2.group, "video");
        assert_eq!(s2.active_min, 1.7);
        assert_eq!(s2.items.len(), 3);
        let s2_sum_tenths: i64 = s2.items.iter().map(|i| (i.min * 10.0).round() as i64).sum();
        assert!(s2_sum_tenths <= (s2.active_min * 10.0).round() as i64);

        // TopTitlesAcc check (with cap enforcement and dominant category)
        let mut tt = TopTitlesAcc::default();
        tt.add("code.exe", "server.rs — growth-up", "work_ai_dev", 240.0);
        tt.add("firefox.exe", "Pull Requests - GitHub", "work_ai_dev", 180.0);
        tt.add("chrome.exe", "Video A - YouTube", "video_series", 33.333);
        tt.add("chrome.exe", "Video B - YouTube", "video_series", 33.333);
        tt.add("chrome.exe", "Video C - YouTube", "video_series", 33.334);
        let day_tenths = py_round_i64(520.0 / 6.0);
        let top = tt.into_top(15, day_tenths);
        assert_eq!(top.len(), 5);
        assert_eq!(top[0].app, "code.exe");
        assert_eq!(top[0].category, "work_ai_dev");
        assert_eq!(top[0].group, "work");
        assert_eq!(top[0].min, 4.0);
        let top_sum_tenths: i64 = top.iter().map(|i| (i.min * 10.0).round() as i64).sum();
        assert!(top_sum_tenths <= day_tenths);
    }

    #[test]
    fn test_fold_strips_combining_dot_above_from_turkish_dotted_i() {
        let lower_from_rust = "İSTATİSTİK.EXE".to_lowercase();
        assert!(lower_from_rust.contains('\u{0307}'));
        assert_eq!(fold(&lower_from_rust), "istatistik.exe");
        assert_eq!(fold("İSTATİSTİK.EXE"), "istatistik.exe");
        assert_eq!(fold("i\u{0307}stanbul"), fold("İstanbul"));
    }

    #[test]
    fn test_concurrent_upsert_cat_rule_no_busy_snapshot() {
        use std::sync::{Arc, Barrier};
        use std::thread;

        let dir = std::env::temp_dir().join(format!(
            "gu-upsert-conc-{}-{}",
            std::process::id(),
            crate::timeutil::now_unix_f64() as u64
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let conn = crate::db::init(&dir).unwrap();
        drop(conn);

        let n = 12usize;
        let barrier = Arc::new(Barrier::new(n));
        let mut handles = Vec::with_capacity(n);
        for i in 0..n {
            let d = dir.clone();
            let b = barrier.clone();
            handles.push(thread::spawn(move || {
                let mut c = crate::db::connect(&d).unwrap();
                b.wait();
                upsert_cat_rule(
                    &mut c,
                    "app",
                    &format!("conc_app_{i}.exe"),
                    "work_ai_dev",
                    1_700_000_000.0 + i as f64,
                )
                .map_err(|e| e.to_string())
            }));
        }

        for h in handles {
            let res = h.join().expect("thread panicked");
            assert!(res.is_ok(), "concurrent upsert failed: {:?}", res.err());
        }

        let c = crate::db::connect(&dir).unwrap();
        let rules = load_cat_rules(&c).unwrap();
        assert_eq!(rules.len(), n);
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
