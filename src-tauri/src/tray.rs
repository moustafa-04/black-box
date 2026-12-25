//! The icon beside the clock. It follows the monitor whether the window is open or not.

use crate::system::name;
use crate::{play, window, App};
use blackbox_core::runner::Status;
use blackbox_core::text::Tone;
use blackbox_core::{log, tr};
use blackbox_overlay::icon;
use std::time::{Duration, Instant};
use tauri::image::Image;
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

/// A doubt has to last this many seconds before the icon shows it. Otherwise it would flash with
/// every few lost packets.
const DOUBT_LASTS: u32 = 3;
/// After this many seconds the icon is shown again, even if nothing changed. The taskbar may have
/// started anew since, and refused the icon without a word.
const SHOW_AGAIN: u32 = 60;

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
        sentence: tr!("نقيس الآن", "Measuring now").to_owned(),
    };
    let tray = TrayIconBuilder::with_id("main")
        .icon(picture(&waiting))
        // Windows 11 keeps reading out the first thing that the icon said, before what it says now.
        .tooltip(name())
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

/// Keeps the icon, the simulation and the small window up to date.
fn follow(handle: &AppHandle, tray: &TrayIcon, mut shown: Face) {
    let app = handle.state::<App>();
    let mut doubtful = 0;
    // Seconds since the taskbar last took the icon.
    let mut unchanged = 0;
    // For how many seconds the taskbar has not taken the icon. It refuses icons while it is busy,
    // above all right after logon.
    let mut missing = Some(0);
    loop {
        std::thread::sleep(Duration::from_secs(1));
        if let Some(simulation) = app.simulation() {
            simulation.tick(Instant::now());
        }
        let status = app.shown().status();
        play::keep(handle, status.as_ref());
        let mut next = face(&app, status);
        doubtful = if next.tone == Tone::Doubt {
            doubtful + 1
        } else {
            0
        };
        let too_early = shown.tone == Tone::Good && (1..DOUBT_LASTS).contains(&doubtful);
        if too_early && next.simulated == shown.simulated {
            next = shown.clone();
        }
        unchanged += 1;
        let due = match missing {
            None => next != shown || unchanged >= SHOW_AGAIN,
            Some(seconds) => seconds < 10 || seconds % 30 == 0,
        };
        missing = missing.map(|seconds: u32| seconds.saturating_add(1));
        if !due {
            continue;
        }
        match show(tray, &next) {
            Ok(()) => {
                if missing.take().is_some_and(|seconds| seconds > 1) {
                    log!("the icon is beside the clock now");
                }
                shown = next;
                unchanged = 0;
            }
            Err(error) => {
                if matches!(missing, None | Some(1)) {
                    log!("the taskbar does not take the icon: {error}");
                }
                missing.get_or_insert(1);
                offer_again(tray);
            }
        }
    }
}

fn show(tray: &TrayIcon, face: &Face) -> tauri::Result<()> {
    tray.set_icon(Some(picture(face)))?;
    tray.set_tooltip(Some(tooltip(face)))
}

/// The library offers the icon only once, and says nothing when it is refused.
fn offer_again(tray: &TrayIcon) {
    #[cfg(windows)]
    let _ = tray.with_inner_tray_icon(|i| crate::system::offer_icon_again(i.window_handle()));
    #[cfg(not(windows))]
    let _ = tray;
}

fn face(app: &App, status: Option<Status>) -> Face {
    let (tone, sentence) = match status {
        Some(status) => (status.headline.tone, status.headline.title),
        None => (
            Tone::Waiting,
            tr!("القياس لا يرد", "The measurements do not answer").to_owned(),
        ),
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
        tr!("محاكاة", "Simulation")
    } else {
        name()
    };
    format!("{what}: {}", face.sentence)
}

/// The menu is made anew each time, so it always shows how things are now.
#[cfg(windows)]
fn open_menu(handle: &AppHandle) {
    use crate::play::When;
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
        let overlay = app.play.choices().when != When::Never;
        let starts = system::starts_with_windows();
        let item = |text: &str| Entry {
            text: Some(text.to_owned()),
            ..Entry::default()
        };
        let mut entries = vec![
            Entry {
                disabled: true,
                ..item(&tooltip(&face(&app, app.shown().status())))
            },
            Entry::default(),
            Entry {
                default: true,
                ..item(tr!("افتح الصندوق الأسود", "Open Black Box"))
            },
            Entry {
                checked: match_mode,
                ..item(tr!("وضع المباراة", "Match mode"))
            },
            Entry {
                checked: overlay,
                ..item(tr!(
                    "النافذة الصغيرة فوق اللعبة",
                    "Small window over the game"
                ))
            },
            Entry {
                checked: starts,
                ..item(tr!("التشغيل مع ويندوز", "Start with Windows"))
            },
            Entry::default(),
            item(tr!(
                "إنهاء البرنامج وإيقاف القياس",
                "Quit and stop measuring"
            )),
        ];
        if simulated {
            entries.push(item(tr!("إنهاء المحاكاة", "End the simulation")));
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
            5 => app.choose(|c| {
                c.when = if overlay { When::Never } else { When::Always };
            }),
            6 => {
                system::start_with_windows(!starts);
            }
            8 => handle.exit(0),
            other => log!("there is no entry {other} in the menu"),
        }
    });
}

#[cfg(not(windows))]
fn open_menu(_: &AppHandle) {
    log!("the menu exists only on Windows");
}
