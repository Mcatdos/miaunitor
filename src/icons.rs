use gtk4::gdk;
use gtk4::prelude::*;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Lightweight KDE + `.desktop` icon resolver for Miaunitor applications and processes.
/// Scanned once at startup (~40 KiB in RAM) with O(1) lookups per row.
pub struct IconResolver {
    by_key: HashMap<String, String>,
}

impl IconResolver {
    pub fn new() -> Self {
        apply_kde_icon_theme();
        let mut by_key = HashMap::with_capacity(512);

        let mut dirs: Vec<PathBuf> = vec![
            PathBuf::from("/usr/share/applications"),
            PathBuf::from("/usr/local/share/applications"),
            PathBuf::from("/var/lib/flatpak/exports/share/applications"),
        ];
        if let Some(home) = dirs::home_dir() {
            dirs.push(home.join(".local/share/applications"));
            dirs.push(home.join(".local/share/flatpak/exports/share/applications"));
        }

        for dir in dirs {
            scan_desktop_dir(&dir, &mut by_key);
        }

        Self { by_key }
    }

    /// Resolves the best KDE/freedesktop icon for an AppGroup (Applications tab).
    pub fn icon_for_app(
        &self,
        display_name: &str,
        cgroup_path: &str,
        sample_proc: Option<(&str, &str)>,
    ) -> String {
        // 1. Direct match on display_name (e.g. "Brave", "Discord", "Miaunitor", "MiauShell")
        if let Some(ic) = self.lookup_variants(display_name) {
            return ic;
        }
        // 2. Match from cgroup unit name (e.g. app-brave\x2dbrowser@123.service -> brave-browser)
        if let Some(unit) = cgroup_path.rsplit('/').next() {
            let clean = clean_cgroup_unit(unit);
            if let Some(ic) = self.lookup_variants(&clean) {
                return ic;
            }
        }
        // 3. Match from representative process name / cmdline
        if let Some((pname, pcmd)) = sample_proc {
            let ic = self.icon_for_process(pname, pcmd, display_name);
            if ic != "application-x-executable" {
                return ic;
            }
        }
        if let Some(ic) = fallback_system_icon(display_name, cgroup_path) {
            return ic.to_string();
        }
        "application-x-executable".to_string()
    }

    /// Resolves the best KDE/freedesktop icon for an individual Linux process.
    pub fn icon_for_process(&self, proc_name: &str, cmdline: &str, cgroup_app: &str) -> String {
        // 1. Try process name directly (e.g. "brave", "discord", "dolphin", "miaunitor")
        if let Some(ic) = self.lookup_variants(proc_name) {
            return ic;
        }
        // 2. Try executable basename from cmdline (handles scripts, Electron apps, /opt/brave-bin/brave)
        if let Some(first_arg) = cmdline.split_whitespace().next() {
            let bin = first_arg.rsplit('/').next().unwrap_or(first_arg);
            if let Some(ic) = self.lookup_variants(bin) {
                return ic;
            }
            // If launched via python/node/java/electron/sh, inspect second argument
            if matches!(
                bin,
                "python" | "python3" | "node" | "electron" | "sh" | "bash" | "java" | "ruby"
            ) {
                if let Some(second) = cmdline.split_whitespace().nth(1) {
                    let arg_base = second.rsplit('/').next().unwrap_or(second);
                    let arg_stem = arg_base.split('.').next().unwrap_or(arg_base);
                    if let Some(ic) = self.lookup_variants(arg_stem) {
                        return ic;
                    }
                }
            }
        }
        // 3. Try cgroup app label
        if !cgroup_app.is_empty() {
            if let Some(ic) = self.lookup_variants(cgroup_app) {
                return ic;
            }
        }
        // 4. Smart system / daemon / kernel / browser / dev fallbacks
        if let Some(ic) = fallback_system_icon(proc_name, cmdline) {
            return ic.to_string();
        }
        if !cgroup_app.is_empty() {
            if let Some(ic) = fallback_system_icon(cgroup_app, cmdline) {
                return ic.to_string();
            }
        }
        "application-x-executable".to_string()
    }

    fn lookup_variants(&self, raw: &str) -> Option<String> {
        let low = raw.trim().to_lowercase();
        if low.is_empty() {
            return None;
        }
        if let Some(ic) = self.by_key.get(&low) {
            return Some(ic.clone());
        }
        let no_bin = low.trim_end_matches("-bin").trim_end_matches(".bin");
        if let Some(ic) = self.by_key.get(no_bin) {
            return Some(ic.clone());
        }
        let no_dash = low.replace(['-', '_', ' '], "");
        if let Some(ic) = self.by_key.get(&no_dash) {
            return Some(ic.clone());
        }
        // Strip suffixes like " (wrapper)" or "-renderer" or ".service"
        let first_tok = low
            .split(|c: char| matches!(c, ' ' | '.' | '@' | ':'))
            .next()
            .unwrap_or("");
        if first_tok.len() >= 3 {
            if let Some(ic) = self.by_key.get(first_tok) {
                return Some(ic.clone());
            }
        }
        None
    }
}

fn clean_cgroup_unit(unit: &str) -> String {
    let s = unit.strip_prefix("app-").unwrap_or(unit);
    let s = s.strip_prefix("flatpak-").unwrap_or(s);
    let s = s
        .trim_end_matches(".scope")
        .trim_end_matches(".service");
    let s = s.split('@').next().unwrap_or(s);
    // Strip trailing random UUID/PID segment after last '-' if numeric/hex
    let mut cleaned = s.replace("\\x2d", "-");
    if let Some((head, tail)) = cleaned.rsplit_once('-') {
        if tail.len() >= 4 && tail.chars().all(|c| c.is_ascii_hexdigit()) {
            cleaned = head.to_string();
        }
    }
    cleaned
}

fn fallback_system_icon(name: &str, extra: &str) -> Option<&'static str> {
    let hay = format!("{} {}", name.to_lowercase(), extra.to_lowercase());
    if hay.contains("miaunitor") {
        return Some("miaunitor");
    }
    if hay.contains("miau-shell") || hay.contains("miaushell") {
        return Some("start-here-kde-plasma");
    }
    if hay.contains("brave") {
        return Some("brave-browser");
    }
    if hay.contains("firefox") {
        return Some("firefox");
    }
    if hay.contains("chromium") || hay.contains("chrome") {
        return Some("chromium");
    }
    if hay.contains("discord") || hay.contains("vesktop") {
        return Some("discord");
    }
    if hay.contains("telegram") {
        return Some("telegram");
    }
    if hay.contains("spotify") {
        return Some("spotify");
    }
    if hay.contains("steam") {
        return Some("steam");
    }
    if hay.contains("antigravity") {
        return Some("antigravity");
    }
    if hay.contains("code") && (hay.contains("vscode") || hay.contains("visual studio")) {
        return Some("visual-studio-code");
    }
    if hay.contains("kwin") || hay.contains("plasma") {
        return Some("kwin");
    }
    if hay.contains("xwayland") || hay.contains("wayland") {
        return Some("video-display");
    }
    if hay.contains("pipewire") || hay.contains("wireplumber") || hay.contains("pulseaudio") {
        return Some("audio-card");
    }
    if hay.contains("networkmanager") || hay.contains("wpa_supplicant") || hay.contains("dhcp") {
        return Some("network-workgroup");
    }
    if hay.contains("bluetooth") || hay.contains("bluez") {
        return Some("bluetooth");
    }
    if hay.contains("dolphin") {
        return Some("system-file-manager");
    }
    if hay.contains("konsole")
        || hay.contains("kitty")
        || hay.contains("alacritty")
        || hay.contains("wezterm")
        || hay.contains("fish")
        || hay.contains("bash")
        || hay.contains("zsh")
    {
        return Some("utilities-terminal");
    }
    if hay.contains("dbus") || hay.contains("systemd") || hay.contains("polkit") || hay.contains("udevd") {
        return Some("preferences-system");
    }
    if hay.contains("python")
        || hay.contains("node")
        || hay.contains("rustc")
        || hay.contains("cargo")
        || hay.contains("language_server")
    {
        return Some("text-x-script");
    }
    if hay.contains("kworker") || hay.contains("ksoftirqd") || hay.contains("migration") || hay.contains("rcu_") {
        return Some("cpu");
    }
    None
}

fn scan_desktop_dir(dir: &Path, map: &mut HashMap<String, String>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
            continue;
        }
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        let mut in_entry = false;
        let mut name = String::new();
        let mut icon = String::new();
        let mut exec = String::new();
        let mut wm_class = String::new();

        for line in content.lines() {
            let t = line.trim();
            if t.starts_with('[') {
                in_entry = t == "[Desktop Entry]";
                continue;
            }
            if !in_entry || t.is_empty() || t.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = t.split_once('=') {
                match k.trim() {
                    "Name" if name.is_empty() => name = v.trim().to_string(),
                    "Icon" if icon.is_empty() => icon = v.trim().to_string(),
                    "Exec" if exec.is_empty() => exec = v.trim().to_string(),
                    "StartupWMClass" if wm_class.is_empty() => wm_class = v.trim().to_string(),
                    _ => {}
                }
            }
        }

        if icon.is_empty() {
            continue;
        }

        let mut insert_key = |raw: &str| {
            let k = raw.trim().to_lowercase();
            if k.len() >= 2 {
                map.entry(k.clone()).or_insert_with(|| icon.clone());
                let compact = k.replace(['-', '_', ' '], "");
                if compact.len() >= 2 {
                    map.entry(compact).or_insert_with(|| icon.clone());
                }
            }
        };

        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            insert_key(stem);
            if let Some(last) = stem.rsplit('.').next() {
                insert_key(last);
            }
        }
        if !name.is_empty() {
            insert_key(&name);
        }
        if !wm_class.is_empty() {
            insert_key(&wm_class);
        }
        if !exec.is_empty() {
            // Skip leading env assignments or "env"
            for tok in exec.split_whitespace() {
                let clean = tok.trim_matches('"').trim_matches('\'');
                if clean == "env" || clean.contains('=') || clean.starts_with('%') {
                    continue;
                }
                let bin = clean.rsplit('/').next().unwrap_or(clean);
                insert_key(bin);
                break;
            }
        }
    }
}

/// Applies the user's KDE Plasma icon theme (`~/.config/kdeglobals`) to GTK4.
pub fn apply_kde_icon_theme() {
    let mut theme_name = String::new();
    if let Some(cfg) = dirs::config_dir() {
        if let Ok(content) = fs::read_to_string(cfg.join("kdeglobals")) {
            let mut in_icons = false;
            for line in content.lines() {
                let t = line.trim();
                if t.starts_with('[') {
                    in_icons = t == "[Icons]";
                    continue;
                }
                if in_icons {
                    if let Some((k, v)) = t.split_once('=') {
                        if k.trim() == "Theme" {
                            theme_name = v.trim().to_string();
                            break;
                        }
                    }
                }
            }
        }
    }

    if let Some(settings) = gtk4::Settings::default() {
        if !theme_name.is_empty() {
            settings.set_gtk_icon_theme_name(Some(&theme_name));
        }
    }
    if let Some(display) = gdk::Display::default() {
        let it = gtk4::IconTheme::for_display(&display);
        let cur_paths = it.search_path();
        let mut extra = vec![
            PathBuf::from("/usr/share/icons"),
            PathBuf::from("/usr/share/pixmaps"),
        ];
        if let Some(home) = dirs::home_dir() {
            extra.push(home.join(".local/share/icons"));
        }
        for p in extra {
            if p.is_dir() && !cur_paths.iter().any(|c| c == &p) {
                it.add_search_path(&p);
            }
        }
    }
}

/// Builds a lightweight themed `gtk4::Image` at `pixel_size`.
pub fn make_icon_image(icon_name: &str, pixel_size: i32) -> gtk4::Image {
    let img = if !icon_name.is_empty() && Path::new(icon_name).is_file() {
        gtk4::Image::from_file(icon_name)
    } else if !icon_name.is_empty() {
        if let Some(display) = gdk::Display::default() {
            let theme = gtk4::IconTheme::for_display(&display);
            if theme.has_icon(icon_name) {
                gtk4::Image::from_icon_name(icon_name)
            } else {
                gtk4::Image::from_icon_name("application-x-executable")
            }
        } else {
            gtk4::Image::from_icon_name(icon_name)
        }
    } else {
        gtk4::Image::from_icon_name("application-x-executable")
    };
    img.set_pixel_size(pixel_size);
    img.set_valign(gtk4::Align::Center);
    img
}
