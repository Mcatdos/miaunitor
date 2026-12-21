use crate::charts::{draw_area_chart, draw_cat_emblem, draw_donut_gauge};
use crate::icons::{make_icon_image, IconResolver};
use crate::sysinfo::{
    control_user_service, format_bytes, format_rate, format_uptime, inspect_process,
    adjust_process_nice, list_systemd_services, read_service_logs, send_signal, state_label,
    HistoryBuffers, ProcessInfo, SensorKind, ServiceInfo, SystemCollector, SystemSnapshot,
};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortCol {
    Name,
    Pid,
    Cpu,
    Mem,
    Gpu,
    Net,
    Io,
    Nice,
    User,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProcFilter {
    All,
    Mine,
    HighCpu,
    HighMem,
    StoppedOrZombie,
}

struct AppModel {
    history: HistoryBuffers,
    snapshot: SystemSnapshot,
    icons: Rc<IconResolver>,
    paused: bool,
    paused_atomic: Arc<AtomicBool>,
    refresh_ms: u64,
    refresh_ms_atomic: Arc<AtomicU64>,
    pulse_phase: f64,
    active_page: String,

    // Apps tab state
    app_search: String,
    app_sort_col: SortCol,
    app_sort_desc: bool,
    selected_app_key: Option<String>,

    // Processes tab state
    proc_search: String,
    proc_filter: ProcFilter,
    proc_tree: bool,
    sort_col: SortCol,
    sort_desc: bool,
    /// `(pid, start_time)`: a recycled PID never inherits the selection.
    selected_pid: Option<(i32, u64)>,

    // Services tab state
    svc_user_scope: bool,
    svc_search: String,
    services: Vec<ServiceInfo>,
    selected_service: Option<String>,
}

impl AppModel {
    fn history(&self) -> &HistoryBuffers {
        &self.history
    }
}

pub fn build_main_window(app: &gtk4::Application) -> gtk4::ApplicationWindow {
    let mut collector = SystemCollector::new();
    let initial = collector.collect();
    let initial_history = collector.history.clone();
    let icons = Rc::new(IconResolver::new());

    let paused_atomic = Arc::new(AtomicBool::new(false));
    let refresh_ms_atomic = Arc::new(AtomicU64::new(1000));
    let stop_atomic = Arc::new(AtomicBool::new(false));
    let latest_slot: Arc<Mutex<Option<(SystemSnapshot, HistoryBuffers)>>> =
        Arc::new(Mutex::new(None));

    // Dedicated background telemetry thread: scans /proc, /sys, DRM fdinfo, hwmon, and mounts
    // completely OFF the GTK4 UI thread so scrolling & clicking stay locked at 60 FPS!
    {
        let paused_bg = paused_atomic.clone();
        let refresh_bg = refresh_ms_atomic.clone();
        let stop_bg = stop_atomic.clone();
        let slot_bg = latest_slot.clone();
        std::thread::spawn(move || {
            let mut waited_ms = 0u64;
            while !stop_bg.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(100));
                if paused_bg.load(Ordering::Acquire) {
                    continue;
                }
                waited_ms += 100;
                let target = refresh_bg.load(Ordering::Acquire).max(250);
                if waited_ms < target {
                    continue;
                }
                waited_ms = 0;
                let snap = collector.collect();
                let hist = collector.history.clone();
                *slot_bg.lock().unwrap_or_else(|e| e.into_inner()) = Some((snap, hist));
            }
        });
    }

    let model = Rc::new(RefCell::new(AppModel {
        history: initial_history,
        snapshot: initial,
        icons,
        paused: false,
        paused_atomic,
        refresh_ms: 1000,
        refresh_ms_atomic,
        pulse_phase: 0.0,
        active_page: "overview".into(),
        app_search: String::new(),
        app_sort_col: SortCol::Mem,
        app_sort_desc: true,
        selected_app_key: None,
        proc_search: String::new(),
        proc_filter: ProcFilter::All,
        proc_tree: false,
        sort_col: SortCol::Cpu,
        sort_desc: true,
        selected_pid: None,
        svc_user_scope: true,
        svc_search: String::new(),
        services: Vec::new(),
        selected_service: None,
    }));

    let win = gtk4::ApplicationWindow::builder()
        .application(app)
        .title("Miaunitor — Monitor de Sistema")
        .default_width(1140)
        .default_height(720)
        .icon_name("miaunitor")
        .build();
    win.add_css_class("miaunitor-window");

    // Root glass shell
    let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    root.add_css_class("glass-root");

    // -----------------------------------------------------------------------
    // LEFT SIDEBAR
    // -----------------------------------------------------------------------
    let sidebar = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    sidebar.add_css_class("glass-sidebar");
    sidebar.set_size_request(228, -1);

    // Cat Logo Header
    let brand_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    brand_row.set_margin_bottom(6);

    let logo_area = gtk4::DrawingArea::new();
    logo_area.set_content_width(54);
    logo_area.set_content_height(54);
    {
        let m = model.clone();
        logo_area.set_draw_func(move |_a, cr, w, h| {
            let mm = m.borrow();
            draw_cat_emblem(cr, (w.min(h)) as f64, mm.snapshot.cpu.total_pct, mm.pulse_phase);
        });
    }
    brand_row.append(&logo_area);

    let brand_col = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    brand_col.set_valign(gtk4::Align::Center);
    let brand_title = gtk4::Label::new(Some("Miaunitor"));
    brand_title.add_css_class("brand-title");
    brand_title.set_halign(gtk4::Align::Start);
    let brand_sub = gtk4::Label::new(Some("MiauShell Monitor"));
    brand_sub.add_css_class("brand-sub");
    brand_sub.set_halign(gtk4::Align::Start);
    brand_col.append(&brand_title);
    brand_col.append(&brand_sub);
    brand_row.append(&brand_col);
    sidebar.append(&brand_row);

    // Navigation buttons
    let stack = gtk4::Stack::new();
    stack.set_hexpand(true);
    stack.set_vexpand(true);
    stack.set_transition_type(gtk4::StackTransitionType::Crossfade);
    stack.set_transition_duration(140);

    let nav_items: [(&str, &str, &str); 6] = [
        ("overview", "Resumen", "utilities-system-monitor-symbolic"),
        ("apps", "Aplicaciones", "view-app-grid-symbolic"),
        ("processes", "Procesos", "view-list-symbolic"),
        ("performance", "Rendimiento", "org.gnome.SystemMonitor-symbolic"),
        ("sensors", "Sensores y Discos", "drive-harddisk-symbolic"),
        ("services", "Servicios", "system-run-symbolic"),
    ];

    let nav_buttons: Rc<RefCell<Vec<(String, gtk4::Button)>>> = Rc::new(RefCell::new(Vec::new()));
    let on_page_switched: Rc<RefCell<Option<Rc<dyn Fn(&str)>>>> = Rc::new(RefCell::new(None));

    for (page_id, label, icon_name) in nav_items {
        let btn = gtk4::Button::new();
        btn.add_css_class("nav-btn");
        if page_id == "overview" {
            btn.add_css_class("nav-btn-active");
        }
        let h = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        let ic = gtk4::Image::from_icon_name(icon_name);
        ic.set_pixel_size(17);
        let lbl = gtk4::Label::new(Some(label));
        lbl.set_halign(gtk4::Align::Start);
        h.append(&ic);
        h.append(&lbl);
        btn.set_child(Some(&h));

        let pid_s = page_id.to_string();
        let st_c = stack.clone();
        let nb_c = nav_buttons.clone();
        let m_c = model.clone();
        let cb_c = on_page_switched.clone();
        btn.connect_clicked(move |_| {
            st_c.set_visible_child_name(&pid_s);
            m_c.borrow_mut().active_page = pid_s.clone();
            for (id, b) in nb_c.borrow().iter() {
                if id == &pid_s {
                    b.add_css_class("nav-btn-active");
                } else {
                    b.remove_css_class("nav-btn-active");
                }
            }
            if let Some(cb) = cb_c.borrow().as_ref() {
                cb(&pid_s);
            }
        });
        nav_buttons.borrow_mut().push((page_id.to_string(), btn.clone()));
        sidebar.append(&btn);
    }

    // Spacer
    let spacer = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    spacer.set_vexpand(true);
    sidebar.append(&spacer);

    // Live telemetry mini-card in sidebar footer
    let side_card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    side_card.add_css_class("glass-mini-card");
    let side_host = gtk4::Label::new(Some("Host"));
    side_host.add_css_class("mini-title");
    side_host.set_halign(gtk4::Align::Start);
    side_host.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    let side_stats = gtk4::Label::new(Some("CPU 0% · RAM 0%"));
    side_stats.add_css_class("mini-stat");
    side_stats.set_halign(gtk4::Align::Start);
    let side_temp = gtk4::Label::new(Some("Temp --°C · Fan -- RPM"));
    side_temp.add_css_class("mini-sub");
    side_temp.set_halign(gtk4::Align::Start);
    let side_uptime = gtk4::Label::new(Some("Activo: --"));
    side_uptime.add_css_class("mini-sub");
    side_uptime.set_halign(gtk4::Align::Start);
    side_card.append(&side_host);
    side_card.append(&side_stats);
    side_card.append(&side_temp);
    side_card.append(&side_uptime);
    sidebar.append(&side_card);

    // Refresh speed & Pause bar
    let ctrl_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let pause_btn = gtk4::Button::with_label("⏸ Pausar");
    pause_btn.add_css_class("chip-btn");
    pause_btn.set_hexpand(true);
    {
        let m = model.clone();
        pause_btn.connect_clicked(move |b| {
            let mut mm = m.borrow_mut();
            mm.paused = !mm.paused;
            mm.paused_atomic.store(mm.paused, Ordering::Release);
            if mm.paused {
                b.set_label("▶ Reanudar");
                b.add_css_class("chip-active");
            } else {
                b.set_label("⏸ Pausar");
                b.remove_css_class("chip-active");
            }
        });
    }
    let rate_btn = gtk4::Button::with_label("1.0s");
    rate_btn.add_css_class("chip-btn");
    rate_btn.set_tooltip_text(Some("Cambiar frecuencia de actualización"));
    {
        let m = model.clone();
        rate_btn.connect_clicked(move |b| {
            let mut mm = m.borrow_mut();
            mm.refresh_ms = match mm.refresh_ms {
                500 => 1000,
                1000 => 2000,
                2000 => 5000,
                _ => 500,
            };
            mm.refresh_ms_atomic.store(mm.refresh_ms, Ordering::Release);
            b.set_label(&format!("{:.1}s", mm.refresh_ms as f64 / 1000.0));
        });
    }
    ctrl_row.append(&pause_btn);
    ctrl_row.append(&rate_btn);
    sidebar.append(&ctrl_row);

    // -----------------------------------------------------------------------
    // MAIN CONTENT AREA (6 VIEWS)
    // -----------------------------------------------------------------------
    let overview = build_overview_page(model.clone());
    let apps_page = build_apps_page(model.clone());
    let procs_page = build_processes_page(model.clone());
    let perf_page = build_performance_page(model.clone());
    let sensors_page = build_sensors_page(model.clone());
    let services_page = build_services_page(model.clone());

    stack.add_named(&overview.root, Some("overview"));
    stack.add_named(&apps_page.root, Some("apps"));
    stack.add_named(&procs_page.root, Some("processes"));
    stack.add_named(&perf_page.root, Some("performance"));
    stack.add_named(&sensors_page.root, Some("sensors"));
    stack.add_named(&services_page.root, Some("services"));

    let content_wrap = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    content_wrap.add_css_class("glass-content");
    content_wrap.set_hexpand(true);
    content_wrap.set_vexpand(true);
    content_wrap.append(&stack);

    root.append(&sidebar);
    root.append(&content_wrap);
    win.set_child(Some(&root));

    // Unified refresh function
    let refresh_ui: Rc<dyn Fn(bool)> = {
        let m = model.clone();
        let sh = side_host.clone();
        let ss = side_stats.clone();
        let st = side_temp.clone();
        let su = side_uptime.clone();
        let ov_upd = overview.update.clone();
        let ap_upd = apps_page.update.clone();
        let pr_upd = procs_page.update.clone();
        let pf_upd = perf_page.update.clone();
        let sn_upd = sensors_page.update.clone();
        let sv_upd = services_page.update.clone();

        Rc::new(move |force_services: bool| {
            let (page, host_txt, stat_txt, temp_txt, up_txt) = {
                let mm = m.borrow();
                let s = &mm.snapshot;
                let t_str = s
                    .primary_temp_c
                    .map(|c| format!("{c:.0}°C"))
                    .unwrap_or_else(|| "--°C".into());
                let f_str = s
                    .primary_fan_rpm
                    .map(|r| format!("{r} RPM"))
                    .unwrap_or_else(|| "Pasivo".into());
                (
                    mm.active_page.clone(),
                    format!("{} · Linux {}", s.hostname, s.kernel),
                    format!("CPU {:.1}% · RAM {:.1}%", s.cpu.total_pct, s.mem.used_pct),
                    format!("{t_str} · Fan {f_str}"),
                    format!(
                        "Activo: {} · {} procs",
                        format_uptime(s.cpu.uptime_secs),
                        s.cpu.total_tasks
                    ),
                )
            };
            sh.set_text(&host_txt);
            ss.set_text(&stat_txt);
            st.set_text(&temp_txt);
            su.set_text(&up_txt);

            match page.as_str() {
                "overview" => (ov_upd)(),
                "apps" => (ap_upd)(),
                "processes" => (pr_upd)(),
                "performance" => (pf_upd)(),
                "sensors" => (sn_upd)(),
                "services" => {
                    if force_services {
                        (sv_upd)(true);
                    }
                }
                _ => {}
            }
        })
    };

    // Hook page switches to refresh immediately
    {
        let r = refresh_ui.clone();
        *on_page_switched.borrow_mut() = Some(Rc::new(move |page| {
            r(page == "services");
        }));
    }

    // Initial render
    refresh_ui(false);

    // Smooth cat pulse animation (12 FPS lightweight; pauses when hidden & uses weak ref)
    {
        let m = model.clone();
        let la_w = logo_area.downgrade();
        let w_weak = win.downgrade();
        glib::timeout_add_local(Duration::from_millis(85), move || {
            let (Some(w), Some(la)) = (w_weak.upgrade(), la_w.upgrade()) else {
                return glib::ControlFlow::Break;
            };
            if !w.is_visible() {
                return glib::ControlFlow::Continue;
            }
            {
                let mut mm = m.borrow_mut();
                let speed = 0.024 + (mm.snapshot.cpu.total_pct / 100.0) * 0.05;
                mm.pulse_phase = (mm.pulse_phase + speed) % 1.0;
            }
            la.queue_draw();
            glib::ControlFlow::Continue
        });
    }

    // Stop background collector thread & break callback slot cleanly when window closes
    {
        let stop_d = stop_atomic.clone();
        let cb_d = on_page_switched.clone();
        win.connect_destroy(move |_| {
            stop_d.store(true, Ordering::Release);
            *cb_d.borrow_mut() = None;
        });
    }

    // Consume latest background telemetry snapshot on the UI thread (0ms blocking I/O!)
    {
        let m = model.clone();
        let r = refresh_ui.clone();
        let slot_ui = latest_slot;
        let stop_ui = stop_atomic;
        let trim_counter = Rc::new(Cell::new(0u32));
        let w_weak = win.downgrade();
        glib::timeout_add_local(Duration::from_millis(120), move || {
            if w_weak.upgrade().is_none() {
                stop_ui.store(true, Ordering::Release);
                return glib::ControlFlow::Break;
            }
            let ready = slot_ui.lock().unwrap_or_else(|e| e.into_inner()).take();
            let Some((snap, hist)) = ready else {
                return glib::ControlFlow::Continue;
            };
            {
                let mut mm = m.borrow_mut();
                mm.snapshot = snap;
                mm.history = hist;
            }
            r(false);

            let tc = trim_counter.get() + 1;
            if tc >= 10 {
                trim_counter.set(0);
                crate::trim_heap();
            } else {
                trim_counter.set(tc);
            }
            glib::ControlFlow::Continue
        });
    }

    win
}

// ===========================================================================
// PAGE 1: OVERVIEW (RESUMEN)
// ===========================================================================
struct PageHandle {
    root: gtk4::Widget,
    update: Rc<dyn Fn()>,
}

fn build_overview_page(model: Rc<RefCell<AppModel>>) -> PageHandle {
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
    vbox.set_margin_top(16);
    vbox.set_margin_bottom(18);
    vbox.set_margin_start(18);
    vbox.set_margin_end(18);

    let header = make_page_header(
        "Resumen del Sistema",
        "Telemetría en vivo de CPU, memoria, GPU, red, discos y salud térmica",
    );
    vbox.append(&header);

    // Top 4 Hero Gauge Cards
    let hero_grid = gtk4::Grid::new();
    hero_grid.set_column_spacing(12);
    hero_grid.set_row_spacing(12);
    hero_grid.set_column_homogeneous(true);

    // 1. CPU Hero Card
    let (cpu_card, cpu_gauge, cpu_sub1, cpu_sub2) = make_hero_card("Procesador (CPU)");
    {
        let m = model.clone();
        cpu_gauge.set_draw_func(move |_a, cr, w, h| {
            let pct = m.borrow().snapshot.cpu.total_pct;
            draw_donut_gauge(
                cr,
                w as f64,
                h as f64,
                pct,
                (0.13, 0.83, 0.93),
                (0.22, 0.52, 0.99),
                &format!("{pct:.0}%"),
            );
        });
    }
    hero_grid.attach(&cpu_card, 0, 0, 1, 1);

    // 2. RAM Hero Card
    let (ram_card, ram_gauge, ram_sub1, ram_sub2) = make_hero_card("Memoria RAM");
    {
        let m = model.clone();
        ram_gauge.set_draw_func(move |_a, cr, w, h| {
            let pct = m.borrow().snapshot.mem.used_pct;
            draw_donut_gauge(
                cr,
                w as f64,
                h as f64,
                pct,
                (0.66, 0.33, 0.97),
                (0.96, 0.45, 0.71),
                &format!("{pct:.0}%"),
            );
        });
    }
    hero_grid.attach(&ram_card, 1, 0, 1, 1);

    // 3. GPU Hero Card
    let (gpu_card, gpu_gauge, gpu_sub1, gpu_sub2) = make_hero_card("GPU Integrada");
    {
        let m = model.clone();
        gpu_gauge.set_draw_func(move |_a, cr, w, h| {
            let pct = m.borrow().snapshot.gpu.busy_pct;
            draw_donut_gauge(
                cr,
                w as f64,
                h as f64,
                pct,
                (0.20, 0.83, 0.60),
                (0.13, 0.83, 0.93),
                &format!("{pct:.0}%"),
            );
        });
    }
    hero_grid.attach(&gpu_card, 2, 0, 1, 1);

    // 4. Thermal / Battery Hero Card
    let (bat_card, bat_gauge, bat_sub1, bat_sub2) = make_hero_card("Energía y Térmica");
    {
        let m = model.clone();
        bat_gauge.set_draw_func(move |_a, cr, w, h| {
            let mm = m.borrow();
            let (pct, txt) = if mm.snapshot.battery.present {
                let p = mm.snapshot.battery.capacity_pct as f64;
                (p, format!("{p:.0}%"))
            } else if let Some(t) = mm.snapshot.primary_temp_c {
                (t.clamp(0.0, 100.0), format!("{t:.0}°C"))
            } else {
                (0.0, "--".into())
            };
            draw_donut_gauge(
                cr,
                w as f64,
                h as f64,
                pct,
                (0.98, 0.75, 0.14),
                (0.98, 0.45, 0.09),
                &txt,
            );
        });
    }
    hero_grid.attach(&bat_card, 3, 0, 1, 1);
    vbox.append(&hero_grid);

    // Dedicated ZRAM / ZSwap & Swap Availability Card right in Overview!
    let zswap_card = make_glass_card("Memoria Comprimida (ZRAM / ZSwap) y Swap Disponible");
    let zswap_summary = gtk4::Label::new(Some("Leyendo ZRAM / ZSwap..."));
    zswap_summary.add_css_class("hero-stat");
    zswap_summary.set_halign(gtk4::Align::Start);
    zswap_summary.set_wrap(true);
    let zswap_bars = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    zswap_card.append(&zswap_summary);
    zswap_card.append(&zswap_bars);
    vbox.append(&zswap_card);

    // 2x2 Live Charts Grid
    let charts_grid = gtk4::Grid::new();
    charts_grid.set_column_spacing(12);
    charts_grid.set_row_spacing(12);
    charts_grid.set_column_homogeneous(true);

    let (c_cpu_box, c_cpu_area, c_cpu_val) = make_chart_card("Historial CPU", 136);
    {
        let m = model.clone();
        c_cpu_area.set_draw_func(move |_a, cr, w, h| {
            let mm = m.borrow();
            draw_area_chart(
                cr,
                w as f64,
                h as f64,
                &mm.history().cpu,
                (0.22, 0.74, 0.97),
                Some((&mm.history().cpu_sys, (0.96, 0.45, 0.71))),
                Some(100.0),
                Some("100%"),
            );
        });
    }
    charts_grid.attach(&c_cpu_box, 0, 0, 1, 1);

    let (c_mem_box, c_mem_area, c_mem_val) = make_chart_card("Historial Memoria y Swap", 136);
    {
        let m = model.clone();
        c_mem_area.set_draw_func(move |_a, cr, w, h| {
            let mm = m.borrow();
            draw_area_chart(
                cr,
                w as f64,
                h as f64,
                &mm.history().mem,
                (0.75, 0.52, 0.99),
                Some((&mm.history().swap, (0.98, 0.75, 0.14))),
                Some(100.0),
                Some("100%"),
            );
        });
    }
    charts_grid.attach(&c_mem_box, 1, 0, 1, 1);

    let (c_net_box, c_net_area, c_net_val) = make_chart_card("Red (Bajada / Subida)", 128);
    {
        let m = model.clone();
        c_net_area.set_draw_func(move |_a, cr, w, h| {
            let mm = m.borrow();
            let max_v = mm
                .history()
                .net_rx
                .iter()
                .chain(mm.history().net_tx.iter())
                .copied()
                .fold(10240.0f64, f64::max);
            draw_area_chart(
                cr,
                w as f64,
                h as f64,
                &mm.history().net_rx,
                (0.20, 0.83, 0.60),
                Some((&mm.history().net_tx, (0.96, 0.45, 0.71))),
                Some(max_v * 1.15),
                Some(&format_rate(max_v * 1.15)),
            );
        });
    }
    charts_grid.attach(&c_net_box, 0, 1, 1, 1);

    let (c_disk_box, c_disk_area, c_disk_val) = make_chart_card("Disco I/O (Lectura / Escritura)", 128);
    {
        let m = model.clone();
        c_disk_area.set_draw_func(move |_a, cr, w, h| {
            let mm = m.borrow();
            let max_v = mm
                .history()
                .disk_read
                .iter()
                .chain(mm.history().disk_write.iter())
                .copied()
                .fold(1024.0 * 1024.0, f64::max);
            draw_area_chart(
                cr,
                w as f64,
                h as f64,
                &mm.history().disk_read,
                (0.22, 0.74, 0.97),
                Some((&mm.history().disk_write, (0.98, 0.57, 0.24))),
                Some(max_v * 1.15),
                Some(&format_rate(max_v * 1.15)),
            );
        });
    }
    charts_grid.attach(&c_disk_box, 1, 1, 1, 1);
    vbox.append(&charts_grid);

    // Top 5 CPU & Top 5 RAM side by side
    let top_grid = gtk4::Grid::new();
    top_grid.set_column_spacing(12);
    top_grid.set_column_homogeneous(true);

    let top_cpu_card = make_glass_card("Top 5 por CPU");
    let top_cpu_list = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    top_cpu_card.append(&top_cpu_list);
    top_grid.attach(&top_cpu_card, 0, 0, 1, 1);

    let top_ram_card = make_glass_card("Top 5 Aplicaciones por RAM (CGroup)");
    let top_ram_list = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    top_ram_card.append(&top_ram_list);
    top_grid.attach(&top_ram_card, 1, 0, 1, 1);

    vbox.append(&top_grid);

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .hexpand(true)
        .child(&vbox)
        .build();

    let update: Rc<dyn Fn()> = Rc::new(move || {
        let mm = model.borrow();
        let s = &mm.snapshot;

        let t_str = s
            .primary_temp_c
            .map(|c| format!("{c:.1}°C"))
            .unwrap_or_else(|| "--".into());
        cpu_sub1.set_text(&format!(
            "{:.0} MHz · {} hilos",
            s.cpu.avg_freq_mhz,
            s.cpu.cores.len()
        ));
        cpu_sub2.set_text(&format!(
            "Temp {t_str} · Carga {:.2} / {:.2}",
            s.cpu.load_avg.0, s.cpu.load_avg.1
        ));

        ram_sub1.set_text(&format!(
            "{} / {} (Disp. {})",
            format_bytes(s.mem.used_bytes),
            format_bytes(s.mem.total_bytes),
            format_bytes(s.mem.available_bytes)
        ));
        if s.mem.zram.present {
            ram_sub2.set_text(&format!(
                "ZRAM {} libre · Swap {} libre",
                format_bytes(s.mem.zram.avail_bytes),
                format_bytes(s.mem.swap_avail_bytes)
            ));
        } else {
            ram_sub2.set_text(&format!(
                "Caché {} · Swap {} libre",
                format_bytes(s.mem.cached_bytes),
                format_bytes(s.mem.swap_avail_bytes)
            ));
        }

        // Update ZRAM / ZSwap & Swap availability card
        {
            let zstatus = if s.mem.zswap.enabled {
                format!(
                    "ZSwap activo ({}, pool máx {}%)",
                    s.mem.zswap.compressor, s.mem.zswap.max_pool_pct
                )
            } else if s.mem.zram.present {
                format!(
                    "ZRAM activo ({} · ratio {:.2}×)  ·  ZSwap kernel: inactivo",
                    s.mem.zram.algorithm, s.mem.zram.ratio
                )
            } else {
                "Sin ZRAM ni ZSwap activos".into()
            };
            zswap_summary.set_text(&format!(
                "Swap total disponible: {} de {} (usado: {})  ·  {}",
                format_bytes(s.mem.swap_avail_bytes),
                format_bytes(s.mem.swap_total_bytes),
                format_bytes(s.mem.swap_used_bytes),
                zstatus
            ));

            clear_box(&zswap_bars);
            if s.mem.zram.present {
                let z = &s.mem.zram;
                let frac = if z.disksize_bytes > 0 {
                    (z.used_bytes as f64 / z.disksize_bytes as f64).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                zswap_bars.append(&make_kv_bar_row(
                    &format!(
                        "ZRAM en RAM (/dev/zram0 · {} · {} → {} reales, {:.2}×)",
                        z.algorithm,
                        format_bytes(z.orig_bytes),
                        format_bytes(z.mem_used_bytes),
                        z.ratio
                    ),
                    &format!(
                        "Usado {} · Disponible {} / {}",
                        format_bytes(z.used_bytes),
                        format_bytes(z.avail_bytes),
                        format_bytes(z.disksize_bytes)
                    ),
                    frac,
                    if frac > 0.88 { "bar-pink" } else { "bar-violet" },
                ));
            }
            for dev in &s.mem.swap_devices {
                if dev.name.contains("zram0") {
                    continue;
                }
                let frac = if dev.size_bytes > 0 {
                    (dev.used_bytes as f64 / dev.size_bytes as f64).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                zswap_bars.append(&make_kv_bar_row(
                    &format!("Swap {} ({} · prio {})", dev.name, dev.kind, dev.priority),
                    &format!(
                        "Usado {} · Disponible {} / {}",
                        format_bytes(dev.used_bytes),
                        format_bytes(dev.avail_bytes),
                        format_bytes(dev.size_bytes)
                    ),
                    frac,
                    "bar-amber",
                ));
            }
            if !s.mem.zram.present && s.mem.swap_devices.is_empty() {
                let empty = gtk4::Label::new(Some("No hay dispositivos swap configurados."));
                empty.add_css_class("muted-label");
                empty.set_halign(gtk4::Align::Start);
                zswap_bars.append(&empty);
            }
        }

        if s.gpu.available {
            gpu_sub1.set_text(&format!("{} / {} MHz", s.gpu.cur_freq_mhz, s.gpu.max_freq_mhz));
            gpu_sub2.set_text(&s.gpu.name);
        } else {
            gpu_sub1.set_text("No detectada");
            gpu_sub2.set_text("Sin interfaz DRM");
        }

        if s.battery.present {
            bat_sub1.set_text(&format!(
                "{} · {:.1} W",
                s.battery.status, s.battery.power_watts
            ));
            let fan = s
                .primary_fan_rpm
                .map(|r| format!("{r} RPM"))
                .unwrap_or_else(|| "0 RPM".into());
            bat_sub2.set_text(&format!("Salud {:.0}% · Fan {fan}", s.battery.health_pct));
        } else {
            bat_sub1.set_text(&format!("Temp {t_str}"));
            bat_sub2.set_text("Alimentación AC");
        }

        c_cpu_val.set_text(&format!(
            "{:.1}% (Usr {:.1}% · Sys {:.1}%)",
            s.cpu.total_pct, s.cpu.user_pct, s.cpu.sys_pct
        ));
        c_mem_val.set_text(&format!(
            "{} ({:.1}%) · Swap {:.0}%",
            format_bytes(s.mem.used_bytes),
            s.mem.used_pct,
            s.mem.swap_pct
        ));
        c_net_val.set_text(&format!(
            "↓ {}  ↑ {}",
            format_rate(s.total_rx_sec),
            format_rate(s.total_tx_sec)
        ));
        c_disk_val.set_text(&format!(
            "R {}  W {}",
            format_rate(s.total_disk_read_sec),
            format_rate(s.total_disk_write_sec)
        ));

        cpu_gauge.queue_draw();
        ram_gauge.queue_draw();
        gpu_gauge.queue_draw();
        bat_gauge.queue_draw();
        c_cpu_area.queue_draw();
        c_mem_area.queue_draw();
        c_net_area.queue_draw();
        c_disk_area.queue_draw();

        let icons = mm.icons.clone();
        // Update Top 5 CPU
        clear_box(&top_cpu_list);
        let mut by_cpu = s.processes.clone();
        by_cpu.sort_by(|a, b| {
            b.cpu_pct
                .partial_cmp(&a.cpu_pct)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for p in by_cpu.iter().take(5) {
            let ic = icons.icon_for_process(&p.name, &p.cmdline, &p.cgroup_app);
            let row = make_kv_bar_row_icon(
                &ic,
                &format!("{}  (PID {})", p.name, p.pid),
                &format!("{:.1}%", p.cpu_pct),
                (p.cpu_pct / 100.0).clamp(0.0, 1.0),
                "bar-cyan",
            );
            top_cpu_list.append(&row);
        }

        // Update Top 5 Apps by CGroup RAM
        clear_box(&top_ram_list);
        for g in s.app_groups.iter().take(5) {
            let mem = g.cgroup_mem_bytes.unwrap_or(g.total_rss_bytes);
            let frac = if s.mem.total_bytes > 0 {
                (mem as f64 / s.mem.total_bytes as f64).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let suffix = if g.pids.len() > 1 {
                format!(" ({} procs)", g.pids.len())
            } else {
                String::new()
            };
            let sample_p = g
                .pids
                .first()
                .and_then(|pid| s.processes.iter().find(|p| p.pid == *pid))
                .map(|p| (p.name.as_str(), p.cmdline.as_str()));
            let ic = icons.icon_for_app(&g.display_name, &g.cgroup_path, sample_p);
            let row = make_kv_bar_row_icon(
                &ic,
                &format!("{}{}", g.display_name, suffix),
                &format_bytes(mem),
                frac,
                "bar-violet",
            );
            top_ram_list.append(&row);
        }
    });

    PageHandle {
        root: scroll.upcast(),
        update,
    }
}

// ===========================================================================
// PAGE 2: APLICACIONES (GROUPED BY CGROUP / APP LIKE KDE SYSTEM MONITOR)
// ===========================================================================
fn build_apps_page(model: Rc<RefCell<AppModel>>) -> PageHandle {
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    vbox.set_margin_top(16);
    vbox.set_margin_bottom(14);
    vbox.set_margin_start(18);
    vbox.set_margin_end(18);

    vbox.append(&make_page_header(
        "Aplicaciones (por CGroup)",
        "Ordena por RAM, CPU, GPU, Internet o Disco + desglose de subprocesos hijos",
    ));

    // Toolbar
    let toolbar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let search = gtk4::SearchEntry::new();
    search.set_placeholder_text(Some("Filtrar aplicación (miau-shell, brave, modrinth...)"));
    search.set_hexpand(true);
    toolbar.append(&search);

    let term_btn = gtk4::Button::with_label("Terminar app");
    term_btn.add_css_class("chip-btn");
    let kill_btn = gtk4::Button::with_label("Matar (SIGKILL)");
    kill_btn.add_css_class("danger-chip");
    let status_lbl = gtk4::Label::new(Some(""));
    status_lbl.add_css_class("muted-label");
    toolbar.append(&term_btn);
    toolbar.append(&kill_btn);
    vbox.append(&toolbar);

    // Quick Sort Chips for Apps (RAM, CPU, GPU, Internet, Disco, Nombre)
    let app_sort_chips_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let sort_lbl = gtk4::Label::new(Some("Ordenar por:"));
    sort_lbl.add_css_class("muted-label");
    app_sort_chips_row.append(&sort_lbl);

    let app_sort_defs = [
        (SortCol::Mem, "RAM"),
        (SortCol::Cpu, "CPU"),
        (SortCol::Gpu, "GPU"),
        (SortCol::Net, "Internet"),
        (SortCol::Io, "Disco"),
        (SortCol::Name, "Nombre"),
    ];
    let app_sort_btns: Rc<RefCell<Vec<(SortCol, String, gtk4::Button)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let app_sort_trigger: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));

    let refresh_app_sort_chips = {
        let m = model.clone();
        let btns = app_sort_btns.clone();
        Rc::new(move || {
            let (cur, desc) = {
                let mm = m.borrow();
                (mm.app_sort_col, mm.app_sort_desc)
            };
            for (c, base, b) in btns.borrow().iter() {
                if *c == cur {
                    b.add_css_class("chip-active");
                    b.set_label(&format!("{} {}", base, if desc { "▼" } else { "▲" }));
                } else {
                    b.remove_css_class("chip-active");
                    b.set_label(base);
                }
            }
        })
    };

    for (col, label) in app_sort_defs {
        let b = gtk4::Button::with_label(label);
        b.add_css_class("chip-btn");
        let m = model.clone();
        let rchips = refresh_app_sort_chips.clone();
        let trig = app_sort_trigger.clone();
        b.connect_clicked(move |_| {
            {
                let mut mm = m.borrow_mut();
                if mm.app_sort_col == col {
                    mm.app_sort_desc = !mm.app_sort_desc;
                } else {
                    mm.app_sort_col = col;
                    mm.app_sort_desc = col != SortCol::Name;
                }
            }
            rchips();
            if let Some(t) = trig.borrow().as_ref() {
                t();
            }
        });
        app_sort_btns
            .borrow_mut()
            .push((col, label.to_string(), b.clone()));
        app_sort_chips_row.append(&b);
    }
    refresh_app_sort_chips();
    status_lbl.set_hexpand(true);
    status_lbl.set_halign(gtk4::Align::End);
    app_sort_chips_row.append(&status_lbl);
    vbox.append(&app_sort_chips_row);

    // Clickable Sortable Column Header for Apps
    let hdr = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    hdr.add_css_class("table-header");
    let app_hdr_cols = [
        (Some(SortCol::Name), "Aplicación", 0, true),
        (None, "Procs", 54, false),
        (Some(SortCol::Cpu), "CPU %", 70, false),
        (Some(SortCol::Mem), "RAM", 92, false),
        (Some(SortCol::Gpu), "GPU %", 68, false),
        (Some(SortCol::Net), "Internet", 88, false),
        (Some(SortCol::Io), "Disco I/O", 88, false),
    ];
    for (col_opt, title, w, exp) in app_hdr_cols {
        if let Some(col) = col_opt {
            let b = gtk4::Button::with_label(title);
            b.add_css_class("sort-hdr-btn");
            if exp {
                b.set_hexpand(true);
            } else {
                b.set_size_request(w, -1);
            }
            let m = model.clone();
            let rchips = refresh_app_sort_chips.clone();
            let trig = app_sort_trigger.clone();
            b.connect_clicked(move |_| {
                {
                    let mut mm = m.borrow_mut();
                    if mm.app_sort_col == col {
                        mm.app_sort_desc = !mm.app_sort_desc;
                    } else {
                        mm.app_sort_col = col;
                        mm.app_sort_desc = col != SortCol::Name;
                    }
                }
                rchips();
                if let Some(t) = trig.borrow().as_ref() {
                    t();
                }
            });
            hdr.append(&b);
        } else {
            let l = gtk4::Label::new(Some(title));
            l.add_css_class("table-hdr-lbl");
            l.set_size_request(w, -1);
            l.set_xalign(1.0);
            hdr.append(&l);
        }
    }
    vbox.append(&hdr);

    // Split: App list + Selected app child-processes panel
    let paned = gtk4::Paned::new(gtk4::Orientation::Vertical);
    paned.set_vexpand(true);
    paned.set_position(360);

    let list_box = gtk4::ListBox::new();
    list_box.add_css_class("glass-list");
    list_box.set_selection_mode(gtk4::SelectionMode::Single);
    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .child(&list_box)
        .build();
    paned.set_start_child(Some(&scroll));

    // Child processes drawer
    let detail_card = make_glass_card("Subprocesos de la aplicación seleccionada");
    let detail_sub = gtk4::Label::new(Some("Haz clic en cualquier aplicación arriba para ver sus procesos hijos y su cgroup."));
    detail_sub.add_css_class("muted-label");
    detail_sub.set_halign(gtk4::Align::Start);
    detail_sub.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    detail_card.append(&detail_sub);

    let children_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    let children_scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .child(&children_box)
        .build();
    detail_card.append(&children_scroll);
    paned.set_end_child(Some(&detail_card));

    vbox.append(&paned);

    let render_children: Rc<dyn Fn()> = {
        let m = model.clone();
        let dsub = detail_sub.clone();
        let cbox = children_box.clone();
        let sl = status_lbl.clone();
        Rc::new(move || {
            clear_box(&cbox);
            let mm = m.borrow();
            let Some(sel_key) = mm.selected_app_key.as_ref() else {
                dsub.set_text("Haz clic en cualquier aplicación arriba para ver sus procesos hijos y su cgroup.");
                return;
            };
            let Some(group) = mm.snapshot.app_groups.iter().find(|g| &g.key == sel_key) else {
                dsub.set_text("La aplicación ya cerró.");
                return;
            };
            let cg_mem = group
                .cgroup_mem_bytes
                .map(|b| format!("CGroup RAM: {}", format_bytes(b)))
                .unwrap_or_else(|| format!("RSS suma: {}", format_bytes(group.total_rss_bytes)));
            dsub.set_text(&format!(
                "{} · {} · {} procesos · cgroup: {}",
                group.display_name,
                cg_mem,
                group.pids.len(),
                group.cgroup_path
            ));

            let pid_set: HashSet<i32> = group.pids.iter().copied().collect();
            let mut kids: Vec<&ProcessInfo> = mm
                .snapshot
                .processes
                .iter()
                .filter(|p| pid_set.contains(&p.pid))
                .collect();
            kids.sort_by_key(|p| std::cmp::Reverse(p.rss_bytes));

            let icons = mm.icons.clone();
            for p in kids {
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                row.add_css_class("child-proc-row");

                let ic_name = icons.icon_for_process(&p.name, &p.cmdline, &p.cgroup_app);
                let ic_img = make_icon_image(&ic_name, 16);

                let name_l = gtk4::Label::new(Some(&format!("{} (PID {})", p.name, p.pid)));
                name_l.set_halign(gtk4::Align::Start);
                name_l.set_size_request(210, -1);
                name_l.set_ellipsize(gtk4::pango::EllipsizeMode::End);

                let cpu_l = gtk4::Label::new(Some(&format!("CPU {:.1}%", p.cpu_pct)));
                cpu_l.add_css_class("mono-cyan");
                cpu_l.set_size_request(86, -1);

                let ram_l = gtk4::Label::new(Some(&format!("RSS {}", format_bytes(p.rss_bytes))));
                ram_l.add_css_class("mono-violet");
                ram_l.set_size_request(110, -1);

                let cmd_l = gtk4::Label::new(Some(&p.cmdline));
                cmd_l.add_css_class("muted-label");
                cmd_l.set_hexpand(true);
                cmd_l.set_halign(gtk4::Align::Start);
                cmd_l.set_ellipsize(gtk4::pango::EllipsizeMode::End);

                let k_btn = gtk4::Button::with_label("×");
                k_btn.add_css_class("mini-danger-btn");
                k_btn.set_tooltip_text(Some("Enviar SIGTERM a este subproceso"));
                let (pid_k, start_k) = (p.pid, p.start_time);
                let sl_c = sl.clone();
                k_btn.connect_clicked(move |_| match send_signal(pid_k, start_k, libc::SIGTERM) {
                    Ok(()) => sl_c.set_text(&format!("SIGTERM enviado a PID {pid_k}")),
                    Err(e) => sl_c.set_text(&format!("Error al terminar PID {pid_k}: {e}")),
                });

                row.append(&ic_img);
                row.append(&name_l);
                row.append(&cpu_l);
                row.append(&ram_l);
                row.append(&cmd_l);
                row.append(&k_btn);
                cbox.append(&row);
            }
        })
    };

    let row_keys: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));

    let update: Rc<dyn Fn()> = {
        let m = model.clone();
        let lb = list_box.clone();
        let rk = row_keys.clone();
        let rc = render_children.clone();
        Rc::new(move || {
            while let Some(c) = lb.first_child() {
                lb.remove(&c);
            }
            rk.borrow_mut().clear();

            let (q, sel_key, sort_col, sort_desc, mut groups, icons, proc_lookup) = {
                let mm = m.borrow();
                let mut map: HashMap<i32, (String, String)> = HashMap::new();
                for g in &mm.snapshot.app_groups {
                    if let Some(&first_pid) = g.pids.first() {
                        if let Some(p) = mm.snapshot.processes.iter().find(|p| p.pid == first_pid) {
                            map.insert(first_pid, (p.name.clone(), p.cmdline.clone()));
                        }
                    }
                }
                (
                    mm.app_search.to_lowercase(),
                    mm.selected_app_key.clone(),
                    mm.app_sort_col,
                    mm.app_sort_desc,
                    mm.snapshot.app_groups.clone(),
                    mm.icons.clone(),
                    map,
                )
            };

            groups.sort_by(|a, b| {
                let ord = match sort_col {
                    SortCol::Name => a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()),
                    SortCol::Cpu => a
                        .total_cpu_pct
                        .partial_cmp(&b.total_cpu_pct)
                        .unwrap_or(std::cmp::Ordering::Equal),
                    SortCol::Gpu => a
                        .total_gpu_pct
                        .partial_cmp(&b.total_gpu_pct)
                        .unwrap_or(std::cmp::Ordering::Equal),
                    SortCol::Net => a
                        .net_bytes_sec
                        .partial_cmp(&b.net_bytes_sec)
                        .unwrap_or(std::cmp::Ordering::Equal),
                    SortCol::Io => a
                        .io_bytes_sec
                        .partial_cmp(&b.io_bytes_sec)
                        .unwrap_or(std::cmp::Ordering::Equal),
                    _ => {
                        let ma = a.cgroup_mem_bytes.unwrap_or(a.total_rss_bytes);
                        let mb = b.cgroup_mem_bytes.unwrap_or(b.total_rss_bytes);
                        ma.cmp(&mb)
                    }
                };
                if sort_desc { ord.reverse() } else { ord }
            });

            let mut row_to_select: Option<i32> = None;
            let mut idx = 0i32;
            for g in &groups {
                if !q.is_empty()
                    && !g.display_name.to_lowercase().contains(&q)
                    && !g.cgroup_path.to_lowercase().contains(&q)
                {
                    continue;
                }
                let row_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                row_box.add_css_class("data-row");

                let sample_p = g
                    .pids
                    .first()
                    .and_then(|pid| proc_lookup.get(pid))
                    .map(|(n, c)| (n.as_str(), c.as_str()));
                let ic_name = icons.icon_for_app(&g.display_name, &g.cgroup_path, sample_p);
                let ic_img = make_icon_image(&ic_name, 22);

                let name = gtk4::Label::new(Some(&g.display_name));
                name.set_halign(gtk4::Align::Start);
                name.set_hexpand(true);
                name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                name.add_css_class("row-title");

                let procs = gtk4::Label::new(Some(&format!("{}", g.pids.len())));
                procs.set_size_request(54, -1);
                procs.set_xalign(1.0);
                procs.add_css_class("muted-label");

                let cpu = gtk4::Label::new(Some(&format!("{:.1}%", g.total_cpu_pct)));
                cpu.set_size_request(70, -1);
                cpu.set_xalign(1.0);
                cpu.add_css_class("mono-cyan");

                let mem_bytes = g.cgroup_mem_bytes.unwrap_or(g.total_rss_bytes);
                let mem_lbl = gtk4::Label::new(Some(&format_bytes(mem_bytes)));
                mem_lbl.set_size_request(92, -1);
                mem_lbl.set_xalign(1.0);
                mem_lbl.add_css_class("mono-violet");

                let gpu_lbl = gtk4::Label::new(Some(&format!("{:.1}%", g.total_gpu_pct)));
                gpu_lbl.set_size_request(68, -1);
                gpu_lbl.set_xalign(1.0);
                gpu_lbl.add_css_class(if g.total_gpu_pct >= 5.0 {
                    "mono-emerald"
                } else {
                    "muted-label"
                });

                let net_lbl = gtk4::Label::new(Some(&format_rate(g.net_bytes_sec)));
                net_lbl.set_size_request(88, -1);
                net_lbl.set_xalign(1.0);
                net_lbl.add_css_class(if g.net_bytes_sec >= 1024.0 {
                    "mono-pink"
                } else {
                    "muted-label"
                });

                let io_lbl = gtk4::Label::new(Some(&format_rate(g.io_bytes_sec)));
                io_lbl.set_size_request(88, -1);
                io_lbl.set_xalign(1.0);
                io_lbl.add_css_class("muted-label");

                row_box.append(&ic_img);
                row_box.append(&name);
                row_box.append(&procs);
                row_box.append(&cpu);
                row_box.append(&mem_lbl);
                row_box.append(&gpu_lbl);
                row_box.append(&net_lbl);
                row_box.append(&io_lbl);

                lb.append(&row_box);
                rk.borrow_mut().push(g.key.clone());
                if sel_key.as_deref() == Some(g.key.as_str()) {
                    row_to_select = Some(idx);
                }
                idx += 1;
            }
            if let Some(i) = row_to_select {
                if let Some(r) = lb.row_at_index(i) {
                    lb.select_row(Some(&r));
                }
            }
            rc();
        })
    };

    *app_sort_trigger.borrow_mut() = Some(update.clone());

    {
        let m = model.clone();
        let rk = row_keys.clone();
        let rc = render_children.clone();
        list_box.connect_row_selected(move |_lb, row_opt| {
            if let Some(r) = row_opt {
                let i = r.index() as usize;
                if let Some(key) = rk.borrow().get(i).cloned() {
                    m.borrow_mut().selected_app_key = Some(key);
                    rc();
                }
            }
        });
    }

    {
        let m = model.clone();
        let upd = update.clone();
        search.connect_search_changed(move |se| {
            m.borrow_mut().app_search = se.text().to_string();
            upd();
        });
    }

    // Signal all PIDs in selected App Group
    for (btn, sig, label) in [
        (&term_btn, libc::SIGTERM, "SIGTERM"),
        (&kill_btn, libc::SIGKILL, "SIGKILL"),
    ] {
        let m = model.clone();
        let sl = status_lbl.clone();
        btn.connect_clicked(move |_| {
            let pids = {
                let mm = m.borrow();
                mm.selected_app_key
                    .as_ref()
                    .and_then(|k| mm.snapshot.app_groups.iter().find(|g| &g.key == k))
                    .map(|g| {
                        let set: HashSet<i32> = g.pids.iter().copied().collect();
                        mm.snapshot
                            .processes
                            .iter()
                            .filter(|p| set.contains(&p.pid))
                            .map(|p| (p.pid, p.start_time))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            };
            if pids.is_empty() {
                sl.set_text("Selecciona primero una aplicación de la lista.");
                return;
            }
            let mut ok = 0;
            for &(pid, start) in &pids {
                if send_signal(pid, start, sig).is_ok() {
                    ok += 1;
                }
            }
            sl.set_text(&format!("{label} enviado a {ok}/{} procesos.", pids.len()));
        });
    }

    PageHandle {
        root: vbox.upcast(),
        update,
    }
}

// ===========================================================================
// PAGE 3: PROCESOS (FULL TASK MANAGER + TREE VIEW + LIVE INSPECTOR)
// ===========================================================================
fn build_processes_page(model: Rc<RefCell<AppModel>>) -> PageHandle {
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    vbox.set_margin_top(16);
    vbox.set_margin_bottom(14);
    vbox.set_margin_start(18);
    vbox.set_margin_end(18);

    vbox.append(&make_page_header(
        "Administrador de Procesos",
        "Lista o árbol de procesos, búsqueda instantánea, inspector smaps_rollup y control de señales/prioridad",
    ));

    // Search + Filter chips + Tree toggle
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let search = gtk4::SearchEntry::new();
    search.set_placeholder_text(Some("Buscar por nombre, PID, usuario, comando o cgroup..."));
    search.set_hexpand(true);
    bar.append(&search);

    let tree_btn = gtk4::ToggleButton::with_label("🌳 Árbol");
    tree_btn.add_css_class("chip-btn");
    bar.append(&tree_btn);
    vbox.append(&bar);

    let chips_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let filter_defs = [
        (ProcFilter::All, "Todos"),
        (ProcFilter::Mine, "Mis procesos"),
        (ProcFilter::HighCpu, "CPU > 1%"),
        (ProcFilter::HighMem, "RAM > 50 MiB"),
        (ProcFilter::StoppedOrZombie, "Pausados / Zombies"),
    ];
    let filter_btns: Rc<RefCell<Vec<(ProcFilter, gtk4::Button)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let filter_trigger: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));

    for (flt, lbl) in filter_defs {
        let b = gtk4::Button::with_label(lbl);
        b.add_css_class("chip-btn");
        if flt == ProcFilter::All {
            b.add_css_class("chip-active");
        }
        let m = model.clone();
        let fbs = filter_btns.clone();
        let trig = filter_trigger.clone();
        b.connect_clicked(move |_| {
            m.borrow_mut().proc_filter = flt;
            for (f, btn) in fbs.borrow().iter() {
                if *f == flt {
                    btn.add_css_class("chip-active");
                } else {
                    btn.remove_css_class("chip-active");
                }
            }
            if let Some(t) = trig.borrow().as_ref() {
                t();
            }
        });
        filter_btns.borrow_mut().push((flt, b.clone()));
        chips_row.append(&b);
    }
    let count_lbl = gtk4::Label::new(Some("0 procesos"));
    count_lbl.add_css_class("muted-label");
    count_lbl.set_hexpand(true);
    count_lbl.set_halign(gtk4::Align::End);
    chips_row.append(&count_lbl);
    vbox.append(&chips_row);

    // Quick Sort Chips for Processes (RAM, CPU, GPU, Internet, Disco, Nombre)
    let proc_sort_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let ps_lbl = gtk4::Label::new(Some("Ordenar por:"));
    ps_lbl.add_css_class("muted-label");
    proc_sort_row.append(&ps_lbl);

    let proc_sort_btns: Rc<RefCell<Vec<(SortCol, String, gtk4::Button)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let refresh_proc_sort_chips = {
        let m = model.clone();
        let btns = proc_sort_btns.clone();
        Rc::new(move || {
            let (cur, desc) = {
                let mm = m.borrow();
                (mm.sort_col, mm.sort_desc)
            };
            for (c, base, b) in btns.borrow().iter() {
                if *c == cur {
                    b.add_css_class("chip-active");
                    b.set_label(&format!("{} {}", base, if desc { "▼" } else { "▲" }));
                } else {
                    b.remove_css_class("chip-active");
                    b.set_label(base);
                }
            }
        })
    };

    for (col, label) in [
        (SortCol::Cpu, "CPU"),
        (SortCol::Mem, "RAM"),
        (SortCol::Gpu, "GPU"),
        (SortCol::Net, "Internet"),
        (SortCol::Io, "Disco"),
        (SortCol::Name, "Nombre"),
    ] {
        let b = gtk4::Button::with_label(label);
        b.add_css_class("chip-btn");
        let m = model.clone();
        let rc = refresh_proc_sort_chips.clone();
        let trig = filter_trigger.clone();
        b.connect_clicked(move |_| {
            {
                let mut mm = m.borrow_mut();
                if mm.sort_col == col {
                    mm.sort_desc = !mm.sort_desc;
                } else {
                    mm.sort_col = col;
                    mm.sort_desc = col != SortCol::Name;
                }
            }
            rc();
            if let Some(t) = trig.borrow().as_ref() {
                t();
            }
        });
        proc_sort_btns
            .borrow_mut()
            .push((col, label.to_string(), b.clone()));
        proc_sort_row.append(&b);
    }
    refresh_proc_sort_chips();
    vbox.append(&proc_sort_row);

    // Sortable Column Headers
    let sort_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    sort_row.add_css_class("table-header");
    let sort_defs = [
        (SortCol::Name, "Proceso", 0, true),
        (SortCol::Pid, "PID", 58, false),
        (SortCol::Cpu, "CPU %", 64, false),
        (SortCol::Mem, "RAM", 84, false),
        (SortCol::Gpu, "GPU %", 62, false),
        (SortCol::Net, "Internet", 82, false),
        (SortCol::Io, "Disco", 78, false),
        (SortCol::Nice, "Nice", 44, false),
        (SortCol::User, "Usuario", 70, false),
    ];
    for (col, title, min_w, expand) in sort_defs {
        let b = gtk4::Button::with_label(title);
        b.add_css_class("sort-hdr-btn");
        if expand {
            b.set_hexpand(true);
        } else {
            b.set_size_request(min_w, -1);
        }
        let m = model.clone();
        let rc = refresh_proc_sort_chips.clone();
        let trig = filter_trigger.clone();
        b.connect_clicked(move |_| {
            {
                let mut mm = m.borrow_mut();
                if mm.sort_col == col {
                    mm.sort_desc = !mm.sort_desc;
                } else {
                    mm.sort_col = col;
                    mm.sort_desc = matches!(
                        col,
                        SortCol::Cpu | SortCol::Mem | SortCol::Gpu | SortCol::Net | SortCol::Io
                    );
                }
            }
            rc();
            if let Some(t) = trig.borrow().as_ref() {
                t();
            }
        });
        sort_row.append(&b);
    }
    vbox.append(&sort_row);

    // Paned: Process List + Bottom Live Inspector & Controls
    let paned = gtk4::Paned::new(gtk4::Orientation::Vertical);
    paned.set_vexpand(true);
    paned.set_position(340);

    let list_box = gtk4::ListBox::new();
    list_box.add_css_class("glass-list");
    list_box.set_selection_mode(gtk4::SelectionMode::Single);
    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .child(&list_box)
        .build();
    paned.set_start_child(Some(&scroll));

    // Process Inspector + Control Bar
    let insp_card = make_glass_card("Inspector de Proceso");
    let action_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let b_term = gtk4::Button::with_label("Terminar");
    b_term.add_css_class("chip-btn");
    let b_kill = gtk4::Button::with_label("Matar (SIGKILL)");
    b_kill.add_css_class("danger-chip");
    let b_stop = gtk4::Button::with_label("Pausar");
    b_stop.add_css_class("chip-btn");
    let b_cont = gtk4::Button::with_label("Reanudar");
    b_cont.add_css_class("chip-btn");
    let b_nice_hi = gtk4::Button::with_label("Prioridad +");
    b_nice_hi.add_css_class("chip-btn");
    let b_nice_lo = gtk4::Button::with_label("Prioridad -");
    b_nice_lo.add_css_class("chip-btn");
    let action_msg = gtk4::Label::new(Some(""));
    action_msg.add_css_class("mono-cyan");
    action_msg.set_hexpand(true);
    action_msg.set_halign(gtk4::Align::End);

    for b in [&b_term, &b_kill, &b_stop, &b_cont, &b_nice_hi, &b_nice_lo] {
        action_bar.append(b);
    }
    action_bar.append(&action_msg);
    insp_card.append(&action_bar);

    let insp_header_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let insp_icon = gtk4::Image::from_icon_name("application-x-executable");
    insp_icon.set_pixel_size(26);
    insp_icon.set_valign(gtk4::Align::Center);
    insp_icon.set_visible(false);

    let insp_mem = gtk4::Label::new(Some("Selecciona un proceso arriba para ver su mapa de memoria (PSS/Private_Dirty), rutas y comando."));
    insp_mem.add_css_class("mono-violet");
    insp_mem.set_halign(gtk4::Align::Start);
    insp_mem.set_hexpand(true);
    insp_mem.set_selectable(true);
    insp_header_row.append(&insp_icon);
    insp_header_row.append(&insp_mem);

    let insp_paths = gtk4::Label::new(Some(""));
    insp_paths.add_css_class("muted-label");
    insp_paths.set_halign(gtk4::Align::Start);
    insp_paths.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    insp_paths.set_selectable(true);

    let insp_cmd = gtk4::Label::new(Some(""));
    insp_cmd.add_css_class("muted-label");
    insp_cmd.set_halign(gtk4::Align::Start);
    insp_cmd.set_wrap(true);
    insp_cmd.set_selectable(true);

    let insp_scroll_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    insp_scroll_box.append(&insp_header_row);
    insp_scroll_box.append(&insp_paths);
    insp_scroll_box.append(&insp_cmd);
    let insp_scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .child(&insp_scroll_box)
        .build();
    insp_card.append(&insp_scroll);
    paned.set_end_child(Some(&insp_card));

    vbox.append(&paned);

    let refresh_inspector: Rc<dyn Fn()> = {
        let m = model.clone();
        let iic = insp_icon.clone();
        let im = insp_mem.clone();
        let ip = insp_paths.clone();
        let ic = insp_cmd.clone();
        Rc::new(move || {
            let sel = m.borrow().selected_pid;
            let Some((pid, start)) = sel else {
                iic.set_visible(false);
                im.set_text("Selecciona un proceso arriba para ver su desglose smaps_rollup, FDs y comando.");
                ip.set_text("");
                ic.set_text("");
                return;
            };
            let (proc_snap, icons) = {
                let mm = m.borrow();
                (
                    mm.snapshot
                        .processes
                        .iter()
                        .find(|p| p.pid == pid && p.start_time == start)
                        .cloned(),
                    mm.icons.clone(),
                )
            };
            // Gone from the snapshot: do not show another process that got the same PID
            let detail = proc_snap.as_ref().and_then(|_| inspect_process(pid));
            if let Some(ref p) = proc_snap {
                let ic_name = icons.icon_for_process(&p.name, &p.cmdline, &p.cgroup_app);
                if std::path::Path::new(&ic_name).is_file() {
                    iic.set_from_file(Some(&ic_name));
                } else {
                    iic.set_icon_name(Some(&ic_name));
                }
                iic.set_visible(true);
            } else {
                iic.set_visible(false);
            }
            if let Some(d) = detail {
                let extra = proc_snap
                    .map(|p| {
                        format!(
                            "{} (PID {}, PPID {}, {}, {} hilos, Nice {})",
                            p.name,
                            p.pid,
                            p.ppid,
                            state_label(p.state),
                            p.threads,
                            p.nice
                        )
                    })
                    .unwrap_or_else(|| format!("PID {pid}"));
                im.set_text(&format!(
                    "{extra}\nRAM Real -> RSS: {} · PSS: {} · Privada (Dirty): {} · Compartida: {} · Swap: {} · FDs abiertos: {}",
                    format_bytes(d.rss_kb * 1024),
                    format_bytes(d.pss_kb * 1024),
                    format_bytes(d.private_dirty_kb * 1024),
                    format_bytes(d.shared_kb * 1024),
                    format_bytes(d.swap_kb * 1024),
                    d.open_fds
                ));
                ip.set_text(&format!(
                    "Binario: {}  |  CWD: {}  |  I/O total: R {} / W {}  |  CGroup: {}",
                    d.exe_path,
                    d.cwd_path,
                    format_bytes(d.io_read_total),
                    format_bytes(d.io_write_total),
                    d.cgroup
                ));
                ic.set_text(&format!("Comando: {}", d.cmdline));
            } else {
                im.set_text(&format!("El proceso PID {pid} ya terminó."));
                ip.set_text("");
                ic.set_text("");
            }
        })
    };

    let visible_pids: Rc<RefCell<Vec<(i32, u64)>>> = Rc::new(RefCell::new(Vec::new()));

    let update: Rc<dyn Fn()> = {
        let m = model.clone();
        let lb = list_box.clone();
        let vp = visible_pids.clone();
        let cl = count_lbl.clone();
        let ri = refresh_inspector.clone();
        Rc::new(move || {
            while let Some(c) = lb.first_child() {
                lb.remove(&c);
            }
            vp.borrow_mut().clear();

            let (q, flt, tree, col, desc, sel_pid, my_uid, procs) = {
                let mm = m.borrow();
                (
                    mm.proc_search.to_lowercase(),
                    mm.proc_filter,
                    mm.proc_tree,
                    mm.sort_col,
                    mm.sort_desc,
                    mm.selected_pid,
                    mm.snapshot.my_uid,
                    mm.snapshot.processes.clone(),
                )
            };

            let mut filtered: Vec<ProcessInfo> = procs
                .into_iter()
                .filter(|p| {
                    let ok_flt = match flt {
                        ProcFilter::All => true,
                        ProcFilter::Mine => p.uid == my_uid,
                        ProcFilter::HighCpu => p.cpu_pct >= 1.0,
                        ProcFilter::HighMem => p.rss_bytes >= 50 * 1024 * 1024,
                        ProcFilter::StoppedOrZombie => matches!(p.state, 'T' | 't' | 'Z'),
                    };
                    if !ok_flt {
                        return false;
                    }
                    if q.is_empty() {
                        return true;
                    }
                    p.name.to_lowercase().contains(&q)
                        || p.pid.to_string().contains(&q)
                        || p.user.to_lowercase().contains(&q)
                        || p.cmdline.to_lowercase().contains(&q)
                        || p.cgroup_app.to_lowercase().contains(&q)
                })
                .collect();

            filtered.sort_by(|a, b| {
                let ord = match col {
                    SortCol::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                    SortCol::Pid => a.pid.cmp(&b.pid),
                    SortCol::Cpu => a
                        .cpu_pct
                        .partial_cmp(&b.cpu_pct)
                        .unwrap_or(std::cmp::Ordering::Equal),
                    SortCol::Mem => a.rss_bytes.cmp(&b.rss_bytes),
                    SortCol::Gpu => a
                        .gpu_pct
                        .partial_cmp(&b.gpu_pct)
                        .unwrap_or(std::cmp::Ordering::Equal),
                    SortCol::Net => a
                        .net_bytes_sec
                        .partial_cmp(&b.net_bytes_sec)
                        .unwrap_or(std::cmp::Ordering::Equal),
                    SortCol::Io => (a.io_read_sec + a.io_write_sec)
                        .partial_cmp(&(b.io_read_sec + b.io_write_sec))
                        .unwrap_or(std::cmp::Ordering::Equal),
                    SortCol::Nice => a.nice.cmp(&b.nice),
                    SortCol::User => a.user.cmp(&b.user),
                };
                if desc { ord.reverse() } else { ord }
            });

            // Build flat or tree display order
            let display_rows: Vec<(String, ProcessInfo)> = if tree && q.is_empty() {
                build_process_tree_order(&filtered)
            } else {
                filtered
                    .into_iter()
                    .map(|p| (String::new(), p))
                    .collect()
            };

            cl.set_text(&format!("{} procesos", display_rows.len()));

            let icons = m.borrow().icons.clone();
            let mut row_to_select: Option<i32> = None;
            for (idx, (prefix, p)) in display_rows.iter().enumerate() {
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
                row.add_css_class("data-row");

                let ic_name = icons.icon_for_process(&p.name, &p.cmdline, &p.cgroup_app);
                let ic_img = make_icon_image(&ic_name, 18);

                let title_str = if prefix.is_empty() {
                    format!("{}  [{}]", p.name, p.state)
                } else {
                    format!("{}{}  [{}]", prefix, p.name, p.state)
                };
                let name_l = gtk4::Label::new(Some(&title_str));
                name_l.set_halign(gtk4::Align::Start);
                name_l.set_hexpand(true);
                name_l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                name_l.add_css_class("row-title");

                let pid_l = gtk4::Label::new(Some(&p.pid.to_string()));
                pid_l.set_size_request(58, -1);
                pid_l.set_xalign(1.0);
                pid_l.add_css_class("muted-label");

                let cpu_l = gtk4::Label::new(Some(&format!("{:.1}%", p.cpu_pct)));
                cpu_l.set_size_request(64, -1);
                cpu_l.set_xalign(1.0);
                cpu_l.add_css_class(if p.cpu_pct >= 20.0 {
                    "mono-pink"
                } else {
                    "mono-cyan"
                });

                let ram_l = gtk4::Label::new(Some(&format_bytes(p.rss_bytes)));
                ram_l.set_size_request(84, -1);
                ram_l.set_xalign(1.0);
                ram_l.add_css_class("mono-violet");

                let gpu_l = gtk4::Label::new(Some(&format!("{:.1}%", p.gpu_pct)));
                gpu_l.set_size_request(62, -1);
                gpu_l.set_xalign(1.0);
                gpu_l.add_css_class(if p.gpu_pct >= 5.0 {
                    "mono-emerald"
                } else {
                    "muted-label"
                });

                let net_l = gtk4::Label::new(Some(&format_rate(p.net_bytes_sec)));
                net_l.set_size_request(82, -1);
                net_l.set_xalign(1.0);
                net_l.add_css_class(if p.net_bytes_sec >= 1024.0 {
                    "mono-pink"
                } else {
                    "muted-label"
                });

                let io_l = gtk4::Label::new(Some(&format_rate(p.io_read_sec + p.io_write_sec)));
                io_l.set_size_request(78, -1);
                io_l.set_xalign(1.0);
                io_l.add_css_class("muted-label");

                let nice_l = gtk4::Label::new(Some(&p.nice.to_string()));
                nice_l.set_size_request(44, -1);
                nice_l.set_xalign(1.0);
                nice_l.add_css_class("muted-label");

                let usr_l = gtk4::Label::new(Some(&p.user));
                usr_l.set_size_request(70, -1);
                usr_l.set_xalign(1.0);
                usr_l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                usr_l.add_css_class("muted-label");

                row.append(&ic_img);
                row.append(&name_l);
                row.append(&pid_l);
                row.append(&cpu_l);
                row.append(&ram_l);
                row.append(&gpu_l);
                row.append(&net_l);
                row.append(&io_l);
                row.append(&nice_l);
                row.append(&usr_l);

                lb.append(&row);
                vp.borrow_mut().push((p.pid, p.start_time));
                if sel_pid == Some((p.pid, p.start_time)) {
                    row_to_select = Some(idx as i32);
                }
            }

            match row_to_select.and_then(|i| lb.row_at_index(i)) {
                // Selecting the row already refreshes the inspector
                Some(r) => lb.select_row(Some(&r)),
                None => ri(),
            }
        })
    };

    *filter_trigger.borrow_mut() = Some(update.clone());

    {
        let m = model.clone();
        let vp = visible_pids.clone();
        let ri = refresh_inspector.clone();
        list_box.connect_row_selected(move |_lb, row_opt| {
            if let Some(r) = row_opt {
                let i = r.index() as usize;
                let id = vp.borrow().get(i).copied();
                if id.is_some() {
                    m.borrow_mut().selected_pid = id;
                    ri();
                }
            }
        });
    }

    {
        let m = model.clone();
        let upd = update.clone();
        search.connect_search_changed(move |se| {
            m.borrow_mut().proc_search = se.text().to_string();
            upd();
        });
    }

    {
        let m = model.clone();
        let upd = update.clone();
        tree_btn.connect_toggled(move |tb| {
            m.borrow_mut().proc_tree = tb.is_active();
            if tb.is_active() {
                tb.add_css_class("chip-active");
            } else {
                tb.remove_css_class("chip-active");
            }
            upd();
        });
    }

    // Wire signal buttons
    for (btn, sig, name) in [
        (&b_term, libc::SIGTERM, "SIGTERM"),
        (&b_kill, libc::SIGKILL, "SIGKILL"),
        (&b_stop, libc::SIGSTOP, "SIGSTOP"),
        (&b_cont, libc::SIGCONT, "SIGCONT"),
    ] {
        let m = model.clone();
        let am = action_msg.clone();
        btn.connect_clicked(move |_| {
            let Some((pid, start)) = m.borrow().selected_pid else {
                am.set_text("Selecciona un proceso primero.");
                return;
            };
            match send_signal(pid, start, sig) {
                Ok(()) => am.set_text(&format!("{name} enviado a PID {pid}")),
                Err(e) => am.set_text(&format!("Error: {e}")),
            }
        });
    }

    // Wire priority buttons (nice -5 = higher priority, nice +5 = lower priority)
    for (btn, delta) in [(&b_nice_hi, -5i32), (&b_nice_lo, 5i32)] {
        let m = model.clone();
        let am = action_msg.clone();
        btn.connect_clicked(move |_| {
            let Some((pid, start)) = m.borrow().selected_pid else {
                am.set_text("Selecciona un proceso primero.");
                return;
            };
            match adjust_process_nice(pid, start, delta) {
                Ok(nice) => am.set_text(&format!("Prioridad de PID {pid} cambiada a nice {nice}")),
                Err(e) => am.set_text(&format!("No se pudo cambiar la prioridad (subirla requiere root): {e}")),
            }
        });
    }

    PageHandle {
        root: vbox.upcast(),
        update,
    }
}

fn build_process_tree_order(procs: &[ProcessInfo]) -> Vec<(String, ProcessInfo)> {
    let by_pid: HashMap<i32, &ProcessInfo> = procs.iter().map(|p| (p.pid, p)).collect();
    let mut children: HashMap<i32, Vec<i32>> = HashMap::new();
    let mut roots = Vec::new();
    for p in procs {
        if p.ppid != p.pid && by_pid.contains_key(&p.ppid) {
            children.entry(p.ppid).or_default().push(p.pid);
        } else {
            roots.push(p.pid);
        }
    }
    let mut out = Vec::with_capacity(procs.len());
    let mut visited = HashSet::new();
    fn dfs(
        pid: i32,
        depth: usize,
        is_last: bool,
        by_pid: &HashMap<i32, &ProcessInfo>,
        children: &HashMap<i32, Vec<i32>>,
        visited: &mut HashSet<i32>,
        out: &mut Vec<(String, ProcessInfo)>,
    ) {
        if !visited.insert(pid) {
            return;
        }
        let Some(&p) = by_pid.get(&pid) else { return };
        let prefix = if depth == 0 {
            String::new()
        } else {
            format!("{}{} ", "   ".repeat(depth - 1), if is_last { "└─" } else { "├─" })
        };
        out.push((prefix, p.clone()));
        if let Some(kids) = children.get(&pid) {
            let n = kids.len();
            for (i, &k) in kids.iter().enumerate() {
                dfs(k, depth + 1, i + 1 == n, by_pid, children, visited, out);
            }
        }
    }
    for &r in &roots {
        dfs(r, 0, true, &by_pid, &children, &mut visited, &mut out);
    }
    out
}

// ===========================================================================
// PAGE 4: RENDIMIENTO (DEEP CHARTS: PER-CORE CPU, ZRAM, GPU, NET, DISKS)
// ===========================================================================
fn build_performance_page(model: Rc<RefCell<AppModel>>) -> PageHandle {
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
    vbox.set_margin_top(16);
    vbox.set_margin_bottom(18);
    vbox.set_margin_start(18);
    vbox.set_margin_end(18);

    vbox.append(&make_page_header(
        "Rendimiento Detallado",
        "Núcleos de CPU, compresión ZRAM real, GPU Intel, interfaces de red y discos I/O",
    ));

    // CPU Per-Core card
    let cpu_card = make_glass_card("Procesador por núcleo");
    let cpu_model_lbl = gtk4::Label::new(Some(""));
    cpu_model_lbl.add_css_class("muted-label");
    cpu_model_lbl.set_halign(gtk4::Align::Start);
    cpu_card.append(&cpu_model_lbl);

    let cpu_big_chart = gtk4::DrawingArea::new();
    cpu_big_chart.set_content_height(155);
    cpu_big_chart.set_hexpand(true);
    {
        let m = model.clone();
        cpu_big_chart.set_draw_func(move |_a, cr, w, h| {
            let mm = m.borrow();
            draw_area_chart(
                cr,
                w as f64,
                h as f64,
                &mm.history().cpu,
                (0.22, 0.74, 0.97),
                Some((&mm.history().cpu_sys, (0.96, 0.45, 0.71))),
                Some(100.0),
                Some("100%"),
            );
        });
    }
    cpu_card.append(&cpu_big_chart);

    let cores_grid = gtk4::Grid::new();
    cores_grid.set_column_spacing(10);
    cores_grid.set_row_spacing(6);
    cores_grid.set_column_homogeneous(true);
    cpu_card.append(&cores_grid);
    vbox.append(&cpu_card);

    // RAM + ZRAM & GPU side by side
    let mid_grid = gtk4::Grid::new();
    mid_grid.set_column_spacing(12);
    mid_grid.set_column_homogeneous(true);

    let mem_card = make_glass_card("Memoria, Caché y ZRAM");
    let mem_chart = gtk4::DrawingArea::new();
    mem_chart.set_content_height(130);
    mem_chart.set_hexpand(true);
    {
        let m = model.clone();
        mem_chart.set_draw_func(move |_a, cr, w, h| {
            let mm = m.borrow();
            draw_area_chart(
                cr,
                w as f64,
                h as f64,
                &mm.history().mem,
                (0.75, 0.52, 0.99),
                Some((&mm.history().swap, (0.98, 0.75, 0.14))),
                Some(100.0),
                Some("100%"),
            );
        });
    }
    let mem_details = gtk4::Label::new(Some(""));
    mem_details.add_css_class("muted-label");
    mem_details.set_halign(gtk4::Align::Start);
    mem_details.set_wrap(true);
    mem_card.append(&mem_chart);
    mem_card.append(&mem_details);
    mid_grid.attach(&mem_card, 0, 0, 1, 1);

    let gpu_card = make_glass_card("GPU (Actividad y Frecuencia)");
    let gpu_chart = gtk4::DrawingArea::new();
    gpu_chart.set_content_height(130);
    gpu_chart.set_hexpand(true);
    {
        let m = model.clone();
        gpu_chart.set_draw_func(move |_a, cr, w, h| {
            let mm = m.borrow();
            draw_area_chart(
                cr,
                w as f64,
                h as f64,
                &mm.history().gpu,
                (0.20, 0.83, 0.60),
                None,
                Some(100.0),
                Some("100%"),
            );
        });
    }
    let gpu_details = gtk4::Label::new(Some(""));
    gpu_details.add_css_class("muted-label");
    gpu_details.set_halign(gtk4::Align::Start);
    gpu_details.set_wrap(true);
    gpu_card.append(&gpu_chart);
    gpu_card.append(&gpu_details);
    mid_grid.attach(&gpu_card, 1, 0, 1, 1);
    vbox.append(&mid_grid);

    // Network interfaces & Disks I/O side by side
    let bot_grid = gtk4::Grid::new();
    bot_grid.set_column_spacing(12);
    bot_grid.set_column_homogeneous(true);

    let net_card = make_glass_card("Interfaces de Red");
    let net_list = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    net_card.append(&net_list);
    bot_grid.attach(&net_card, 0, 0, 1, 1);

    let disk_card = make_glass_card("Actividad de Discos (I/O)");
    let disk_list = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    disk_card.append(&disk_list);
    bot_grid.attach(&disk_card, 1, 0, 1, 1);
    vbox.append(&bot_grid);

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .hexpand(true)
        .child(&vbox)
        .build();

    let update: Rc<dyn Fn()> = Rc::new(move || {
        let mm = model.borrow();
        let s = &mm.snapshot;

        cpu_model_lbl.set_text(&format!(
            "{}  ·  Total {:.1}% (Usuario {:.1}% · Sistema {:.1}% · IOWait {:.1}%)  ·  {:.0} MHz",
            s.cpu.model,
            s.cpu.total_pct,
            s.cpu.user_pct,
            s.cpu.sys_pct,
            s.cpu.iowait_pct,
            s.cpu.avg_freq_mhz
        ));
        cpu_big_chart.queue_draw();
        mem_chart.queue_draw();
        gpu_chart.queue_draw();

        // Rebuild per-core bars
        while let Some(c) = cores_grid.first_child() {
            cores_grid.remove(&c);
        }
        let cols = 4;
        for (i, core) in s.cpu.cores.iter().enumerate() {
            let row = make_kv_bar_row(
                &format!("Núcleo {} ({:.0} MHz)", core.id, core.freq_mhz),
                &format!("{:.0}%", core.usage_pct),
                (core.usage_pct / 100.0).clamp(0.0, 1.0),
                if core.usage_pct > 75.0 {
                    "bar-pink"
                } else {
                    "bar-cyan"
                },
            );
            cores_grid.attach(&row, (i % cols) as i32, (i / cols) as i32, 1, 1);
        }

        let zram_txt = if s.mem.zram.present {
            format!(
                "\nZRAM activo: {} originales comprimidos en {} (ratio {:.2}×)",
                format_bytes(s.mem.zram.orig_bytes),
                format_bytes(s.mem.zram.compr_bytes),
                s.mem.zram.ratio
            )
        } else {
            String::new()
        };
        mem_details.set_text(&format!(
            "Usada: {} / {} ({:.1}%)  ·  Disponible: {}\nCaché: {}  ·  Buffers: {}  ·  Swap: {} / {}{}",
            format_bytes(s.mem.used_bytes),
            format_bytes(s.mem.total_bytes),
            s.mem.used_pct,
            format_bytes(s.mem.available_bytes),
            format_bytes(s.mem.cached_bytes),
            format_bytes(s.mem.buffers_bytes),
            format_bytes(s.mem.swap_used_bytes),
            format_bytes(s.mem.swap_total_bytes),
            zram_txt
        ));

        if s.gpu.available {
            gpu_details.set_text(&format!(
                "{}\nActividad: {:.1}%  ·  Frecuencia: {} MHz (mín {} · máx {} MHz)",
                s.gpu.name,
                s.gpu.busy_pct,
                s.gpu.cur_freq_mhz,
                s.gpu.min_freq_mhz,
                s.gpu.max_freq_mhz
            ));
        } else {
            gpu_details.set_text("No se detectó telemetría sysfs de GPU.");
        }

        clear_box(&net_list);
        for n in &s.net_ifaces {
            let r = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            let left = gtk4::Label::new(Some(&format!(
                "{} [{}]{}",
                n.name,
                n.state,
                if n.ipv4.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", n.ipv4)
                }
            )));
            left.set_halign(gtk4::Align::Start);
            left.set_hexpand(true);
            left.add_css_class("row-title");
            let right = gtk4::Label::new(Some(&format!(
                "↓ {}  ↑ {}  (Tot ↓ {} / ↑ {})",
                format_rate(n.rx_bytes_sec),
                format_rate(n.tx_bytes_sec),
                format_bytes(n.rx_total),
                format_bytes(n.tx_total)
            )));
            right.add_css_class("mono-cyan");
            r.append(&left);
            r.append(&right);
            net_list.append(&r);
        }

        clear_box(&disk_list);
        for d in &s.disks {
            let r = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            let left = gtk4::Label::new(Some(&format!("/dev/{}", d.name)));
            left.set_halign(gtk4::Align::Start);
            left.set_hexpand(true);
            left.add_css_class("row-title");
            let right = gtk4::Label::new(Some(&format!(
                "R {}  W {}  ·  {:.0} IOPS",
                format_rate(d.read_bytes_sec),
                format_rate(d.write_bytes_sec),
                d.iops
            )));
            right.add_css_class("mono-violet");
            r.append(&left);
            r.append(&right);
            disk_list.append(&r);
        }
    });

    PageHandle {
        root: scroll.upcast(),
        update,
    }
}

// ===========================================================================
// PAGE 5: SENSORES, ENERGÍA Y DISCOS
// ===========================================================================
fn build_sensors_page(model: Rc<RefCell<AppModel>>) -> PageHandle {
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
    vbox.set_margin_top(16);
    vbox.set_margin_bottom(18);
    vbox.set_margin_start(18);
    vbox.set_margin_end(18);

    vbox.append(&make_page_header(
        "Sensores, Batería y Almacenamiento",
        "Temperaturas hwmon en vivo, ventiladores RPM, salud de batería y espacio en particiones",
    ));

    let temp_chart_card = make_glass_card("Historial de Temperatura CPU");
    let temp_chart = gtk4::DrawingArea::new();
    temp_chart.set_content_height(112);
    temp_chart.set_hexpand(true);
    {
        let m = model.clone();
        temp_chart.set_draw_func(move |_a, cr, w, h| {
            let mm = m.borrow();
            draw_area_chart(
                cr,
                w as f64,
                h as f64,
                &mm.history().temp,
                (0.98, 0.57, 0.24),
                None,
                Some(105.0),
                Some("105°C"),
            );
        });
    }
    temp_chart_card.append(&temp_chart);
    vbox.append(&temp_chart_card);

    let mid = gtk4::Grid::new();
    mid.set_column_spacing(12);
    mid.set_column_homogeneous(true);

    let sensors_card = make_glass_card("Sensores de Hardware (hwmon)");
    let sensors_list = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    sensors_card.append(&sensors_list);
    mid.attach(&sensors_card, 0, 0, 1, 1);

    let bat_card = make_glass_card("Batería y Energía");
    let bat_list = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    bat_card.append(&bat_list);
    mid.attach(&bat_card, 1, 0, 1, 1);
    vbox.append(&mid);

    let mounts_card = make_glass_card("Discos y Particiones Montadas");
    let mounts_list = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    mounts_card.append(&mounts_list);
    vbox.append(&mounts_card);

    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .hexpand(true)
        .child(&vbox)
        .build();

    let update: Rc<dyn Fn()> = Rc::new(move || {
        let mm = model.borrow();
        let s = &mm.snapshot;
        temp_chart.queue_draw();

        clear_box(&sensors_list);
        for r in &s.sensors {
            match r.kind {
                SensorKind::Temp { celsius, crit } => {
                    let ceiling = crit.unwrap_or(100.0).max(50.0);
                    let frac = (celsius / ceiling).clamp(0.0, 1.0);
                    let cls = if celsius >= 80.0 {
                        "bar-pink"
                    } else if celsius >= 62.0 {
                        "bar-amber"
                    } else {
                        "bar-cyan"
                    };
                    let val = if let Some(c) = crit {
                        format!("{celsius:.1}°C / {c:.0}°C")
                    } else {
                        format!("{celsius:.1}°C")
                    };
                    sensors_list.append(&make_kv_bar_row(
                        &format!("{} · {}", r.chip, r.label),
                        &val,
                        frac,
                        cls,
                    ));
                }
                SensorKind::Fan { rpm, max_rpm } => {
                    let ceiling = max_rpm.unwrap_or(5500).max(1000) as f64;
                    let frac = (rpm as f64 / ceiling).clamp(0.0, 1.0);
                    sensors_list.append(&make_kv_bar_row(
                        &format!("🌀 {} · {}", r.chip, r.label),
                        &format!("{rpm} RPM"),
                        frac,
                        "bar-emerald",
                    ));
                }
                SensorKind::Power { watts } => {
                    sensors_list.append(&make_kv_bar_row(
                        &format!("⚡ {} · {}", r.chip, r.label),
                        &format!("{watts:.2} W"),
                        (watts / 65.0).clamp(0.0, 1.0),
                        "bar-amber",
                    ));
                }
            }
        }

        clear_box(&bat_list);
        if s.battery.present {
            let b = &s.battery;
            bat_list.append(&make_kv_bar_row(
                &format!("Carga actual ({})", b.status),
                &format!("{}%", b.capacity_pct),
                b.capacity_pct as f64 / 100.0,
                "bar-emerald",
            ));
            bat_list.append(&make_kv_bar_row(
                "Salud de batería (capacidad real vs diseño)",
                &format!("{:.1}%", b.health_pct),
                b.health_pct / 100.0,
                "bar-cyan",
            ));
            let info = gtk4::Label::new(Some(&format!(
                "Potencia: {:.2} W  ·  Voltaje: {:.2} V  ·  Corriente: {:.2} A\nCiclos de carga: {}  ·  Modelo: {}",
                b.power_watts, b.voltage_v, b.current_a, b.cycles, b.model
            )));
            info.add_css_class("muted-label");
            info.set_halign(gtk4::Align::Start);
            info.set_wrap(true);
            bat_list.append(&info);
        } else {
            let l = gtk4::Label::new(Some("Sin batería detectada (equipo de escritorio / AC)."));
            l.add_css_class("muted-label");
            l.set_halign(gtk4::Align::Start);
            bat_list.append(&l);
        }

        clear_box(&mounts_list);
        for mp in &s.mounts {
            let cls = if mp.used_pct >= 90.0 {
                "bar-pink"
            } else if mp.used_pct >= 75.0 {
                "bar-amber"
            } else {
                "bar-violet"
            };
            mounts_list.append(&make_kv_bar_row(
                &format!("{}  ({} · {})", mp.mount_point, mp.device, mp.fs_type),
                &format!(
                    "{} / {} ({:.1}% · {} libre)",
                    format_bytes(mp.used_bytes),
                    format_bytes(mp.total_bytes),
                    mp.used_pct,
                    format_bytes(mp.avail_bytes)
                ),
                mp.used_pct / 100.0,
                cls,
            ));
        }
    });

    PageHandle {
        root: scroll.upcast(),
        update,
    }
}

// ===========================================================================
// PAGE 6: SERVICIOS SYSTEMD (USER + SYSTEM + JOURNALCTL LOGS)
// ===========================================================================
struct ServicesHandle {
    root: gtk4::Widget,
    update: Rc<dyn Fn(bool)>,
}

fn build_services_page(model: Rc<RefCell<AppModel>>) -> ServicesHandle {
    let vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    vbox.set_margin_top(16);
    vbox.set_margin_bottom(14);
    vbox.set_margin_start(18);
    vbox.set_margin_end(18);

    vbox.append(&make_page_header(
        "Servicios systemd",
        "Controla servicios de usuario (incluido miau-shell.service) y consulta logs de journalctl al instante",
    ));

    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let search = gtk4::SearchEntry::new();
    search.set_placeholder_text(Some("Buscar servicio (miau-shell, pipewire, kwin...)"));
    search.set_hexpand(true);
    let user_btn = gtk4::Button::with_label("Usuario (--user)");
    user_btn.add_css_class("chip-btn");
    user_btn.add_css_class("chip-active");
    let sys_btn = gtk4::Button::with_label("Sistema");
    sys_btn.add_css_class("chip-btn");
    let reload_btn = gtk4::Button::with_label("↻ Actualizar");
    reload_btn.add_css_class("chip-btn");
    bar.append(&search);
    bar.append(&user_btn);
    bar.append(&sys_btn);
    bar.append(&reload_btn);
    vbox.append(&bar);

    let act_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let b_start = gtk4::Button::with_label("▶ Iniciar");
    b_start.add_css_class("chip-btn");
    let b_restart = gtk4::Button::with_label("↻ Reiniciar");
    b_restart.add_css_class("chip-btn");
    let b_stop = gtk4::Button::with_label("■ Detener");
    b_stop.add_css_class("danger-chip");
    let svc_msg = gtk4::Label::new(Some(""));
    svc_msg.add_css_class("mono-cyan");
    svc_msg.set_hexpand(true);
    svc_msg.set_halign(gtk4::Align::End);
    act_bar.append(&b_start);
    act_bar.append(&b_restart);
    act_bar.append(&b_stop);
    act_bar.append(&svc_msg);
    vbox.append(&act_bar);

    let paned = gtk4::Paned::new(gtk4::Orientation::Vertical);
    paned.set_vexpand(true);
    paned.set_position(330);

    let list_box = gtk4::ListBox::new();
    list_box.add_css_class("glass-list");
    list_box.set_selection_mode(gtk4::SelectionMode::Single);
    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .vexpand(true)
        .child(&list_box)
        .build();
    paned.set_start_child(Some(&scroll));

    let log_card = make_glass_card("Registros recientes (journalctl)");
    let log_view = gtk4::TextView::new();
    log_view.set_editable(false);
    log_view.set_monospace(true);
    log_view.set_wrap_mode(gtk4::WrapMode::WordChar);
    log_view.add_css_class("log-view");
    let log_scroll = gtk4::ScrolledWindow::builder()
        .vexpand(true)
        .child(&log_view)
        .build();
    log_card.append(&log_scroll);
    paned.set_end_child(Some(&log_card));
    vbox.append(&paned);

    let visible_units: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    // True while the list restores its own selection, so logs are not reloaded on every keystroke
    let restoring_sel = Rc::new(Cell::new(false));
    // Shown when the next reload finishes (result of start / restart / stop)
    let after_load_msg: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
    let log_gen = Rc::new(Cell::new(0u64));

    let render_services_list: Rc<dyn Fn()> = {
        let m = model.clone();
        let lb = list_box.clone();
        let vu = visible_units.clone();
        let restoring = restoring_sel.clone();
        Rc::new(move || {
            while let Some(c) = lb.first_child() {
                lb.remove(&c);
            }
            vu.borrow_mut().clear();

            let (q, svcs, selected) = {
                let mm = m.borrow();
                (
                    mm.svc_search.to_lowercase(),
                    mm.services.clone(),
                    mm.selected_service.clone(),
                )
            };

            for s in &svcs {
                if !q.is_empty()
                    && !s.unit.to_lowercase().contains(&q)
                    && !s.description.to_lowercase().contains(&q)
                {
                    continue;
                }
                let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                row.add_css_class("data-row");

                let u = gtk4::Label::new(Some(&s.unit));
                u.set_size_request(260, -1);
                u.set_halign(gtk4::Align::Start);
                u.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                u.add_css_class("row-title");

                let badge = gtk4::Label::new(Some(&format!("{} ({})", s.active, s.sub)));
                badge.set_size_request(130, -1);
                badge.set_halign(gtk4::Align::Start);
                badge.add_css_class(if s.active == "active" {
                    "mono-emerald"
                } else if s.active == "failed" {
                    "mono-pink"
                } else {
                    "muted-label"
                });

                let desc = gtk4::Label::new(Some(&s.description));
                desc.set_halign(gtk4::Align::Start);
                desc.set_hexpand(true);
                desc.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                desc.add_css_class("muted-label");

                row.append(&u);
                row.append(&badge);
                row.append(&desc);
                lb.append(&row);
                vu.borrow_mut().push(s.unit.clone());
            }

            let sel_idx = selected.and_then(|u| vu.borrow().iter().position(|v| *v == u));
            if let Some(r) = sel_idx.and_then(|i| lb.row_at_index(i as i32)) {
                restoring.set(true);
                lb.select_row(Some(&r));
                restoring.set(false);
            }
        })
    };

    let svc_req_gen = Rc::new(Cell::new(0u64));
    let update: Rc<dyn Fn(bool)> = {
        let m = model.clone();
        let render = render_services_list.clone();
        let gen_c = svc_req_gen.clone();
        let msg_c = svc_msg.clone();
        let after_c = after_load_msg.clone();
        Rc::new(move |reload_from_systemd: bool| {
            let (user_scope, is_empty) = {
                let mm = m.borrow();
                (mm.svc_user_scope, mm.services.is_empty())
            };
            if reload_from_systemd || is_empty {
                let my_gen = gen_c.get().wrapping_add(1);
                gen_c.set(my_gen);
                msg_c.set_text("Cargando servicios...");
                let (tx, rx) = std::sync::mpsc::channel::<Vec<ServiceInfo>>();
                std::thread::spawn(move || {
                    let _ = tx.send(list_systemd_services(user_scope));
                });
                let m2 = m.clone();
                let r2 = render.clone();
                let g2 = gen_c.clone();
                let msg2 = msg_c.downgrade();
                let after2 = after_c.clone();
                glib::timeout_add_local(Duration::from_millis(25), move || match rx.try_recv() {
                    Ok(svcs) => {
                        if g2.get() == my_gen {
                            m2.borrow_mut().services = svcs;
                            if let Some(l) = msg2.upgrade() {
                                l.set_text(&after2.take());
                            }
                            r2();
                        }
                        glib::ControlFlow::Break
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                    Err(_) => glib::ControlFlow::Break,
                });
            } else {
                render();
            }
        })
    };

    {
        let m = model.clone();
        let vu = visible_units.clone();
        let lv = log_view.clone();
        let log_gen = log_gen.clone();
        let restoring = restoring_sel.clone();
        list_box.connect_row_selected(move |_lb, row_opt| {
            if restoring.get() {
                return;
            }
            if let Some(r) = row_opt {
                let i = r.index() as usize;
                if let Some(unit) = vu.borrow().get(i).cloned() {
                    let user_scope = m.borrow().svc_user_scope;
                    m.borrow_mut().selected_service = Some(unit.clone());
                    let my_gen = log_gen.get().wrapping_add(1);
                    log_gen.set(my_gen);
                    lv.buffer().set_text("Cargando registros...");
                    let (tx, rx) = std::sync::mpsc::channel::<String>();
                    std::thread::spawn(move || {
                        let _ = tx.send(read_service_logs(&unit, user_scope));
                    });
                    let lv_w = lv.downgrade();
                    let lg2 = log_gen.clone();
                    glib::timeout_add_local(Duration::from_millis(25), move || match rx.try_recv() {
                        Ok(logs) => {
                            if lg2.get() == my_gen {
                                if let Some(v) = lv_w.upgrade() {
                                    v.buffer().set_text(&logs);
                                }
                            }
                            glib::ControlFlow::Break
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                        Err(_) => glib::ControlFlow::Break,
                    });
                }
            }
        });
    }

    {
        let m = model.clone();
        let upd = update.clone();
        search.connect_search_changed(move |se| {
            m.borrow_mut().svc_search = se.text().to_string();
            upd(false);
        });
    }

    for (btn, other, user_scope) in [(&user_btn, &sys_btn, true), (&sys_btn, &user_btn, false)] {
        let m = model.clone();
        let upd = update.clone();
        let render = render_services_list.clone();
        let other = other.clone();
        let lv = log_view.clone();
        let log_gen = log_gen.clone();
        btn.connect_clicked(move |b| {
            {
                let mut mm = m.borrow_mut();
                if mm.svc_user_scope != user_scope {
                    // The old list and selection belong to the other systemd instance
                    mm.svc_user_scope = user_scope;
                    mm.selected_service = None;
                    mm.services.clear();
                    log_gen.set(log_gen.get().wrapping_add(1));
                    lv.buffer().set_text("");
                }
            }
            b.add_css_class("chip-active");
            other.remove_css_class("chip-active");
            render();
            upd(true);
        });
    }
    {
        let upd = update.clone();
        reload_btn.connect_clicked(move |_| upd(true));
    }

    for (btn, act) in [(&b_start, "start"), (&b_restart, "restart"), (&b_stop, "stop")] {
        let m = model.clone();
        let msg = svc_msg.clone();
        let upd = update.clone();
        let vu = visible_units.clone();
        let after = after_load_msg.clone();
        btn.connect_clicked(move |_| {
            let (user_scope, unit_opt) = {
                let mm = m.borrow();
                (
                    mm.svc_user_scope,
                    // Never act on a unit the search is currently hiding
                    mm.selected_service
                        .clone()
                        .filter(|u| vu.borrow().contains(u)),
                )
            };
            if !user_scope {
                msg.set_text("Los servicios de sistema requieren sudo; usa la vista Usuario para controlarlos.");
                return;
            }
            let Some(unit) = unit_opt else {
                msg.set_text("Selecciona un servicio primero.");
                return;
            };
            msg.set_text(&format!("Aplicando '{act}' a {unit}..."));
            let unit_bg = unit.clone();
            let act_s = act.to_string();
            let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
            std::thread::spawn(move || {
                let _ = tx.send(control_user_service(&unit_bg, &act_s));
            });
            let msg_w = msg.downgrade();
            let upd2 = upd.clone();
            let after2 = after.clone();
            glib::timeout_add_local(Duration::from_millis(25), move || match rx.try_recv() {
                Ok(Ok(())) => {
                    *after2.borrow_mut() = format!("'{act}' aplicado a {unit}");
                    upd2(true);
                    glib::ControlFlow::Break
                }
                Ok(Err(e)) => {
                    if let Some(l) = msg_w.upgrade() {
                        l.set_text(&format!("Error: {e}"));
                    }
                    glib::ControlFlow::Break
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(_) => glib::ControlFlow::Break,
            });
        });
    }

    ServicesHandle {
        root: vbox.upcast(),
        update,
    }
}

// ===========================================================================
// UI WIDGET HELPERS
// ===========================================================================
fn make_page_header(title: &str, subtitle: &str) -> gtk4::Box {
    let b = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    let t = gtk4::Label::new(Some(title));
    t.add_css_class("page-title");
    t.set_halign(gtk4::Align::Start);
    let s = gtk4::Label::new(Some(subtitle));
    s.add_css_class("page-subtitle");
    s.set_halign(gtk4::Align::Start);
    b.append(&t);
    b.append(&s);
    b
}

fn make_glass_card(title: &str) -> gtk4::Box {
    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    card.add_css_class("glass-card");
    let lbl = gtk4::Label::new(Some(title));
    lbl.add_css_class("card-title");
    lbl.set_halign(gtk4::Align::Start);
    card.append(&lbl);
    card
}

fn make_hero_card(title: &str) -> (gtk4::Box, gtk4::DrawingArea, gtk4::Label, gtk4::Label) {
    let card = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    card.add_css_class("glass-card");

    let gauge = gtk4::DrawingArea::new();
    gauge.set_content_width(78);
    gauge.set_content_height(78);
    gauge.set_valign(gtk4::Align::Center);

    let col = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    col.set_valign(gtk4::Align::Center);
    col.set_hexpand(true);

    let t = gtk4::Label::new(Some(title));
    t.add_css_class("card-title");
    t.set_halign(gtk4::Align::Start);

    let s1 = gtk4::Label::new(Some("--"));
    s1.add_css_class("hero-stat");
    s1.set_halign(gtk4::Align::Start);
    s1.set_ellipsize(gtk4::pango::EllipsizeMode::End);

    let s2 = gtk4::Label::new(Some("--"));
    s2.add_css_class("muted-label");
    s2.set_halign(gtk4::Align::Start);
    s2.set_ellipsize(gtk4::pango::EllipsizeMode::End);

    col.append(&t);
    col.append(&s1);
    col.append(&s2);
    card.append(&gauge);
    card.append(&col);
    (card, gauge, s1, s2)
}

fn make_chart_card(title: &str, height: i32) -> (gtk4::Box, gtk4::DrawingArea, gtk4::Label) {
    let card = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    card.add_css_class("glass-card");

    let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let t = gtk4::Label::new(Some(title));
    t.add_css_class("card-title");
    t.set_halign(gtk4::Align::Start);
    t.set_hexpand(true);
    let val = gtk4::Label::new(Some("--"));
    val.add_css_class("mono-cyan");
    top.append(&t);
    top.append(&val);

    let area = gtk4::DrawingArea::new();
    area.set_content_height(height);
    area.set_hexpand(true);

    card.append(&top);
    card.append(&area);
    (card, area, val)
}

fn make_kv_bar_row(left: &str, right: &str, fraction: f64, bar_class: &str) -> gtk4::Box {
    make_kv_bar_row_opt_icon(None, left, right, fraction, bar_class)
}

fn make_kv_bar_row_icon(
    icon_name: &str,
    left: &str,
    right: &str,
    fraction: f64,
    bar_class: &str,
) -> gtk4::Box {
    make_kv_bar_row_opt_icon(Some(icon_name), left, right, fraction, bar_class)
}

fn make_kv_bar_row_opt_icon(
    icon_name: Option<&str>,
    left: &str,
    right: &str,
    fraction: f64,
    bar_class: &str,
) -> gtk4::Box {
    let wrap = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    if let Some(ic) = icon_name {
        top.append(&make_icon_image(ic, 16));
    }
    let l = gtk4::Label::new(Some(left));
    l.set_halign(gtk4::Align::Start);
    l.set_hexpand(true);
    l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    l.add_css_class("row-title");
    let r = gtk4::Label::new(Some(right));
    r.add_css_class("mono-cyan");
    top.append(&l);
    top.append(&r);

    let bar = gtk4::ProgressBar::new();
    bar.set_fraction(fraction.clamp(0.0, 1.0));
    bar.add_css_class("glass-bar");
    bar.add_css_class(bar_class);

    wrap.append(&top);
    wrap.append(&bar);
    wrap
}

fn clear_box(b: &gtk4::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

pub fn apply_css() {
    if let Some(display) = gdk::Display::default() {
        let provider = gtk4::CssProvider::new();
        provider.load_from_string(APP_CSS);
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

const APP_CSS: &str = r#"
window.miaunitor-window {
    background: rgba(11, 14, 24, 0.72);
    backdrop-filter: blur(26px);
    color: rgba(244, 247, 255, 0.95);
}

scrollbar slider {
    min-width: 6px;
    min-height: 6px;
    margin: 0px;
}

.glass-root {
    background: transparent;
}

.glass-sidebar {
    background: rgba(16, 20, 36, 0.62);
    border-right: 1px solid rgba(255, 255, 255, 0.11);
    padding: 16px 12px 14px 12px;
}

.glass-content {
    background: transparent;
}

.brand-title {
    font-size: 20px;
    font-weight: 800;
    color: #F8FAFC;
}

.brand-sub {
    font-size: 11px;
    font-weight: 600;
    color: #7DD3FC;
}

.nav-btn {
    background: transparent;
    border: 1px solid transparent;
    border-radius: 13px;
    padding: 9px 12px;
    color: rgba(226, 232, 240, 0.85);
    font-weight: 600;
    font-size: 13px;
    transition: all 140ms ease;
}

.nav-btn:hover {
    background: rgba(255, 255, 255, 0.09);
    color: white;
}

.nav-btn-active {
    background: linear-gradient(135deg, rgba(56, 189, 248, 0.28), rgba(168, 85, 247, 0.24));
    border: 1px solid rgba(125, 211, 252, 0.42);
    color: white;
    box-shadow: 0 4px 14px rgba(14, 165, 233, 0.18);
}

.glass-mini-card {
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 14px;
    padding: 10px 11px;
}

.mini-title {
    font-size: 11px;
    font-weight: 700;
    color: #C084FC;
}

.mini-stat {
    font-size: 13px;
    font-weight: 700;
    color: #F8FAFC;
}

.mini-sub {
    font-size: 11px;
    color: rgba(203, 213, 225, 0.78);
}

.page-title {
    font-size: 22px;
    font-weight: 800;
    color: #F8FAFC;
}

.page-subtitle {
    font-size: 12px;
    color: rgba(203, 213, 225, 0.72);
    margin-bottom: 4px;
}

.glass-card {
    background: rgba(22, 27, 46, 0.56);
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 18px;
    padding: 13px 15px;
}

.card-title {
    font-size: 13px;
    font-weight: 700;
    color: rgba(241, 245, 249, 0.94);
}

.hero-stat {
    font-size: 13px;
    font-weight: 700;
    color: #E0F2FE;
}

.muted-label {
    font-size: 12px;
    color: rgba(203, 213, 225, 0.72);
}

.row-title {
    font-size: 13px;
    font-weight: 600;
    color: rgba(248, 250, 252, 0.94);
}

.mono-cyan {
    font-family: monospace;
    font-size: 12px;
    font-weight: 700;
    color: #38BDF8;
}

.mono-violet {
    font-family: monospace;
    font-size: 12px;
    font-weight: 700;
    color: #C084FC;
}

.mono-pink {
    font-family: monospace;
    font-size: 12px;
    font-weight: 700;
    color: #F472B6;
}

.mono-emerald {
    font-family: monospace;
    font-size: 12px;
    font-weight: 700;
    color: #34D399;
}

.chip-btn {
    background: rgba(255, 255, 255, 0.08);
    border: 1px solid rgba(255, 255, 255, 0.16);
    border-radius: 12px;
    padding: 5px 11px;
    font-size: 12px;
    font-weight: 600;
    color: rgba(241, 245, 249, 0.92);
}

.chip-btn:hover {
    background: rgba(255, 255, 255, 0.16);
}

.chip-active {
    background: rgba(56, 189, 248, 0.30);
    border-color: #38BDF8;
    color: white;
}

.danger-chip {
    background: rgba(244, 63, 94, 0.22);
    border: 1px solid rgba(251, 113, 133, 0.55);
    border-radius: 12px;
    padding: 5px 11px;
    font-size: 12px;
    font-weight: 700;
    color: #FDA4AF;
}

.danger-chip:hover {
    background: rgba(244, 63, 94, 0.45);
    color: white;
}

.mini-danger-btn {
    background: rgba(244, 63, 94, 0.20);
    border: none;
    border-radius: 8px;
    min-width: 24px;
    min-height: 22px;
    padding: 0 6px;
    color: #FDA4AF;
    font-weight: 800;
}

.mini-danger-btn:hover {
    background: #F43F5E;
    color: white;
}

.table-header {
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-radius: 12px;
    padding: 5px 10px;
}

.table-hdr-lbl {
    font-size: 11px;
    font-weight: 700;
    color: #7DD3FC;
}

.sort-hdr-btn {
    background: transparent;
    border: none;
    padding: 2px 6px;
    font-size: 11px;
    font-weight: 700;
    color: #7DD3FC;
}

.sort-hdr-btn:hover {
    color: white;
    background: rgba(255, 255, 255, 0.08);
    border-radius: 8px;
}

.glass-list {
    background: rgba(15, 19, 34, 0.48);
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-radius: 14px;
}

.glass-list row {
    border-radius: 10px;
    margin: 1px 4px;
    padding: 4px 8px;
}

.glass-list row:selected {
    background: rgba(56, 189, 248, 0.24);
}

.data-row {
    padding: 2px 2px;
}

.child-proc-row {
    background: rgba(255, 255, 255, 0.04);
    border-radius: 10px;
    padding: 5px 8px;
}

progressbar.glass-bar trough {
    min-height: 7px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.10);
}

progressbar.glass-bar progress {
    min-height: 7px;
    border-radius: 999px;
}

progressbar.bar-cyan progress {
    background: linear-gradient(90deg, #06B6D4, #38BDF8);
}

progressbar.bar-violet progress {
    background: linear-gradient(90deg, #8B5CF6, #EC4899);
}

progressbar.bar-pink progress {
    background: linear-gradient(90deg, #F43F5E, #FB7185);
}

progressbar.bar-amber progress {
    background: linear-gradient(90deg, #F59E0B, #FBBF24);
}

progressbar.bar-emerald progress {
    background: linear-gradient(90deg, #10B981, #34D399);
}

.log-view {
    background: rgba(8, 10, 18, 0.65);
    color: #CBD5E1;
    font-size: 11.5px;
    padding: 8px;
    border-radius: 10px;
}

.log-view text {
    background: transparent;
    color: inherit;
}
"#;
