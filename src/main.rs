mod charts;
mod icons;
mod sysinfo;
mod ui;

use gtk4::glib;
use gtk4::prelude::*;

const APP_ID: &str = "dev.obed.Miaunitor";

extern "C" {
    fn malloc_trim(pad: usize) -> i32;
    fn mallopt(param: i32, value: i32) -> i32;
}

pub fn trim_heap() {
    unsafe {
        let _ = malloc_trim(0);
    }
}

fn configure_low_ram_allocator() {
    const M_TRIM_THRESHOLD: i32 = -1;
    const M_MMAP_THRESHOLD: i32 = -3;
    const M_ARENA_MAX: i32 = -8;
    unsafe {
        let _ = mallopt(M_ARENA_MAX, 2);
        let _ = mallopt(M_TRIM_THRESHOLD, 128 * 1024);
        let _ = mallopt(M_MMAP_THRESHOLD, 128 * 1024);
    }
}

fn main() {
    configure_low_ram_allocator();

    // Default to Cairo GSK so Miaunitor stays ultra-light (~25-35 MiB RAM) while KWin
    // still accelerates our CSS backdrop-filter blur on the GPU at 60 FPS!
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo");
    }

    let app = gtk4::Application::builder().application_id(APP_ID).build();
    app.connect_activate(|app| {
        ui::apply_css();
        if let Some(existing) = app.active_window() {
            existing.present();
            return;
        }
        let win = ui::build_main_window(app);
        win.present();
        glib::timeout_add_seconds_local_once(2, || {
            trim_heap();
        });
    });

    app.run();
}
