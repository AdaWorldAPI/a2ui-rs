//! The Morpheus desktop: a "Citrix lite" shell, slices P0 and P1 of
//! `docs/MORPHEUS-PWA-APPLICATION-DESKTOP.md`. Built only with `--features pwa`.
//!
//! - **P0, the shell.** `/desktop` renders a desktop with an app rail, tiles, internal
//!   windows for first-party surfaces (this server's own pages) and a taskbar. The app
//!   list is projected per role on the server: an app the role may not use is absent
//!   from the HTML, never hidden by CSS.
//! - **P1, direct launch.** Outlook, Teams, Word, Excel, OneDrive and SharePoint open
//!   the real Microsoft 365 web apps as ordinary links in the click itself, so no popup
//!   blocker intervenes and the link is its own fallback. Where the user installed a
//!   Microsoft PWA and the browser captures its links, that installed app opens; the
//!   browser decides, not this page. Each target is checked against [`ALLOWED_HOSTS`]
//!   before it is rendered.
//!
//! - **Portal windows.** The report-rs portal (`portal.msgraph.de`, [`PORTAL_HOSTS`]) is
//!   our own site, so its pages open as internal windows too, e.g. the ADUC view of the
//!   directory. The portal's own sign-in applies inside the window.
//!
//! - **Apps of this installation.** [`EXTRA`] names further apps of our own that open in a
//!   window of their own, so that which ones there are is a setting and not code. They
//!   are not framed: in a frame of another site a browser keeps no memory of who somebody
//!   is, and gives no camera and no microphone.
//!
//! What it does not do: frame, paint or proxy a Microsoft page, own another origin's
//! PWA, or sign anyone in. Microsoft 365 asks for its own Entra login. The role is a
//! fixture (`?role=`) until slice P3 brings ZITADEL; it is not access control.
//!
//! A launch is recorded as a Klickweg count per app id (`POST /desktop/launch`). The
//! URL, query strings and anything about the user are never recorded.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use axum::{
    Router,
    extract::RawQuery,
    http::{StatusCode, header},
    response::{Html, IntoResponse, Redirect},
    routing::{get, post},
};

/// Hosts an external launch may target. Nothing else is rendered as a launch link.
pub(crate) const ALLOWED_HOSTS: [&str; 3] = [
    "outlook.office.com",
    "teams.microsoft.com",
    "www.office.com",
];

/// Hosts of our own services whose pages may open in an internal window.
/// `portal.msgraph.de` is the same site as this desktop, so the portal's session cookie
/// is sent inside the frame. The chess service (stockfish-rs `stockfish-web`, built with
/// its `a2ui` skin) is on a Railway domain, a different site: it has no sign-in, so no
/// cookie is needed in its frame.
pub(crate) const PORTAL_HOSTS: [&str; 3] = [
    "portal.msgraph.de",
    // The PowerShell Studio (powershell-rs `ps-studio`): the same site as this desktop.
    // Its own token sign-in applies inside the window.
    "ps.msgraph.de",
    "chess-production-9c25f26e.up.railway.app",
];

/// Where an app runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Launch {
    /// A Microsoft 365 web app, opened by the browser outside this page.
    External(&'static str),
    /// A page of this server that is still a document of its own (a canvas or WebGL page
    /// with its own script), opened in an embedded window until it becomes content.
    Internal(&'static str),
    /// Addressed content of this server, opened natively in a window: the same content as
    /// its page, delivered as a fragment under the a2ui container contract
    /// (`a2ui_layout::Container`). No iframe, no second application shell.
    Native(&'static str),
    /// An app of our own from [`EXTRA`], opened by the browser outside this page.
    Own(&'static str),
    /// A page of our own portal ([`PORTAL_HOSTS`]), opened in an internal window.
    Portal(&'static str),
}

/// Roles of the fixture. Slice P3 replaces this with a server-side session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Staff,
    Guest,
}

impl Role {
    fn parse(raw: &str) -> Self {
        let role = raw
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .find(|(k, _)| *k == "role")
            .map(|(_, v)| v);
        match role {
            Some("guest") => Self::Guest,
            _ => Self::Staff,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Staff => "staff",
            Self::Guest => "guest",
        }
    }
}

/// One entry of the app registry.
#[derive(Debug, Clone, Copy)]
pub(crate) struct App {
    pub id: &'static str,
    pub label: &'static str,
    /// The pictogram, a path below `assets/launcher/` (see [`ICONS`]).
    pub icon: &'static str,
    pub hint: &'static str,
    pub launch: Launch,
    pub roles: &'static [Role],
}

const ALL: &[Role] = &[Role::Staff, Role::Guest];
const STAFF: &[Role] = &[Role::Staff];

/// The launcher pictograms (256 × 256 RGBA PNG, `assets/launcher/README.md`). The only
/// files served under `/static/launcher/`.
pub(crate) const ICONS: [(&str, &[u8]); 16] = [
    (
        "m365/outlook.png",
        include_bytes!("../assets/launcher/m365/outlook.png"),
    ),
    (
        "m365/teams.png",
        include_bytes!("../assets/launcher/m365/teams.png"),
    ),
    (
        "m365/word.png",
        include_bytes!("../assets/launcher/m365/word.png"),
    ),
    (
        "m365/excel.png",
        include_bytes!("../assets/launcher/m365/excel.png"),
    ),
    (
        "m365/onedrive.png",
        include_bytes!("../assets/launcher/m365/onedrive.png"),
    ),
    (
        "m365/sharepoint.png",
        include_bytes!("../assets/launcher/m365/sharepoint.png"),
    ),
    ("a2ui.png", include_bytes!("../assets/launcher/a2ui.png")),
    (
        "service-hub.png",
        include_bytes!("../assets/launcher/service-hub.png"),
    ),
    (
        "material-lab.png",
        include_bytes!("../assets/launcher/material-lab.png"),
    ),
    (
        "workspace.png",
        include_bytes!("../assets/launcher/workspace.png"),
    ),
    ("aduc.png", include_bytes!("../assets/launcher/aduc.png")),
    (
        "word-docs.png",
        include_bytes!("../assets/launcher/word-docs.png"),
    ),
    ("chess.png", include_bytes!("../assets/launcher/chess.png")),
    (
        "powershell.png",
        include_bytes!("../assets/launcher/powershell.png"),
    ),
    ("talk.png", include_bytes!("../assets/launcher/talk.png")),
    ("game.png", include_bytes!("../assets/launcher/game.png")),
];

/// The registry: with [`extra`], the only source of launch targets.
pub(crate) const APPS: [App; 16] = [
    App {
        id: "outlook",
        label: "Outlook",
        icon: "m365/outlook.png",
        hint: "E-Mail und Kalender",
        launch: Launch::External("https://outlook.office.com/mail/"),
        roles: ALL,
    },
    App {
        id: "teams",
        label: "Teams",
        icon: "m365/teams.png",
        hint: "Chat, Besprechungen",
        launch: Launch::External("https://teams.microsoft.com/"),
        roles: ALL,
    },
    App {
        id: "word",
        label: "Word",
        icon: "m365/word.png",
        hint: "Dokumente",
        launch: Launch::External("https://www.office.com/launch/word"),
        roles: STAFF,
    },
    App {
        id: "excel",
        label: "Excel",
        icon: "m365/excel.png",
        hint: "Tabellen",
        launch: Launch::External("https://www.office.com/launch/excel"),
        roles: STAFF,
    },
    App {
        id: "onedrive",
        label: "OneDrive",
        icon: "m365/onedrive.png",
        hint: "Eigene Dateien",
        launch: Launch::External("https://www.office.com/launch/onedrive"),
        roles: STAFF,
    },
    App {
        id: "sharepoint",
        label: "SharePoint",
        icon: "m365/sharepoint.png",
        hint: "Teamseiten",
        launch: Launch::External("https://www.office.com/launch/sharepoint"),
        roles: STAFF,
    },
    App {
        id: "paint",
        label: "A2UI Oberfläche",
        icon: "a2ui.png",
        hint: "Adressierte Oberfläche, ein Klick = eine Ordinal-Aktion",
        launch: Launch::Internal("/paint"),
        roles: ALL,
    },
    App {
        id: "surface",
        label: "Adressierte Fläche",
        icon: "a2ui.png",
        hint: "Dieselbe Oberfläche als Seite, im zweiten Bereich oder als Fenster",
        launch: Launch::Native("/surface"),
        roles: ALL,
    },
    App {
        id: "hub",
        label: "Service Hub",
        icon: "service-hub.png",
        hint: "Kacheln aus Glas (Fixture)",
        launch: Launch::Internal("/lab/optics/hub"),
        roles: STAFF,
    },
    App {
        id: "lab",
        label: "Materiallabor",
        icon: "material-lab.png",
        hint: "Optische Oberflächen",
        launch: Launch::Internal("/lab/optics"),
        roles: STAFF,
    },
    App {
        id: "aduc",
        label: "Active Directory",
        icon: "aduc.png",
        hint: "Benutzer und Computer (ADUC-Ansicht, synthetische Daten)",
        launch: Launch::Portal(
            "https://portal.msgraph.de/view/directory/rollen-vorschau?design=classic&user=u1&v=3",
        ),
        roles: STAFF,
    },
    // RPT-XLSX-PREVIEW-1 (report-rs): the portal's workbook exports as read-only previews,
    // and from there "Excel-Dokument öffnen" (the customer never sees an engine name). The portal's session and role decide what the
    // workbook holds; a role that may not have it is refused there, as for the download.
    App {
        id: "xlsx-kunden",
        label: "Kundenübersicht.xlsx",
        icon: "workspace.png",
        hint: "Arbeitsmappe als Vorschau (schreibgeschützt), auf Wunsch als Excel-Dokument",
        launch: Launch::Portal("https://portal.msgraph.de/view/xlsx/kunden"),
        roles: STAFF,
    },
    App {
        id: "xlsx-ansprechpartner",
        label: "Ansprechpartner.xlsx",
        icon: "workspace.png",
        hint: "Arbeitsmappe als Vorschau (schreibgeschützt), auf Wunsch als Excel-Dokument",
        launch: Launch::Portal("https://portal.msgraph.de/view/xlsx/ansprechpartner"),
        roles: STAFF,
    },
    App {
        id: "word-docs",
        label: "Word-Dokumente",
        icon: "word-docs.png",
        hint: "Kundendokumente ansehen (Vorschau, nur lesen)",
        // The portal's documents of the signed-in viewer's customers, each opening
        // as a preview with "Word-Dokument öffnen" (view only) in this window.
        launch: Launch::Portal("https://portal.msgraph.de/view/word"),
        roles: STAFF,
    },
    // The chess studio (stockfish-rs `stockfish-web`): a board whose moves are the
    // `chess_position` class's `move` action, the same operation as its A2UI projection.
    App {
        id: "chess",
        label: "Schach",
        icon: "chess.png",
        hint: "Brett und Analyse (Stockfish-Bewertung)",
        launch: Launch::Portal("https://chess-production-9c25f26e.up.railway.app/"),
        roles: ALL,
    },
    // The PowerShell Studio (powershell-rs `ps-studio`): script library, Codegraph,
    // workflow and run views. Scripts run in that service, never in this desktop.
    App {
        id: "powershell-studio",
        label: "PowerShell Studio",
        icon: "powershell.png",
        hint: "Skripte, Codegraph, Workflows und Läufe",
        launch: Launch::Portal("https://ps.msgraph.de/"),
        roles: STAFF,
    },
];

/// The variable with the apps of this installation, one per line or separated by `;`:
/// `id|label|icon|hint|https://host/path`. Everybody who opens the desktop sees them, so
/// no key belongs in an address.
const EXTRA: &str = "DESKTOP_APPS";

/// The apps of [`EXTRA`]. A line that is not one is left out and named in the log by its
/// number only, as its text may hold what somebody pasted by mistake.
fn extra_apps(text: &'static str) -> Vec<App> {
    let mut apps: Vec<App> = Vec::new();
    let lines = text.split([';', '\n']).map(str::trim);
    for (n, line) in lines.enumerate().filter(|(_, l)| !l.is_empty()) {
        let parts: Vec<&'static str> = line.split('|').map(str::trim).collect();
        let app = match parts[..] {
            [id, label, icon, hint, url]
                if !id.is_empty()
                    && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    && !label.is_empty()
                    && ICONS.iter().any(|(name, _)| *name == icon)
                    && allowed_own(url)
                    && !APPS.iter().chain(&apps).any(|a| a.id == id) =>
            {
                App {
                    id,
                    label,
                    icon,
                    hint,
                    launch: Launch::Own(url),
                    roles: STAFF,
                }
            }
            _ => {
                eprintln!("{EXTRA}: entry {} is not an app and is left out", n + 1);
                continue;
            }
        };
        apps.push(app);
    }
    apps
}

/// The apps of this installation, read once.
fn extra() -> &'static [App] {
    static E: OnceLock<Vec<App>> = OnceLock::new();
    E.get_or_init(|| match std::env::var(EXTRA) {
        Ok(text) => extra_apps(Box::leak(text.into_boxed_str())),
        Err(_) => Vec::new(),
    })
}

/// Every app there is, those of this installation last.
fn registry() -> impl Iterator<Item = &'static App> {
    APPS.iter().chain(extra())
}

/// A target of [`EXTRA`] passes only as `https://<host>/...` with no credentials, no port
/// and nothing behind a `#`, where such pages take their keys.
fn allowed_own(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?']).next().unwrap_or("");
    host.contains('.')
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        && !url.contains(['#', '\\'])
}

/// An external target passes only as `https://<allowed host>/...` with no credentials
/// and no port.
pub(crate) fn allowed_external(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    ALLOWED_HOSTS.contains(&host)
}

/// A portal target passes only as `https://<portal host>/...` with no credentials and no
/// port.
pub(crate) fn allowed_portal(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    PORTAL_HOSTS.contains(&host)
}

/// The apps a role may use, in registry order, with invalid external targets removed.
pub(crate) fn projected(role: Role) -> Vec<&'static App> {
    registry()
        .filter(|a| a.roles.contains(&role))
        .filter(|a| match a.launch {
            Launch::External(u) => allowed_external(u),
            Launch::Internal(p) | Launch::Native(p) => p.starts_with('/') && !p.starts_with("//"),
            Launch::Portal(u) => allowed_portal(u),
            Launch::Own(u) => allowed_own(u),
        })
        .collect()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// One app as a launcher element: a link for external apps, a button for internal ones.
fn app_tag(a: &App, class: &str) -> String {
    let img = format!(
        r#"<img class="ico" src="/static/launcher/{}" alt="" width="32" height="32">"#,
        esc(a.icon)
    );
    let out = match a.launch {
        Launch::External(_) | Launch::Own(_) => r#"<span class="out" aria-hidden="true">↗</span>"#,
        Launch::Internal(_) | Launch::Portal(_) | Launch::Native(_) => "",
    };
    // On the launcher grid the pictogram sits in a squircle (the glass surface) and the
    // label below it on the background; the rail shows the pictogram alone.
    let inner = if class == "tile" {
        format!(
            r#"<span class="sq">{img}{out}</span><span class="txt" data-pg-on-bg><b>{l}</b><small>{h}</small></span>"#,
            l = esc(a.label),
            h = esc(a.hint)
        )
    } else {
        format!(
            r#"{img}<span class="txt"><b>{l}</b><small>{h}</small></span>"#,
            l = esc(a.label),
            h = esc(a.hint)
        )
    };
    match a.launch {
        Launch::External(u) => format!(
            r#"<a class="{class} ext" data-app="{id}" href="{u}" target="_blank" rel="noopener noreferrer" title="{l}: {h} (öffnet sich in Microsoft 365, eigenes Fenster)">{inner}</a>"#,
            id = a.id,
            u = esc(u),
            l = esc(a.label),
            h = esc(a.hint)
        ),
        Launch::Own(u) => format!(
            r#"<a class="{class} ext" data-app="{id}" href="{u}" target="_blank" rel="noopener noreferrer" title="{l}: {h} (eigenes Fenster)">{inner}</a>"#,
            id = a.id,
            u = esc(u),
            l = esc(a.label),
            h = esc(a.hint)
        ),
        // Our own content: a link to its page, opened natively in a window by the shared
        // container script (a2ui-theme `containers/containers.js`).
        Launch::Native(p) => format!(
            r#"<a class="{class} int" data-app="{id}" href="{p}" data-a2-open="window" data-a2-id="{id}" data-a2-title="{l}" title="{l}: {h}">{inner}</a>"#,
            id = a.id,
            p = esc(p),
            l = esc(a.label),
            h = esc(a.hint)
        ),
        // Another origin (the portal), or a page that is still a document of its own:
        // embedded, the one case a window holds an iframe.
        Launch::Internal(p) | Launch::Portal(p) => format!(
            r#"<button type="button" class="{class} int" data-app="{id}" data-a2-open="embed" data-a2-src="{p}" data-a2-id="{id}" data-a2-title="{l}" title="{l}: {h}">{inner}</button>"#,
            id = a.id,
            p = esc(p),
            l = esc(a.label),
            h = esc(a.hint)
        ),
    }
}

/// The desktop page for a role.
pub(crate) fn page(role: Role) -> String {
    let apps = projected(role);
    let tiles: String = apps.iter().map(|a| app_tag(a, "tile")).collect();
    let rail: String = apps.iter().map(|a| app_tag(a, "rail-app")).collect();
    PAGE.replace("{pwa_head}", crate::PWA_HEAD)
        .replace("{role}", role.key())
        .replace("{tiles}", &tiles)
        .replace("{rail}", &rail)
}

const PAGE: &str = r##"<!doctype html><html lang="de"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Morpheus Desktop</title>{pwa_head}
<link rel="stylesheet" href="/static/physical-glass.css"><script src="/static/physical-glass.js" data-map="/lab/optics/surface/map" data-surfaces=":not(*)" defer></script>
<link rel="stylesheet" href="/static/a2ui/containers/containers.css"><script src="/static/a2ui/vendor/htmx-2.0.4.min.js" defer></script><script src="/static/a2ui/containers/containers.js" defer></script>
<style>
*{box-sizing:border-box}
html,body{margin:0;height:100%}
body{font:14px/1.4 ui-sans-serif,system-ui,"Segoe UI",sans-serif;color:#1b2430;background:#e8ecf2;display:grid;grid-template-rows:44px 1fr 40px;grid-template-columns:64px 1fr;overflow:hidden}
.top{grid-column:1/3;display:flex;align-items:center;gap:14px;padding:0 14px;background:#1f2a3a;color:#e9eef6;min-width:0;overflow:hidden;white-space:nowrap}
.top b{font-size:15px;letter-spacing:.02em}
.top .role{opacity:.7;font-size:12px}
.top .sp{flex:1}
.top button{font:inherit;color:inherit;background:rgba(255,255,255,.12);border:0;border-radius:6px;padding:5px 10px;cursor:pointer}
.rail{background:#f6f8fb;border-right:1px solid #d6dce5;display:flex;flex-direction:column;align-items:center;gap:6px;padding:8px 0;overflow:auto}
.rail-app{position:relative;display:grid;place-items:center;width:48px;height:48px;border-radius:10px;border:0;background:transparent;text-decoration:none;color:inherit;cursor:pointer}
.rail-app:hover,.rail-app:focus-visible{background:#e2e8f1}
.rail-app .txt,.rail-app .out{position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0 0 0 0)}
.ico{flex-shrink:0;display:block;width:32px;height:32px;object-fit:contain}
/* Placed explicitly: on a phone the rail is hidden and auto-placement would put the
   desk into the rail's 0px column. The desk itself never scrolls, so windows (absolute
   children of the desk) stay where they open; the launcher scrolls inside .desk-in. */
.desk{grid-column:2;position:relative;overflow:hidden}
.desk-in{position:absolute;inset:0;overflow:auto;padding:22px}
.desk h1{margin:0 0 4px;font-size:20px}
.desk p.lead{margin:0 0 18px;color:#4c5869;max-width:720px}
/* The launcher: an app grid. Each app is a squircle (the glass surface) holding its
   pictogram, the label below it on the background, the description as tooltip. */
.grid{display:grid;grid-template-columns:repeat(auto-fill,112px);gap:26px 30px;max-width:1100px}
.tile{position:relative;display:flex;flex-direction:column;align-items:center;gap:9px;width:112px;padding:0;border:0;background:none;text-decoration:none;color:inherit;font:inherit;text-align:center;cursor:pointer}
.tile .sq{position:relative;display:block;width:112px;height:112px;border-radius:26px;transition:transform .12s ease,filter .12s ease;filter:drop-shadow(0 8px 14px rgba(31,42,58,.2))}
.tile .ico{display:block;width:112px;height:112px}
.tile:hover .sq{transform:translateY(-2px);filter:drop-shadow(0 12px 20px rgba(31,42,58,.28))}
.tile:focus-visible .sq{outline:2px solid #2f6fd6;outline-offset:3px}
.tile:focus-visible{outline:none}
.tile .txt{display:block;font-size:14px;line-height:1.25}
.tile .txt b{font-weight:500}
.tile small{position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0 0 0 0)}
.tile .out{position:absolute;top:-6px;right:-6px;display:grid;place-items:center;width:22px;height:22px;border-radius:50%;background:#fff;color:#3b4a60;font-size:12px;box-shadow:0 2px 6px rgba(31,42,58,.25)}
.brandmark{width:26px;height:26px}
.legend{margin-top:16px;color:#5b6677;font-size:12px}
.task{grid-column:1/3;display:flex;align-items:center;gap:6px;padding:0 10px;background:#1f2a3a;color:#e9eef6;overflow-x:auto}
.task button{font:inherit;font-size:12px;color:inherit;background:rgba(255,255,255,.08);border:0;border-radius:6px;padding:5px 10px;cursor:pointer;white-space:nowrap}
.task button.on{background:rgba(255,255,255,.24)}
.task .sp{flex:1}
.a2-window-bar{background:#eef2f7}
.task .clock{font-variant-numeric:tabular-nums;opacity:.85}
@media (max-width:640px){body{grid-template-columns:0 1fr}.rail{display:none}.top{gap:8px;padding:0 10px}.top .role{display:none}.top select{min-width:0;max-width:34vw}.desk-in{padding:16px}}
/* Physikalisches Glas is the shared a2ui-theme material (physical-glass.css / .js): the
   ray-traced surface of a2ui_paint::optics::surface as an SVG backdrop filter over the
   engine's maps. The launcher icons carry their own glass, so on the desktop the
   material selects no surface (data-surfaces=":not(*)") and only sets the background. */
:root{--fg:#1b2430;--bg:#e8ecf2;--card-bg:#fff;--border:#d6dce5}
</style>
<body data-role="{role}">
<header class="top"><img class="brandmark" src="/static/launcher/workspace.png" alt=""><b>Morpheus Desktop</b><span class="role">Rolle: {role} (Fixture)</span><span class="sp"></span><label style="font-size:12px"><input type="checkbox" id="glass"> Physikalisches Glas</label><select data-pg-bg-choice aria-label="Hintergrund" style="font:inherit;font-size:12px;border-radius:6px;border:0;padding:3px 6px"></select><button type="button" id="install" hidden>Installieren</button></header>
<nav class="rail" aria-label="Apps">{rail}</nav>
<main class="desk" id="desk" data-a2-desk><div class="desk-in">
<h1 data-pg-on-bg>Arbeitsplatz</h1>
<p class="lead" data-pg-on-bg>Microsoft-365-Apps öffnen sich als echte Web-Apps von Microsoft (↗), in einem eigenen Fenster oder der installierten App. Eigene Oberflächen öffnen sich hier als Fenster.</p>
<div class="grid">{tiles}</div>
<p class="legend" data-pg-on-bg>↗ = eigenes Fenster, bei Microsoft 365 mit eigener Anmeldung. Ohne ↗ = Fenster auf diesem Desktop.</p>
</div></main>
<footer class="task" id="task" data-a2-task><span class="sp"></span><span class="clock" id="clock"></span></footer>
<script>
(function () {
  /* Windows are the shared container script's (a2ui-theme containers/containers.js).
     This page only counts launches; capture phase, so it runs before the opener does. */
  function record(id) {
    try { navigator.sendBeacon('/desktop/launch?app=' + encodeURIComponent(id)); } catch (e) {}
  }
  document.addEventListener('click', function (e) {
    var a = e.target.closest && e.target.closest('[data-app]');
    if (a) record(a.dataset.app);
  }, true);
  var clock = document.getElementById('clock');
  function tick() { clock.textContent = new Date().toLocaleTimeString('de-DE', { hour: '2-digit', minute: '2-digit' }); }
  tick(); setInterval(tick, 15000);
  // Physikalisches Glas: the shared material script does the work; this only switches it.
  var gbox = document.getElementById('glass');
  function setGlass(on, remember) {
    gbox.checked = on;
    if (on) document.documentElement.setAttribute('data-material', 'physical-glass');
    else document.documentElement.removeAttribute('data-material');
    if (remember) { try { localStorage.setItem('morpheus.glass', on ? '1' : '0'); } catch (e) {} }
  }
  // Physikalisches Glas is the default where the engine's own renderer runs here: the
  // a2ui-optics-gl WebAssembly module loads (WASM) or its SurfaceRenderer gets a WebGL2
  // context (WebGL). Either one switches the glass on. An explicit choice (?glass=, or the
  // checkbox, remembered) always wins, and the probe is skipped then.
  function probeEngine() {
    var wasm = false;
    return import('/lab/optics/gl/a2ui_optics_gl.js')
      .then(function (mod) {
        return mod.default({ module_or_path: '/lab/optics/gl/a2ui_optics_gl_bg.wasm' }).then(function () {
          wasm = true;
          try { var r = new mod.SurfaceRenderer(document.createElement('canvas')); r.free(); return { wasm: true, webgl: true }; }
          catch (e) { return { wasm: true, webgl: false }; }
        });
      })
      .catch(function () { return { wasm: wasm, webgl: false }; });
  }
  var gq = new URLSearchParams(location.search).get('glass'), gs = null;
  try { gs = localStorage.getItem('morpheus.glass'); } catch (e) {}
  if (gq) setGlass(gq === '1', false);
  else if (gs !== null) setGlass(gs === '1', false);
  else {
    setGlass(false, false);
    probeEngine().then(function (cap) {
      document.documentElement.setAttribute('data-engine', (cap.wasm ? 'wasm' : 'no-wasm') + ' ' + (cap.webgl ? 'webgl' : 'no-webgl'));
      if ((cap.wasm || cap.webgl) && !gbox.dataset.touched) setGlass(true, false);
    });
  }
  gbox.addEventListener('change', function () { gbox.dataset.touched = '1'; setGlass(gbox.checked, true); });
  var deferred = null, ib = document.getElementById('install');
  addEventListener('beforeinstallprompt', function (e) { e.preventDefault(); deferred = e; ib.hidden = false; });
  ib.onclick = function () { if (deferred) { deferred.prompt(); deferred = null; ib.hidden = true; } };
})();
</script>
</html>"##;

fn launches() -> &'static Mutex<BTreeMap<&'static str, u64>> {
    static L: OnceLock<Mutex<BTreeMap<&'static str, u64>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(BTreeMap::new()))
}

async fn desktop(RawQuery(raw): RawQuery) -> impl IntoResponse {
    Html(page(Role::parse(raw.as_deref().unwrap_or(""))))
}

/// Count one launch of a known app. Unknown ids are refused and nothing else is kept.
async fn launch(RawQuery(raw): RawQuery) -> impl IntoResponse {
    let raw = raw.unwrap_or_default();
    let id = raw
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == "app")
        .map(|(_, v)| v)
        .unwrap_or("");
    match registry().find(|a| a.id == id) {
        Some(a) => {
            if let Ok(mut m) = launches().lock() {
                *m.entry(a.id).or_insert(0) += 1;
            }
            StatusCode::NO_CONTENT
        }
        None => StatusCode::NOT_FOUND,
    }
}

/// The launch counts per app id, as plain text.
async fn launch_counts() -> impl IntoResponse {
    let body = launches()
        .lock()
        .map(|m| {
            m.iter()
                .map(|(k, v)| format!("{k} {v}\n"))
                .collect::<String>()
        })
        .unwrap_or_default();
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        body,
    )
}

/// A file of the shared theme crate, served with its media type.
async fn theme_asset(path: &'static str) -> impl IntoResponse {
    match a2ui_theme::asset(path) {
        Some(a) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, a.media_type)],
            a.bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The desktop routes. `/` opens the desktop; the paint demo moves to `/paint`.
pub(crate) fn routes(app: Router) -> Router {
    app.route("/", get(|| async { Redirect::temporary("/desktop") }))
        .route("/desktop", get(desktop))
        .route("/desktop/launch", post(launch))
        .route("/desktop/launches", get(launch_counts))
        .route(
            "/static/physical-glass.css",
            get(|| theme_asset("physical-glass/physical-glass.css")),
        )
        .route(
            "/static/physical-glass.js",
            get(|| theme_asset("physical-glass/physical-glass.js")),
        )
        .route("/static/physical-glass/wallpapers/{file}", get(wallpaper))
        .route("/static/launcher/{*path}", get(launcher_icon))
}

/// A launcher pictogram: exact match against [`ICONS`], nothing else.
async fn launcher_icon(
    axum::extract::Path(path): axum::extract::Path<String>,
) -> axum::response::Response {
    match ICONS.iter().find(|(p, _)| *p == path) {
        Some((_, bytes)) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "public, max-age=86400"),
            ],
            *bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// A wallpaper of the shared material. Only `.webp` files the theme crate holds are served;
/// the lookup is an exact match, so no request reaches the filesystem.
async fn wallpaper(
    axum::extract::Path(file): axum::extract::Path<String>,
) -> axum::response::Response {
    let asset = file
        .ends_with(".webp")
        .then(|| a2ui_theme::asset(&format!("physical-glass/wallpapers/{file}")))
        .flatten();
    match asset {
        Some(a) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, a.media_type),
                (header::CACHE_CONTROL, "public, max-age=86400"),
            ],
            a.bytes,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(role: Role) -> Vec<&'static str> {
        projected(role).iter().map(|a| a.id).collect()
    }

    #[test]
    fn every_registry_target_is_valid() {
        for a in APPS {
            if let Launch::External(u) = a.launch {
                assert!(allowed_external(u), "{} -> {u}", a.id);
            }
        }
        assert_eq!(projected(Role::Staff).len(), APPS.len());
    }

    /// The ADUC view opens as an internal window on our own portal; a portal launch passes
    /// only for the portal host, and staff only.
    #[test]
    fn the_word_documents_open_as_a_portal_window_for_staff_only() {
        let word = APPS
            .iter()
            .find(|a| a.id == "word-docs")
            .expect("word-docs");
        assert!(matches!(word.launch, Launch::Portal(u) if allowed_portal(u)));
        assert!(ids(Role::Staff).contains(&"word-docs"));
        assert!(!ids(Role::Guest).contains(&"word-docs"));
        let p = page(Role::Staff);
        assert!(p.contains(r#"class="tile int" data-app="word-docs" data-a2-open="embed" data-a2-src="https://portal.msgraph.de/view/word""#));
        assert!(ICONS.iter().any(|(name, _)| *name == word.icon));
    }

    /// On a phone the rail is hidden. The desk must still sit in the content column
    /// (auto-placement would put it into the rail's 0px column), and only the
    /// launcher inside it scrolls, so a window opened in the desk stays in view.
    #[test]
    fn the_desk_keeps_its_column_and_windows_stay_in_view_on_a_phone() {
        let p = page(Role::Staff);
        assert!(p.contains(
            "@media (max-width:640px){body{grid-template-columns:0 1fr}.rail{display:none}"
        ));
        assert!(p.contains(".desk{grid-column:2;position:relative;overflow:hidden}"));
        assert!(p.contains(".desk-in{position:absolute;inset:0;overflow:auto;"));
        // Windows open in the [data-a2-desk] element; the scrolling launcher is a child.
        assert!(p.contains(r#"<main class="desk" id="desk" data-a2-desk><div class="desk-in">"#));
        assert!(p.contains("</div></main>"));
    }

    /// The chess studio opens as an internal window on its own service, for every role.
    #[test]
    fn the_chess_studio_opens_as_a_portal_window() {
        let chess = APPS.iter().find(|a| a.id == "chess").expect("chess");
        assert!(matches!(chess.launch, Launch::Portal(u) if allowed_portal(u)));
        assert!(ids(Role::Staff).contains(&"chess"));
        assert!(ids(Role::Guest).contains(&"chess"));
        assert!(page(Role::Guest).contains(r#"class="tile int" data-app="chess" data-a2-open="embed" data-a2-src="https://chess-production-9c25f26e.up.railway.app/""#));
        assert!(ICONS.iter().any(|(name, _)| *name == chess.icon));
        assert!(!allowed_portal(
            "https://chess-production-9c25f26e.up.railway.app.evil.example/"
        ));
    }

    #[test]
    fn the_aduc_view_opens_as_a_portal_window() {
        let aduc = APPS.iter().find(|a| a.id == "aduc").expect("aduc");
        assert!(matches!(aduc.launch, Launch::Portal(u) if allowed_portal(u)));
        assert!(ids(Role::Staff).contains(&"aduc"));
        assert!(!ids(Role::Guest).contains(&"aduc"));
        let p = page(Role::Staff);
        assert!(p.contains(r#"class="tile int" data-app="aduc" data-a2-open="embed" data-a2-src="https://portal.msgraph.de/view/directory/rollen-vorschau?design=classic&amp;user=u1&amp;v=3""#));
        for bad in [
            "http://portal.msgraph.de/view",
            "https://portal.msgraph.de.evil.example/",
            "https://user@portal.msgraph.de/",
            "https://portal.msgraph.de:8443/",
            "https://outlook.office.com/",
            "/view",
        ] {
            assert!(!allowed_portal(bad), "{bad}");
        }
    }

    /// The portal's workbooks open as portal windows (their preview), staff only.
    #[test]
    fn the_workbooks_open_as_portal_windows() {
        for (id, path) in [
            ("xlsx-kunden", "/view/xlsx/kunden"),
            ("xlsx-ansprechpartner", "/view/xlsx/ansprechpartner"),
        ] {
            let app = APPS.iter().find(|a| a.id == id).expect(id);
            assert!(
                matches!(app.launch, Launch::Portal(u) if allowed_portal(u) && u.ends_with(path)),
                "{id}"
            );
            assert!(ids(Role::Staff).contains(&id));
            assert!(!ids(Role::Guest).contains(&id), "{id} is not for guests");
            assert!(page(Role::Staff).contains(&format!(
                r#"class="tile int" data-app="{id}" data-a2-open="embed" data-a2-src="https://portal.msgraph.de{path}""#
            )));
        }
    }

    /// The apps of an installation are links to a window of their own. One that is wrong is
    /// left out and takes no other with it.
    #[test]
    fn an_installation_has_apps_of_its_own() {
        let apps = extra_apps(
            "one|One & all|talk.png|Talks|https://one.example/?view=a;two|Two|game.png||https://two.example/\n\n",
        );
        assert_eq!(
            apps.iter().map(|a| a.id).collect::<Vec<_>>(),
            ["one", "two"]
        );
        let tag = app_tag(&apps[0], "tile");
        assert!(tag.contains(r#"href="https://one.example/?view=a" target="_blank" rel="noopener noreferrer" title="One &amp; all: Talks (eigenes Fenster)""#));
        assert!(!tag.contains("data-a2-open") && !tag.contains("Microsoft"));
        for bad in [
            "",
            "one|One|talk.png|Talks",
            "chess|Taken|talk.png|Talks|https://one.example/",
            "o\"e|One|talk.png|Talks|https://one.example/",
            "one|One|nope.png|Talks|https://one.example/",
            "one|One|talk.png|Talks|http://one.example/",
            "one|One|talk.png|Talks|javascript:alert(1)",
            "one|One|talk.png|Talks|https://user@one.example/",
            "one|One|talk.png|Talks|https://one.example:8443/",
            "one|One|talk.png|Talks|https://one.example/#key=x",
        ] {
            assert!(extra_apps(bad).is_empty(), "{bad}");
            let text = format!("{bad};two|Two|game.png|Plays|https://two.example/");
            assert_eq!(extra_apps(text.leak()).len(), 1, "{bad}");
        }
    }

    #[test]
    fn unsafe_targets_are_refused() {
        for bad in [
            "http://outlook.office.com/mail/",
            "javascript:alert(1)",
            "https://evil.example/",
            "https://outlook.office.com.evil.example/",
            "https://user@outlook.office.com/",
            "https://outlook.office.com:8443/",
            "//outlook.office.com/",
            "",
        ] {
            assert!(!allowed_external(bad), "{bad}");
        }
        assert!(allowed_external("https://teams.microsoft.com/"));
    }

    /// The desktop has no window manager of its own: windows are the shared container
    /// script's, and the page creates no frame. CAN FIRE: bringing back the inline
    /// window code (`createElement('iframe')`, `contentDocument`) fails here.
    #[test]
    fn windows_come_from_the_shared_container_script() {
        let p = page(Role::Staff);
        assert!(p.contains(r#"<script src="/static/a2ui/containers/containers.js" defer>"#));
        assert!(p.contains(r#"<script src="/static/a2ui/vendor/htmx-2.0.4.min.js" defer>"#));
        assert!(p.contains(r#"id="desk" data-a2-desk"#));
        for gone in [
            "createElement('iframe')",
            "contentDocument",
            "window.parent",
            "function open(",
        ] {
            assert!(!p.contains(gone), "{gone}");
        }
    }

    /// A denied app is absent from the page, not hidden.
    #[test]
    fn a_role_sees_exactly_its_apps() {
        assert_eq!(
            ids(Role::Guest),
            ["outlook", "teams", "paint", "surface", "chess"]
        );
        let guest = page(Role::Guest);
        for denied in ["word", "excel", "onedrive", "sharepoint", "hub", "lab"] {
            assert!(
                !guest.contains(&format!("data-app=\"{denied}\"")),
                "{denied}"
            );
        }
        assert!(!guest.contains("office.com/launch"));
        let staff = page(Role::Staff);
        for a in APPS {
            assert!(
                staff.contains(&format!("data-app=\"{}\"", a.id)),
                "{}",
                a.id
            );
        }
    }

    #[test]
    fn the_role_fixture_defaults_to_staff() {
        assert_eq!(Role::parse(""), Role::Staff);
        assert_eq!(Role::parse("role=guest"), Role::Guest);
        assert_eq!(Role::parse("x=1&role=nonsense"), Role::Staff);
    }

    /// Physikalisches Glas takes its maps from the optics engine and computes no optics
    /// of its own.
    #[test]
    fn the_glass_material_renders_the_engine() {
        let p = page(Role::Staff);
        assert!(
            p.contains(r#"src="/static/physical-glass.js" data-map="/lab/optics/surface/map""#)
        );
        assert!(p.contains(r#"href="/static/physical-glass.css""#));
        for forbidden in ["Math.sqrt", "Math.hypot", "createImageData", "putImageData"] {
            assert!(!p.contains(forbidden), "{forbidden}");
        }
    }

    /// Physikalisches Glas is the default where the engine's own renderer runs: the probe
    /// loads the a2ui-optics-gl WASM module and builds its SurfaceRenderer (WebGL2); either
    /// success switches the glass on. An explicit choice wins and skips the probe.
    #[test]
    fn glass_defaults_on_when_the_engine_runs_here() {
        let p = page(Role::Staff);
        assert!(p.contains("import('/lab/optics/gl/a2ui_optics_gl.js')"));
        assert!(p.contains("module_or_path: '/lab/optics/gl/a2ui_optics_gl_bg.wasm'"));
        assert!(p.contains("new mod.SurfaceRenderer("));
        assert!(p.contains(
            "if ((cap.wasm || cap.webgl) && !gbox.dataset.touched) setGlass(true, false);"
        ));
        // explicit choice first, the probe only when there is none
        let explicit = p
            .find("if (gq) setGlass(gq === '1', false);")
            .expect("query wins");
        let saved = p
            .find("else if (gs !== null) setGlass(gs === '1', false);")
            .expect("saved wins");
        let probe = p.find("probeEngine().then(").expect("probe");
        assert!(explicit < saved && saved < probe);
        // a detected default is never written back as if the viewer had chosen it
        assert!(p.contains("setGlass(gbox.checked, true)"));
        assert_eq!(p.matches("setGlass(true, true)").count(), 0);
    }

    #[tokio::test]
    async fn the_wallpapers_are_served_and_nothing_else() {
        use axum::response::IntoResponse;
        for f in [
            "aurora.webp",
            "night.webp",
            "morning.webp",
            "rose.webp",
            "lagoon.webp",
        ] {
            let r = wallpaper(axum::extract::Path(f.to_string()))
                .await
                .into_response();
            assert_eq!(r.status(), StatusCode::OK, "{f}");
            assert_eq!(r.headers()[header::CONTENT_TYPE], "image/webp");
        }
        for f in [
            "README.md",
            "../physical-glass.css",
            "nope.webp",
            "aurora.webp/..",
        ] {
            let r = wallpaper(axum::extract::Path(f.to_string()))
                .await
                .into_response();
            assert_eq!(r.status(), StatusCode::NOT_FOUND, "{f}");
        }
        assert!(page(Role::Staff).contains("data-pg-bg-choice"));
    }

    /// Every app has a pictogram that is served, and only the pictograms are served.
    #[tokio::test]
    async fn every_app_has_a_served_pictogram() {
        use axum::response::IntoResponse;
        for a in APPS {
            let r = launcher_icon(axum::extract::Path(a.icon.to_string()))
                .await
                .into_response();
            assert_eq!(r.status(), StatusCode::OK, "{}", a.id);
            assert!(page(Role::Staff).contains(&format!("src=\"/static/launcher/{}\"", a.icon)));
        }
        for (path, bytes) in ICONS {
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{path}");
            assert_eq!(bytes[25], 6, "{path}: RGBA");
        }
        for bad in ["README.md", "../desktop.rs", "m365", "nope.png"] {
            let r = launcher_icon(axum::extract::Path(bad.to_string()))
                .await
                .into_response();
            assert_eq!(r.status(), StatusCode::NOT_FOUND, "{bad}");
        }
    }

    /// External apps are plain links opened in the click; our own content opens natively
    /// in a window, other origins and self-contained pages in an embedded one.
    #[test]
    fn external_apps_are_links_and_internal_apps_are_windows() {
        let p = page(Role::Staff);
        assert!(p.contains(
            r#"href="https://outlook.office.com/mail/" target="_blank" rel="noopener noreferrer""#
        ));
        assert!(p.contains(r#"data-a2-open="embed" data-a2-src="/paint""#));
        assert!(p.contains(
            r#"class="tile int" data-app="surface" href="/surface" data-a2-open="window""#
        ));
        assert!(!p.contains("window.open"));
        assert!(
            !p.contains("<iframe src=\"https"),
            "no Microsoft page is framed"
        );
    }
}
