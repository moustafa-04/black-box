//! The icon beside the clock. It follows the monitor whether the window is open or not.

use crate::{icon, window, App};
use blackbox_core::log;
use blackbox_core::text_ar::Tone;
use std::time::{Duration, Instant};
use tauri::image::Image;
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

/// A doubt has to last this many seconds before the icon shows it. Otherwise it would flash with
/// every few lost packets.
const DOUBT_LASTS: u32 = 3;

/// What the icon says.
#[derive(Debug, Clone, PartialEq)]
struct Face {
    tone: Tone,
    simulated: bool,
    sentence: String,
}

pub fn create(handle: &AppHandle) -> tauri::Result<()> {
    let waiting = Face {
        tone: Tone::Waiting,
        simulated: false,
        sentence: "جارٍ القياس".to_owned(),
    };
    let tray = TrayIconBuilder::with_id("main")
        .icon(picture(&waiting))
        .tooltip(tooltip(&waiting))
        .show_menu_on_left_click(false)
        .show_menu_on_right_click(false)
        .on_tray_icon_event(|tray, event| {
            let TrayIconEvent::Click {
                button,
                button_state: MouseButtonState::Up,
                ..
            } = event
            else {
                return;
            };
            match button {
                MouseButton::Left => window::show(tray.app_handle()),
                MouseButton::Right => open_menu(tray.app_handle()),
                MouseButton::Middle => {}
            }
        })
        .build(handle)?;
    let handle = handle.clone();
    std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || follow(&handle, &tray, waiting))?;
    Ok(())
}

/// Keeps the icon and the simulation up to date.
fn follow(handle: &AppHandle, tray: &TrayIcon, mut shown: Face) {
    let app = handle.state::<App>();
    let mut doubtful = 0;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        if let Some(simulation) = app.simulation() {
            simulation.tick(Instant::now());
        }
        let next = face(&app);
        doubtful = if next.tone == Tone::Doubt {
            doubtful + 1
        } else {
            0
        };
        let too_early = shown.tone == Tone::Good && (1..DOUBT_LASTS).contains(&doubtful);
        if next == shown || (too_early && next.simulated == shown.simulated) {
            continue;
        }
        if (next.tone, next.simulated) != (shown.tone, shown.simulated) {
            let _ = tray.set_icon(Some(picture(&next)));
        }
        let _ = tray.set_tooltip(Some(tooltip(&next)));
        shown = next;
    }
}

fn face(app: &App) -> Face {
    let (tone, sentence) = match app.shown().status() {
        Some(status) => (status.headline.tone, status.headline.title),
        None => (Tone::Waiting, "القياس لا يرد".to_owned()),
    };
    Face {
        tone,
        sentence,
        simulated: app.simulation().is_some(),
    }
}

fn picture(face: &Face) -> Image<'static> {
    #[cfg(windows)]
    let size = crate::system::small_icon_size();
    #[cfg(not(windows))]
    let size = 32;
    Image::new_owned(icon::draw(face.tone, face.simulated, size), size, size)
}

fn tooltip(face: &Face) -> String {
    let what = if face.simulated {
        "محاكاة"
    } else {
        "الصندوق الأسود"
    };
    format!("{what}: {}", face.sentence)
}

/// The menu is made anew each time, so it always shows how things are now.
#[cfg(windows)]
fn open_menu(handle: &AppHandle) {
    use crate::system::{self, Entry};
    use blackbox_core::schedule::Mode;

    let handle = handle.clone();
    std::thread::spawn(move || {
        let app = handle.state::<App>();
        let simulated = app.simulation().is_some();
        let match_mode = app
            .real
            .status()
            .is_some_and(|s| s.snapshot.mode == Mode::Match);
        let starts = system::starts_with_windows();
        let item = |text: &str| Entry {
            text: Some(text.to_owned()),
            ..Entry::default()
        };
        let mut entries = vec![
            Entry {
                disabled: true,
                ..item(&tooltip(&face(&app)))
            },
            Entry::default(),
            Entry {
                default: true,
                ..item("افتح الصندوق الأسود")
            },
            Entry {
                checked: match_mode,
                ..item("وضع المباراة")
            },
            Entry {
                checked: starts,
                ..item("التشغيل مع ويندوز")
            },
            Entry::default(),
            item("إنهاء البرنامج وإيقاف القياس"),
        ];
        if simulated {
            entries.push(item("إنهاء المحاكاة"));
            // Next to the sentence that it is about.
            entries[1..].rotate_right(1);
        }
        let Some(chosen) = system::choose(&entries) else {
            return;
        };
        match chosen + usize::from(!simulated) {
            1 => app.end_simulation(),
            3 => window::show(&handle),
            4 => app.real.set_mode(if match_mode {
                Mode::Normal
            } else {
                Mode::Match
            }),
            5 => {
                system::start_with_windows(!starts);
            }
            7 => handle.exit(0),
            other => log!("there is no entry {other} in the menu"),
        }
    });
}

#[cfg(not(windows))]
fn open_menu(_: &AppHandle) {
    log!("the menu exists only on Windows");
}
