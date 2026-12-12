use gtk4::cairo;
use std::collections::VecDeque;
use std::f64::consts::PI;

/// Draws a glowing Liquid Glass squircle cat emblem with a live ECG heartbeat pulse!
pub fn draw_cat_emblem(cr: &cairo::Context, size: f64, cpu_pct: f64, phase: f64) {
    let s = size / 256.0;
    cr.save().ok();
    cr.scale(s, s);

    // Rounded squircle background
    rounded_rect(cr, 12.0, 12.0, 232.0, 232.0, 56.0);
    let bg = cairo::LinearGradient::new(30.0, 12.0, 226.0, 244.0);
    bg.add_color_stop_rgb(0.0, 0.08, 0.10, 0.20);
    bg.add_color_stop_rgb(0.55, 0.06, 0.075, 0.15);
    bg.add_color_stop_rgb(1.0, 0.12, 0.06, 0.19);
    let _ = cr.set_source(&bg);
    let _ = cr.fill_preserve();

    // Rim gradient border
    let rim = cairo::LinearGradient::new(12.0, 12.0, 244.0, 244.0);
    rim.add_color_stop_rgba(0.0, 0.49, 0.83, 0.99, 0.92);
    rim.add_color_stop_rgba(0.5, 0.75, 0.52, 0.99, 0.72);
    rim.add_color_stop_rgba(1.0, 0.96, 0.45, 0.71, 0.92);
    let _ = cr.set_source(&rim);
    cr.set_line_width(4.5);
    let _ = cr.stroke();

    // Subtle aurora glow behind cat
    let glow = cairo::RadialGradient::new(128.0, 128.0, 12.0, 128.0, 128.0, 108.0);
    glow.add_color_stop_rgba(0.0, 0.22, 0.74, 0.97, 0.30);
    glow.add_color_stop_rgba(0.6, 0.66, 0.33, 0.97, 0.14);
    glow.add_color_stop_rgba(1.0, 0.0, 0.0, 0.0, 0.0);
    let _ = cr.set_source(&glow);
    cr.arc(128.0, 128.0, 108.0, 0.0, 2.0 * PI);
    let _ = cr.fill();

    // Cat head silhouette
    cr.new_path();
    cr.move_to(64.0, 114.0);
    cr.line_to(54.0, 56.0);
    cr.curve_to(53.0, 47.0, 63.0, 42.0, 71.0, 48.0);
    cr.line_to(103.0, 74.0);
    cr.curve_to(118.0, 69.0, 138.0, 69.0, 153.0, 74.0);
    cr.line_to(185.0, 48.0);
    cr.curve_to(193.0, 42.0, 203.0, 47.0, 202.0, 56.0);
    cr.line_to(192.0, 114.0);
    cr.curve_to(201.0, 130.0, 202.0, 152.0, 193.0, 171.0);
    cr.curve_to(181.0, 196.0, 156.0, 210.0, 128.0, 210.0);
    cr.curve_to(100.0, 210.0, 75.0, 196.0, 63.0, 171.0);
    cr.curve_to(54.0, 152.0, 55.0, 130.0, 64.0, 114.0);
    cr.close_path();

    let body = cairo::LinearGradient::new(56.0, 46.0, 200.0, 210.0);
    body.add_color_stop_rgb(0.16, 0.21, 0.35, 0.56);
    body.add_color_stop_rgb(0.55, 0.10, 0.13, 0.22);
    body.add_color_stop_rgb(1.0, 0.07, 0.09, 0.16);
    let _ = cr.set_source(&body);
    let _ = cr.fill_preserve();
    let _ = cr.set_source(&rim);
    cr.set_line_width(4.5);
    cr.set_line_join(cairo::LineJoin::Round);
    let _ = cr.stroke();

    // Inner sakura ears
    let ear = cairo::LinearGradient::new(64.0, 64.0, 192.0, 104.0);
    ear.add_color_stop_rgba(0.0, 1.0, 0.56, 0.78, 0.90);
    ear.add_color_stop_rgba(1.0, 0.75, 0.52, 0.99, 0.90);
    let _ = cr.set_source(&ear);
    cr.move_to(67.0, 65.0);
    cr.line_to(92.0, 84.0);
    cr.line_to(73.0, 102.0);
    cr.close_path();
    let _ = cr.fill();

    cr.move_to(189.0, 65.0);
    cr.line_to(164.0, 84.0);
    cr.line_to(183.0, 102.0);
    cr.close_path();
    let _ = cr.fill();

    // Tabby forehead telemetry bars
    cr.set_source_rgba(0.22, 0.74, 0.97, 0.88);
    rounded_rect(cr, 124.0, 80.0, 8.0, 17.0, 4.0);
    let _ = cr.fill();
    cr.set_source_rgba(0.66, 0.33, 0.97, 0.78);
    rounded_rect(cr, 111.0, 84.0, 6.0, 13.0, 3.0);
    let _ = cr.fill();
    rounded_rect(cr, 139.0, 84.0, 6.0, 13.0, 3.0);
    let _ = cr.fill();

    // Glowing eyes
    for ex in [97.0, 159.0] {
        cr.set_source_rgb(0.04, 0.06, 0.14);
        cr.arc(ex, 126.0, 13.5, 0.0, 2.0 * PI);
        let _ = cr.fill();

        let eg = cairo::RadialGradient::new(ex - 2.0, 124.0, 1.0, ex, 126.0, 10.0);
        if cpu_pct > 80.0 {
            eg.add_color_stop_rgb(0.0, 1.0, 0.90, 0.94);
            eg.add_color_stop_rgb(0.55, 1.0, 0.42, 0.62);
            eg.add_color_stop_rgb(1.0, 0.85, 0.15, 0.45);
        } else {
            eg.add_color_stop_rgb(0.0, 0.88, 0.97, 1.0);
            eg.add_color_stop_rgb(0.55, 0.22, 0.74, 0.97);
            eg.add_color_stop_rgb(1.0, 0.01, 0.52, 0.78);
        }
        let _ = cr.set_source(&eg);
        cr.arc(ex, 126.0, 8.5, 0.0, 2.0 * PI);
        let _ = cr.fill();

        // Slit pupil
        cr.set_source_rgb(0.04, 0.06, 0.14);
        cr.save().ok();
        cr.translate(ex, 126.0);
        cr.scale(0.38, 1.0);
        cr.arc(0.0, 0.0, 6.5, 0.0, 2.0 * PI);
        let _ = cr.fill();
        cr.restore().ok();

        // Catchlight
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.arc(ex - 3.5, 122.0, 2.4, 0.0, 2.0 * PI);
        let _ = cr.fill();
    }

    // Cute pink nose
    cr.set_source_rgb(1.0, 0.49, 0.70);
    cr.move_to(121.0, 141.0);
    cr.line_to(135.0, 141.0);
    cr.line_to(128.0, 148.0);
    cr.close_path();
    let _ = cr.fill();

    // Live animated ECG heartbeat pulse across cheeks!
    let amp = 0.75 + (cpu_pct / 100.0).clamp(0.0, 1.0) * 0.75;
    let pulse = cairo::LinearGradient::new(34.0, 164.0, 222.0, 164.0);
    pulse.add_color_stop_rgb(0.0, 0.13, 0.83, 0.93);
    pulse.add_color_stop_rgb(0.5, 0.75, 0.52, 0.99);
    pulse.add_color_stop_rgb(1.0, 1.0, 0.49, 0.70);

    let pts = [
        (34.0, 164.0),
        (84.0, 164.0),
        (95.0, 164.0),
        (104.0, 164.0 - 18.0 * amp),
        (114.0, 164.0 + 21.0 * amp),
        (128.0, 164.0 - 15.0 * amp),
        (139.0, 164.0 + 11.0 * amp),
        (149.0, 164.0),
        (222.0, 164.0),
    ];

    // Soft glow under pulse
    cr.set_source_rgba(0.22, 0.74, 0.97, 0.32);
    cr.set_line_width(13.0);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    for (i, (x, y)) in pts.iter().enumerate() {
        if i == 0 {
            cr.move_to(*x, *y);
        } else {
            cr.line_to(*x, *y);
        }
    }
    let _ = cr.stroke();

    // Sharp neon pulse stroke
    let _ = cr.set_source(&pulse);
    cr.set_line_width(5.8);
    for (i, (x, y)) in pts.iter().enumerate() {
        if i == 0 {
            cr.move_to(*x, *y);
        } else {
            cr.line_to(*x, *y);
        }
    }
    let _ = cr.stroke();

    // Travelling pulse dot
    let dot_x = 34.0 + (phase % 1.0) * (222.0 - 34.0);
    let dot_y = sample_polyline(&pts, dot_x);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
    cr.arc(dot_x, dot_y, 5.5, 0.0, 2.0 * PI);
    let _ = cr.fill();

    // Top Liquid Glass specular sheen
    let sheen = cairo::LinearGradient::new(0.0, 14.0, 0.0, 108.0);
    sheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.30);
    sheen.add_color_stop_rgba(0.55, 1.0, 1.0, 1.0, 0.05);
    sheen.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.0);
    rounded_rect(cr, 16.0, 16.0, 224.0, 88.0, 50.0);
    let _ = cr.set_source(&sheen);
    let _ = cr.fill();

    cr.restore().ok();
}

fn sample_polyline(pts: &[(f64, f64)], x: f64) -> f64 {
    for w in pts.windows(2) {
        if x >= w[0].0 && x <= w[1].0 {
            let span = (w[1].0 - w[0].0).max(0.001);
            let t = (x - w[0].0) / span;
            return w[0].1 + (w[1].1 - w[0].1) * t;
        }
    }
    164.0
}

/// Draws a glowing circular arc gauge (0..100%) for Overview hero cards.
pub fn draw_donut_gauge(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    pct: f64,
    color_a: (f64, f64, f64),
    color_b: (f64, f64, f64),
    center_text: &str,
) {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let r = (w.min(h) * 0.5 - 8.0).max(14.0);
    let thickness = (r * 0.22).clamp(5.0, 10.0);
    let start = 0.75 * PI;
    let sweep = 1.5 * PI;

    // Track
    cr.set_line_width(thickness);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.11);
    cr.arc(cx, cy, r, start, start + sweep);
    let _ = cr.stroke();

    // Active arc
    let frac = (pct / 100.0).clamp(0.0, 1.0);
    if frac > 0.005 {
        let end = start + sweep * frac;
        let grad = cairo::LinearGradient::new(cx - r, cy - r, cx + r, cy + r);
        grad.add_color_stop_rgb(0.0, color_a.0, color_a.1, color_a.2);
        grad.add_color_stop_rgb(1.0, color_b.0, color_b.1, color_b.2);

        // Soft glow
        cr.set_source_rgba(color_a.0, color_a.1, color_a.2, 0.24);
        cr.set_line_width(thickness + 5.0);
        cr.arc(cx, cy, r, start, end);
        let _ = cr.stroke();

        // Crisp arc
        let _ = cr.set_source(&grad);
        cr.set_line_width(thickness);
        cr.arc(cx, cy, r, start, end);
        let _ = cr.stroke();
    }

    // Center value text
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size((r * 0.44).clamp(11.0, 19.0));
    if let Ok(ext) = cr.text_extents(center_text) {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.96);
        cr.move_to(
            cx - ext.width() * 0.5 - ext.x_bearing(),
            cy + ext.height() * 0.42,
        );
        let _ = cr.show_text(center_text);
    }
}

/// Draws a smooth glowing Liquid Glass area chart supporting 1 or 2 series.
pub fn draw_area_chart(
    cr: &cairo::Context,
    w: f64,
    h: f64,
    series1: &VecDeque<f64>,
    color1: (f64, f64, f64),
    series2: Option<(&VecDeque<f64>, (f64, f64, f64))>,
    fixed_max: Option<f64>,
    max_label: Option<&str>,
) {
    if w < 16.0 || h < 16.0 {
        return;
    }

    // Glass dark card inner background
    rounded_rect(cr, 0.0, 0.0, w, h, 14.0);
    cr.set_source_rgba(0.05, 0.07, 0.13, 0.55);
    let _ = cr.fill_preserve();
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.09);
    cr.set_line_width(1.0);
    let _ = cr.stroke();

    let pad_l = 10.0;
    let pad_r = 10.0;
    let pad_t = 14.0;
    let pad_b = 10.0;
    let gw = (w - pad_l - pad_r).max(10.0);
    let gh = (h - pad_t - pad_b).max(10.0);

    // Subtle horizontal grid lines
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.08);
    cr.set_line_width(1.0);
    for i in 1..=3 {
        let y = pad_t + gh * (i as f64 / 4.0);
        cr.move_to(pad_l, y);
        cr.line_to(pad_l + gw, y);
    }
    let _ = cr.stroke();

    // Auto or fixed Y ceiling
    let max_val = if let Some(m) = fixed_max {
        m.max(1.0)
    } else {
        let mut mv = 1.0f64;
        for &v in series1 {
            mv = mv.max(v);
        }
        if let Some((s2, _)) = series2 {
            for &v in s2 {
                mv = mv.max(v);
            }
        }
        mv * 1.18
    };

    // Draw series 2 first (background) then series 1 (foreground)
    if let Some((s2, col2)) = series2 {
        draw_single_series(cr, s2, col2, pad_l, pad_t, gw, gh, max_val, true);
    }
    draw_single_series(cr, series1, color1, pad_l, pad_t, gw, gh, max_val, false);

    if let Some(lbl) = max_label {
        cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
        cr.set_font_size(10.5);
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.50);
        cr.move_to(pad_l + 4.0, pad_t + 10.0);
        let _ = cr.show_text(lbl);
    }
}

fn draw_single_series(
    cr: &cairo::Context,
    data: &VecDeque<f64>,
    color: (f64, f64, f64),
    x0: f64,
    y0: f64,
    gw: f64,
    gh: f64,
    max_val: f64,
    subtle: bool,
) {
    let n = data.len();
    if n < 2 {
        return;
    }
    let slots = (crate::sysinfo::HISTORY_LEN - 1).max(1) as f64;
    let start_slot = crate::sysinfo::HISTORY_LEN.saturating_sub(n);

    let pt = |idx: usize, val: f64| -> (f64, f64) {
        let px = x0 + ((start_slot + idx) as f64 / slots) * gw;
        let frac = (val / max_val).clamp(0.0, 1.0);
        let py = y0 + gh - frac * gh;
        (px, py)
    };

    // Filled area
    let (fx, fy) = pt(0, data[0]);
    cr.move_to(fx, y0 + gh);
    cr.line_to(fx, fy);
    for i in 1..n {
        let (px, py) = pt(i, data[i]);
        cr.line_to(px, py);
    }
    let (lx, _) = pt(n - 1, data[n - 1]);
    cr.line_to(lx, y0 + gh);
    cr.close_path();

    let fill = cairo::LinearGradient::new(0.0, y0, 0.0, y0 + gh);
    let top_a = if subtle { 0.22 } else { 0.38 };
    fill.add_color_stop_rgba(0.0, color.0, color.1, color.2, top_a);
    fill.add_color_stop_rgba(1.0, color.0, color.1, color.2, 0.02);
    let _ = cr.set_source(&fill);
    let _ = cr.fill();

    // Glowing stroke
    cr.move_to(fx, fy);
    for i in 1..n {
        let (px, py) = pt(i, data[i]);
        cr.line_to(px, py);
    }
    cr.set_source_rgba(color.0, color.1, color.2, if subtle { 0.78 } else { 0.96 });
    cr.set_line_width(if subtle { 1.8 } else { 2.3 });
    cr.set_line_join(cairo::LineJoin::Round);
    cr.set_line_cap(cairo::LineCap::Round);
    let _ = cr.stroke();
}

pub fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI * 0.5, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI * 0.5);
    cr.arc(x + r, y + h - r, r, PI * 0.5, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}
