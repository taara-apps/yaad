//! Taara's colours, typeface and icons. They come with Yaad: nothing has to
//! be installed, and other apps don't see them.

use gtk::prelude::*;
use gtk::{gdk, gio, glib};

const STYLE: &str = include_str!("../data/style.css");
const LIGHT: &str = include_str!("../data/light.css");
const DARK: &str = include_str!("../data/dark.css");

/// Shadows, which can't be named in GTK's CSS before 4.16.
const SHADOWS: [(&str, &str, &str); 3] = [
    (
        "@t_shadow_1",
        "0 1px 3px alpha(#182431, 0.06), 0 6px 18px alpha(#182431, 0.07)",
        "0 0 0 1px alpha(white, 0.09), 0 1px 3px alpha(black, 0.18), 0 6px 18px alpha(black, 0.21)",
    ),
    (
        "@t_shadow_2",
        "0 4px 12px alpha(#182431, 0.08), 0 16px 40px alpha(#182431, 0.10)",
        "0 0 0 1px alpha(white, 0.09), 0 4px 12px alpha(black, 0.24), 0 16px 40px alpha(black, 0.30)",
    ),
    (
        "@t_shadow_3",
        "0 8px 20px alpha(#182431, 0.10), 0 28px 64px alpha(#182431, 0.16)",
        "0 0 0 1px alpha(white, 0.09), 0 8px 20px alpha(black, 0.30), 0 28px 64px alpha(black, 0.48)",
    ),
];

const FONTS: [(&str, &[u8]); 2] = [
    ("lexend-latin.ttf", include_bytes!("../data/fonts/lexend-latin.ttf")),
    ("lexend-latin-ext.ttf", include_bytes!("../data/fonts/lexend-latin-ext.ttf")),
];

macro_rules! icons {
    ($($name:literal)*) => {
        [$((concat!($name, "-symbolic.svg"), include_str!(concat!("../data/icons/", $name, "-symbolic.svg")))),*]
    };
}
const ICONS: [(&str, &str); 63] = icons![
    "yaad-video" "yaad-play" "yaad-pause" "yaad-sound" "yaad-mute" "yaad-live"
    "edit-clear" "edit-find" "go-next" "go-previous" "object-select" "open-menu" "system-search"
    "window-close" "yaad-add" "yaad-album" "yaad-back" "yaad-camera" "yaad-check" "yaad-close"
    "yaad-colour" "yaad-copy" "yaad-down" "yaad-edit" "yaad-heart" "yaad-heart-full" "yaad-info" "yaad-library" "yaad-link" "yaad-minus"
    "yaad-next" "yaad-people" "yaad-photos" "yaad-place" "yaad-recent" "yaad-select" "yaad-sidebar"
    "yaad-size" "yaad-smart" "yaad-stack" "yaad-text" "yaad-thing" "yaad-time" "yaad-trash"
    "yaad-done" "yaad-general" "yaad-lock" "yaad-models" "yaad-online" "yaad-update" "yaad-web"
    "yaad-memories" "yaad-cake" "yaad-eraser" "yaad-crop" "yaad-left-turn" "yaad-right-turn" "yaad-flip" "yaad-arrow"
    "yaad-box" "yaad-cover" "yaad-share" "yaad-phone"
];
const APP_ICON: &str = include_str!("../../data/icons/hicolor/scalable/apps/io.github.taara_apps.Yaad.svg");
const THEME: &str = "[Icon Theme]\nName=YaadTaara\nInherits=Adwaita,hicolor\n\
    Directories=symbolic/actions,scalable/apps\n\n\
    [symbolic/actions]\nContext=Actions\nSize=16\nMinSize=8\nMaxSize=512\nType=Scalable\n\n\
    [scalable/apps]\nContext=Applications\nSize=128\nMinSize=8\nMaxSize=512\nType=Scalable\n";

/// Once, before the first window.
pub fn dress(display: &gdk::Display) {
    if let Err(e) = files(display) {
        // The system's font and icons do the job too.
        eprintln!("yaad: couldn't set up the font and icons: {e}");
    }
    let css = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    let paint = move |dark: bool| {
        let mut text = format!("{}\n{STYLE}", if dark { DARK } else { LIGHT });
        for (name, light, night) in SHADOWS {
            text = text.replace(name, if dark { night } else { light });
        }
        css.load_from_string(&text);
    };
    let manager = adw::StyleManager::default();
    paint(manager.is_dark());
    manager.connect_dark_notify(move |m| paint(m.is_dark()));
}

pub fn style(name: &str) {
    adw::StyleManager::default().set_color_scheme(match name {
        "light" => adw::ColorScheme::ForceLight,
        "dark" => adw::ColorScheme::ForceDark,
        _ => adw::ColorScheme::Default,
    });
}

/// Fonts and icon themes are read from folders, so they are written to
/// Yaad's cache.
fn files(display: &gdk::Display) -> std::io::Result<()> {
    let cache = glib::user_cache_dir().join("yaad");
    let put = |path: std::path::PathBuf, bytes: &[u8]| {
        if std::fs::read(&path).is_ok_and(|old| old == bytes) {
            return Ok(());
        }
        std::fs::create_dir_all(path.parent().expect("in a folder"))?;
        std::fs::write(path, bytes)
    };
    let theme = cache.join("icons/YaadTaara");
    put(theme.join("index.theme"), THEME.as_bytes())?;
    for (name, svg) in ICONS {
        put(theme.join("symbolic/actions").join(name), svg.as_bytes())?;
    }
    put(theme.join("scalable/apps/io.github.taara_apps.Yaad.svg"), APP_ICON.as_bytes())?;
    gtk::IconTheme::for_display(display).add_search_path(cache.join("icons"));
    gtk::Settings::for_display(display).set_gtk_icon_theme_name(Some("YaadTaara"));
    for (name, bytes) in FONTS {
        let path = cache.join("fonts").join(name);
        put(path.clone(), bytes)?;
        add_font(&path);
    }
    Ok(())
}

/// Tell fontconfig about a font, for this program only. (Pango can do this
/// itself from 1.56 on.)
fn add_font(path: &std::path::Path) {
    use std::ffi::{CString, c_char, c_int, c_void};
    #[link(name = "fontconfig")]
    unsafe extern "C" {
        fn FcConfigAppFontAddFile(config: *mut c_void, file: *const c_char) -> c_int;
    }
    if let Ok(file) = CString::new(path.as_os_str().as_encoded_bytes()) {
        // SAFETY: null means the current configuration, and `file` is a
        // C string that fontconfig copies.
        unsafe { FcConfigAppFontAddFile(std::ptr::null_mut(), file.as_ptr()) };
    }
}


/// Pixels for each point. Not always a whole number, as GTK's own
/// `scale_factor` is: many screens have 1.25 or 1.5.
pub fn scale(w: &impl IsA<gtk::Widget>) -> f64 {
    let surface = w.native().and_then(|n| n.surface());
    surface.map_or_else(|| f64::from(w.scale_factor()), |s| s.scale())
}

/// `20:31`, or `8:31 PM` if the system shows it like that.
pub fn clock(time: &str) -> String {
    let schema = gio::SettingsSchemaSource::default().and_then(|s| s.lookup("org.gnome.desktop.interface", true));
    let half = schema.is_some_and(|s| {
        s.has_key("clock-format") && gio::Settings::new("org.gnome.desktop.interface").string("clock-format") == "12h"
    });
    if half { half_day(time) } else { time.to_owned() }
}

fn half_day(time: &str) -> String {
    let Some((h, m)) = time.split_once(':').and_then(|(h, m)| Some((h.parse::<u32>().ok()?, m))) else { return time.to_owned() };
    format!("{}:{m} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" })
}
#[cfg(test)]
mod tests {
    #[test]
    fn every_icon_the_window_asks_for_is_there() {
        for source in [include_str!("ui.rs"), include_str!("viewer.rs"), include_str!("dialogs.rs"), include_str!("updates.rs"), include_str!("grid.rs"), include_str!("editor.rs")] {
            for part in source.split("\"yaad-").skip(1) {
                let name = part.split('"').next().unwrap_or_default();
                if let Some(name) = name.strip_suffix("-symbolic") {
                    let file = format!("yaad-{name}-symbolic.svg");
                    assert!(super::ICONS.iter().any(|i| i.0 == file), "{file}");
                }
            }
        }
    }
}
