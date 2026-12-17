use crate::ab::AbState;
use crate::download::Phase;
use crate::exporting::source_facts;
use crate::exporting::ExportStatus;
use crate::review;
use crate::state::{self, key_of, ScanState};
use desktop_kit::ui::{use_theme, Banners, Header, ProButton, ProWindow, SettingsWindow, Toolbar};
use dioxus::html::input_data::MouseButton;
use dioxus::prelude::*;
use std::fmt::Write;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use trackcut_audio::{Bitrate, Scan};
use trackcut_core::edit::SplitState;
use trackcut_core::export::{plan, Denoise, Normalize, Profile, VideoProfile};
use trackcut_core::license::StatusExt;
use trackcut_core::loudness::Loudness;
use trackcut_core::time::{fmt_precise, fmt_short};
use trackcut_core::tracklist;
use trackcut_core::Status;
mod background;
mod dialogs;
mod keys;
use dialogs::*;
mod waveform;
use waveform::*;
mod export;
use export::*;
mod sidebar;
use sidebar::*;

const CSS: &str = include_str!("../assets/style.css");
/// The native title bar, as in every mayorana app: name, version and licence,
/// then the selected recording after a dash.
pub fn window_title(licence: &desktop_kit::licence::Status, recording: Option<&str>) -> String {
    let mut title = format!("TrackCut {}{}", env!("CARGO_PKG_VERSION"), licence.title_badge());
    if let Some(name) = recording {
        title.push_str(" \u{2014} ");
        title.push_str(name);
    }
    title
}
/// Waveform resolution; the SVG is stretched to the element width.
const COLS: usize = 1600;
/// How close (in pixels) a click must be to grab a split marker.
const GRAB_PX: f64 = 6.0;

/// What the main area shows: the recording being cut, or the library and calendar every
/// Mayorana app shares.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Pane {
    Tracks,
    Library,
    Calendar,
}

impl Pane {
    const ALL: [Pane; 3] = [Pane::Tracks, Pane::Library, Pane::Calendar];

    fn label(self) -> &'static str {
        match self {
            Pane::Tracks => "Tracks",
            Pane::Library => "Library",
            Pane::Calendar => "Calendar",
        }
    }
}

#[component]
pub fn App() -> Element {
    let app = use_context_provider(state::App::new);
    let theme = use_theme();
    let mut settings_open = use_signal(|| false);
    // Shared with the file list, whose click goes back to the recording.
    let mut pane = use_context_provider(|| Signal::new(Pane::Tracks));
    // The library every Mayorana app shares, and a recording opened from it, here or from
    // PolishCast or PublishKit.
    let shared = desktop_kit::ui::use_library();
    let mut open_recording = move |target: String| {
        let path = std::path::PathBuf::from(target);
        if path.is_file() {
            app.open(&path);
            pane.set(Pane::Tracks);
            dioxus::desktop::window().set_focus();
        } else {
            let mut error = app.error;
            error.set(Some(format!("{} isn't there any more.", path.display())));
        }
    };
    background::use_background(app, open_recording);

    let sidebar_width = (app.sidebar_width)();
    let sidebar_drag = app.sidebar_drag;

    let onkeydown = move |e: KeyboardEvent| keys::on_key(app, pane, e);

    rsx! {
        style { {CSS} }
        Header {
            on_settings: move |_| settings_open.set(true),
            on_mcp: move |_| {
                let mut dialog = app.mcp_dialog;
                dialog.set(true);
            },
            pro: rsx! { ProButton { pro: app.pro(), hint: crate::pro::hint() } },
        }
        Toolbar {
            div { class: "kit-tabs",
                for p in Pane::ALL {
                    button {
                        class: if pane() == p { "kit-tab kit-on" } else { "kit-tab" },
                        onclick: move |_| pane.set(p),
                        "{p.label()}"
                    }
                }
            }
            span { class: "kit-spacer" }
            button {
                class: "kit-btn",
                title: "Open a recording: what the other apps made, or one from the disk (⌘O). A whole folder: ⌘⇧O",
                onclick: move |_| {
                    let mut picking = app.picking;
                    picking.set(true);
                },
                "Open…"
            }
            button {
                class: "kit-btn",
                title: "Download a YouTube video's audio and open it (⌘U)",
                disabled: app.download.read().is_some(),
                onclick: move |_| app.ask_url(),
                "URL…"
            }
        }
        if settings_open() {
            SettingsWindow { theme, on_close: move |_| settings_open.set(false) }
        }
        div {
            class: if sidebar_drag() { "app resizing" } else { "app" },
            style: "grid-template-columns: {sidebar_width}px 1fr",
            tabindex: "0",
            onkeydown,
            // Dragging the file list's edge: follow the mouse anywhere in the window.
            onmousemove: move |e| {
                if sidebar_drag() {
                    let held = e.held_buttons().contains(MouseButton::Primary);
                    app.set_sidebar_width(e.client_coordinates().x, !held);
                }
            },
            onmouseup: move |e| {
                if sidebar_drag() {
                    app.set_sidebar_width(e.client_coordinates().x, true);
                }
            },
            onmounted: move |e| {
                let mut root = app.root;
                root.set(Some(e.data()));
                app.focus_root();
            },
            Sidebar {}
            main { class: "main",
                match pane() {
                    Pane::Tracks => rsx! { Editor {} },
                    Pane::Library => rsx! {
                        div { class: "shared-pane",
                            desktop_kit::ui::LibraryView { here: "trackcut", items: shared, on_open: open_recording }
                        }
                    },
                    Pane::Calendar => rsx! {
                        div { class: "shared-pane",
                            desktop_kit::ui::PipelineCalendar { here: "trackcut", items: shared, on_open: open_recording }
                        }
                    },
                }
            }
            UrlDialog {}
            DeleteDialog {}
            ProWindow {
                pro: app.pro(),
                pitch: crate::pro::pitch(),
                on_close: move |_| app.focus_root(),
            }
            crate::mcp_panel::McpDialog {}
            if (app.picking)() {
                desktop_kit::ui::FilePicker {
                    want: desktop_kit::library::pick::Want::new("trackcut", "Open a recording to split")
                        .roles(&[
                            desktop_kit::library::Role::Source,
                            desktop_kit::library::Role::Audio,
                            desktop_kit::library::Role::Video,
                        ])
                        .extensions(&["mp3", "wav", "m4a", "aac", "flac", "ogg", "mp4", "mov"]),
                    // Its folder opens with it selected: the other recordings beside it are a
                    // click away in the file list.
                    on_pick: move |files: Vec<std::path::PathBuf>| {
                        let mut picking = app.picking;
                        picking.set(false);
                        if let Some(file) = files.first() {
                            open_recording(file.display().to_string());
                        }
                        app.focus_root();
                    },
                    on_close: move |_| {
                        let mut picking = app.picking;
                        picking.set(false);
                        app.focus_root();
                    },
                }
            }
        }
        Banners { statistics: true }
    }
}

fn open_folder(app: state::App) {
    spawn(async move {
        if let Some(dir) = rfd::AsyncFileDialog::new().set_title("Open a folder of recordings").pick_folder().await {
            app.open(dir.path());
        }
        app.focus_root();
    });
}

/// What the empty editor shows: an invitation to bring in a recording, with the three steps
/// from a long recording to its tracks, and the actions that start them.
#[component]
fn Welcome() -> Element {
    let app = use_context::<state::App>();
    let has_files = !app.recordings.read().is_empty();
    let downloading = app.download.read().is_some();
    let (title, lead) = if has_files {
        ("Pick a recording to start cutting", "Choose one in the list on the left, or bring in another one.")
    } else {
        (
            "Turn a long recording into clean tracks",
            "A DJ set, a live show, a podcast, a YouTube mix: TrackCut finds the silences, \
             you name the tracks, and each one is exported as its own file.",
        )
    };
    rsx! {
        div { class: "welcome",
            h1 { "{title}" }
            p { class: "welcome-lead", "{lead}" }
            div { class: "welcome-actions",
                button {
                    class: "welcome-cta",
                    disabled: downloading,
                    title: "Paste a YouTube (or other video site) link and download its audio (⌘U)",
                    onclick: move |_| app.ask_url(),
                    span { class: "welcome-cta-icon", "⤓" }
                    span { class: "welcome-cta-text",
                        strong { "Paste a link" }
                        small { "YouTube, SoundCloud, Mixcloud… ⌘U" }
                    }
                }
                button {
                    class: "welcome-cta",
                    title: "Open an MP3, WAV or video file (⌘O)",
                    onclick: move |_| {
                        let mut picking = app.picking;
                        picking.set(true);
                    },
                    span { class: "welcome-cta-icon", "♪" }
                    span { class: "welcome-cta-text",
                        strong { "Open a file" }
                        small { "MP3, WAV, M4A, FLAC, MP4, MOV ⌘O" }
                    }
                }
                button {
                    class: "welcome-cta",
                    title: "Open a whole folder of recordings (⌘⇧O)",
                    onclick: move |_| open_folder(app),
                    span { class: "welcome-cta-icon", "▤" }
                    span { class: "welcome-cta-text",
                        strong { "Open a folder" }
                        small { "Every recording in it, listed on the left ⌘⇧O" }
                    }
                }
            }
            ol { class: "welcome-steps",
                li {
                    span { class: "welcome-step-n", "1" }
                    div {
                        strong { "Bring it in" }
                        p { "Paste a link to download it, or open a file from your disk." }
                    }
                }
                li {
                    span { class: "welcome-step-n", "2" }
                    div {
                        strong { "Check the splits" }
                        p { "Splits are suggested at the silences. Listen, move or drop them in seconds." }
                    }
                }
                li {
                    span { class: "welcome-step-n", "3" }
                    div {
                        strong { "Paste the tracklist, export" }
                        p { "Copy-paste the tracklist to name every track, then export one file per track." }
                    }
                }
            }
        }
    }
}

/// Identity-compared handle so waveform components only re-render when the scan changes.
#[derive(Clone)]
struct ScanRef(Arc<Scan>);

impl PartialEq for ScanRef {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[component]
fn Editor() -> Element {
    let app = use_context::<state::App>();
    let recordings = app.recordings.read();
    let Some(i) = (app.selected)() else {
        return rsx! {
            Welcome {}
            ErrorBanner {}
        };
    };
    let Some(rec) = recordings.get(i) else { return rsx! {} };
    let scans = app.scans.read();
    let body = match scans.get(&rec.path) {
        Some(ScanState::Ready(scan)) => {
            let scan = ScanRef(scan.clone());
            // A file is split as a video or as audio, never both: a video shows its picture and
            // a timeline without the waveform, and exports video clips.
            let video = trackcut_core::is_video(&rec.path).then(|| rec.path.clone());
            rsx! {
                Info { scan: scan.clone() }
                // A video shows its picture where a recording shows its overview waveform.
                if let Some(video) = video {
                    crate::video::VideoPreview {
                        key: "{video.display()}",
                        path: video,
                        rate: scan.0.info.sample_rate,
                    }
                } else {
                    Overview { scan: scan.clone() }
                }
                Detail { scan: scan.clone() }
                Transport { scan: scan.clone() }
                ReviewBar { scan: scan.clone() }
                ExportBar { scan: scan.clone() }
                TrackList { scan }
                PasteDialog {}
            }
        }
        Some(ScanState::Failed(e)) => rsx! { div { class: "empty bad", "Could not read this file: {e}" } },
        Some(ScanState::Scanning(p)) => rsx! {
            div { class: "empty",
                "Analysing… {(p * 100.0) as u32}%"
                div { class: "progress", div { style: "width: {p * 100.0}%" } }
            }
        },
        None => rsx! { div { class: "empty", "Waiting to analyse…" } },
    };

    rsx! {
        FileName { key: "{rec.name()}", path: rec.path.clone() }
        {body}
        ErrorBanner {}
        Keys {}
    }
}

/// Write a copy without the cut parts; it opens as a new entry and the original stays.
#[component]
fn ApplyCuts() -> Element {
    let app = use_context::<state::App>();
    // Subscribe to what `can_apply_cuts` peeks at.
    let _ = (app.cutlist.read(), app.scans.read(), app.selected.read());
    if let Some(a) = app.applying.read().as_ref() {
        let pct = (a.progress * 100.0) as u32;
        return rsx! {
            span { class: "applying dim", "Applying cuts… {pct}%" }
            div { class: "progress small", div { style: "width: {pct}%" } }
        };
    }
    let can = app.can_apply_cuts();
    rsx! {
        button {
            class: "primary",
            disabled: !can,
            title: if can {
                "Save a copy without the cut silence and left-out tracks, and open it. The original stays; ⌘Z right after removes the copy."
            } else {
                "Nothing is cut in this recording"
            },
            onclick: move |_| app.apply_cuts(),
            "✂ Apply cuts"
        }
    }
}

#[component]
fn ErrorBanner() -> Element {
    let app = use_context::<state::App>();
    let Some(err) = app.error.read().clone() else { return rsx! {} };
    rsx! {
        div {
            class: "error",
            onclick: move |_| {
                let mut e = app.error;
                e.set(None);
            },
            "{err}"
        }
    }
}

fn wave_path(cols: &[(f32, f32)]) -> String {
    let mut d = String::with_capacity(cols.len() * 24);
    for (i, &(_, hi)) in cols.iter().enumerate() {
        let _ = write!(d, "{}{i},{:.2}", if i == 0 { 'M' } else { 'L' }, 50.0 - hi * 49.0 - 0.3);
    }
    for (i, &(lo, _)) in cols.iter().enumerate().rev() {
        let _ = write!(d, "L{i},{:.2}", 50.0 - lo * 49.0 + 0.3);
    }
    d.push('Z');
    d
}

#[component]
fn Wave(scan: ScanRef, start: u64, end: u64) -> Element {
    let d = wave_path(&scan.0.peaks.columns(start, end, COLS));
    rsx! {
        svg {
            class: "wave",
            view_box: "0 0 {COLS} 100",
            preserve_aspect_ratio: "none",
            line { x1: "0", y1: "50", x2: "{COLS}", y2: "50", class: "axis" }
            path { d: "{d}" }
        }
    }
}

/// Only this component reads `pos`, so the 60 fps playhead updates touch nothing else.
#[component]
fn Playhead(start: u64, end: u64) -> Element {
    let app = use_context::<state::App>();
    let pos = (app.pos)();
    if end <= start || pos < start || pos > end {
        return rsx! {};
    }
    let pct = (pos - start) as f64 / (end - start) as f64 * 100.0;
    rsx! { div { class: "playhead", style: "left: {pct}%" } }
}

/// Tick spacing that gives at most ~10 labels across `span` seconds.
fn tick_step(span: f64) -> f64 {
    const STEPS: [f64; 13] = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0];
    STEPS.into_iter().find(|s| span / s <= 10.0).unwrap_or(1200.0)
}

/// The track X and T act on (a memo, so playback only re-renders when it changes).
fn use_focus_track() -> Memo<Option<usize>> {
    let app = use_context::<state::App>();
    use_memo(move || {
        let (pos, cur, closed) = ((app.pos)(), (app.cur_split)(), (app.closed_track)());
        let _ = app.selected.read();
        let cutlist = app.cutlist.read();
        app.selected_path()
            .and_then(|p| cutlist.recordings.get(&key_of(&p)).map(|e| review::track_in_focus(e, cur, closed, pos)))
    })
}

fn fmt_bytes(b: u64) -> String {
    match b {
        b if b >= 1_000_000_000 => format!("{:.1} GB", b as f64 / 1e9),
        b if b >= 1_000_000 => format!("{:.0} MB", b as f64 / 1e6),
        b => format!("{:.0} kB", b as f64 / 1e3),
    }
}

/// The compared window while A/B is on.
#[component]
fn AbBand(start: u64, end: u64) -> Element {
    let app = use_context::<state::App>();
    let (a, b, ready) = match (app.ab)() {
        AbState::Preparing { start, end, .. } => (start, end, false),
        AbState::Ready { start, end, .. } => (start, end, true),
        AbState::Off => return rsx! {},
    };
    if end <= start || b <= start || a >= end {
        return rsx! {};
    }
    let span = (end - start) as f64;
    let left = (a.max(start) - start) as f64 / span * 100.0;
    let width = (b.min(end) - a.max(start)) as f64 / span * 100.0;
    rsx! {
        div { class: if ready { "ab-window" } else { "ab-window preparing" }, style: "left: {left}%; width: {width}%" }
    }
}

/// Which side of the A/B is playing.
#[component]
fn AbStatus() -> Element {
    let app = use_context::<state::App>();
    match (app.ab)() {
        AbState::Off => rsx! {},
        AbState::Preparing { profile, .. } => rsx! {
            span { class: "ab-status", "Encoding a {profile.short()} preview…" }
        },
        AbState::Ready { profile, encoded, .. } => rsx! {
            span { class: "ab-status",
                span { class: if encoded { "ab-side" } else { "ab-side on" }, "A · Original" }
                span { class: if encoded { "ab-side on enc" } else { "ab-side" }, "B · {profile.short()}" }
                span { class: "dim", " A switch · Esc stop" }
            }
        },
    }
}

#[cfg(test)]
mod tests;
