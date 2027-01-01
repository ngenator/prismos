use crate::canvas::{Canvas, FontAtlas, FontFace};
use crate::dsl::{Color, DrawCmd, ScreenSpec, StatusStrip, UiBlock};
use base64::Engine;
use prism_hal::{DISPLAY_HEIGHT, DISPLAY_WIDTH};

/// Optical safe margins for Google Glass Explorer Edition LCoS prism.
pub const SAFE_X: i32 = 24;
pub const SAFE_Y: i32 = 18;
pub const STATUS_H: i32 = 30;
pub const FOOTER_H: i32 = 28;

pub fn render_screen(
    canvas: &mut Canvas,
    atlas: &mut FontAtlas,
    screen: &ScreenSpec,
    status: &StatusStrip,
    timeline_pos: Option<(usize, usize)>,
    toast: Option<&str>,
) {
    canvas.clear(Color::BLACK);

    let (show_status, footer_text) = match screen {
        ScreenSpec::Canvas {
            commands,
            show_status,
            footer,
        } => {
            render_draw_commands(canvas, atlas, commands);
            (*show_status, footer.as_deref())
        }
        other => {
            let content_top = SAFE_Y + STATUS_H + 6;
            let content_bottom = DISPLAY_HEIGHT as i32 - SAFE_Y - FOOTER_H;
            let content_rect = (
                SAFE_X,
                content_top,
                DISPLAY_WIDTH as i32 - SAFE_X * 2,
                content_bottom - content_top,
            );
            let f = render_spec_in_rect(canvas, atlas, other, content_rect);
            (true, f)
        }
    };

    if show_status {
        render_status_strip(canvas, atlas, status);
    }

    if let Some((idx, total)) = timeline_pos {
        if total > 1 {
            render_timeline_dots(canvas, idx, total);
        }
    }

    if let Some(footer) = footer_text {
        let fy = DISPLAY_HEIGHT as i32 - SAFE_Y - 18;
        canvas.draw_text(atlas, SAFE_X, fy, footer, 13.0, Color::MUTED, FontFace::Regular);
    }

    if let Some(msg) = toast {
        let tw = atlas.measure_text(msg, 15.0, FontFace::Bold) as i32 + 32;
        let box_w = tw.min(DISPLAY_WIDTH as i32 - SAFE_X * 2);
        let bx = (DISPLAY_WIDTH as i32 - box_w) / 2;
        let by = DISPLAY_HEIGHT as i32 - SAFE_Y - 54;
        canvas.fill_round_rect(bx, by, box_w, 34, 10, Color::SURFACE_HI);
        canvas.stroke_round_rect(bx, by, box_w, 34, 10, Color::CYAN);
        canvas.draw_text(atlas, bx + 16, by + 9, msg, 15.0, Color::WHITE, FontFace::Bold);
    }
}

fn render_status_strip(canvas: &mut Canvas, atlas: &mut FontAtlas, s: &StatusStrip) {
    let y = SAFE_Y;
    // Left side: PrismOS wordmark dot + clock + optional thermal/FPS pill
    canvas.fill_circle(SAFE_X + 4, y + 10, 4, if s.throttled { Color::AMBER } else { Color::CYAN });
    let mut lx = SAFE_X + 14;
    lx = canvas.draw_text(
        atlas,
        lx,
        y + 1,
        &s.clock_short,
        14.0,
        Color::MUTED,
        FontFace::Mono,
    ) + 12;

    if s.throttled {
        canvas.draw_icon("thermal", lx, y + 2, 16, Color::AMBER);
        let t_label = format!("{:.0}C", s.temp_c);
        lx = canvas.draw_text(atlas, lx + 18, y + 1, &t_label, 13.0, Color::AMBER, FontFace::Mono)
            + 10;
    }
    if let Some(ref badge) = s.fps_badge {
        canvas.draw_text(atlas, lx, y + 1, badge, 12.0, Color::MUTED, FontFace::Mono);
    }

    // Right side: muted / wifi / battery
    let mut rx = DISPLAY_WIDTH as i32 - SAFE_X;
    let bat_txt = format!("{}%", s.battery_pct);
    let bat_w = atlas.measure_text(&bat_txt, 14.0, FontFace::Mono) as i32;
    rx -= bat_w;
    let bat_color = if s.charging {
        Color::GREEN
    } else if s.battery_pct <= 15 {
        Color::RED
    } else {
        Color::WHITE
    };
    canvas.draw_text(atlas, rx, y + 1, &bat_txt, 14.0, bat_color, FontFace::Mono);
    rx -= 24;
    canvas.draw_icon("battery", rx, y + 1, 18, bat_color);
    let fill_w = ((12.0 * s.battery_pct as f32) / 100.0).round() as i32;
    if fill_w > 0 {
        canvas.fill_rect(rx + 2, y + 7, fill_w.min(11), 6, bat_color);
    }
    if s.charging {
        canvas.draw_icon("bolt", rx - 14, y + 2, 14, Color::GREEN);
        rx -= 14;
    }

    rx -= 26;
    let wifi_col = if s.wifi_connected {
        Color::CYAN
    } else {
        Color::MUTED
    };
    canvas.draw_icon("wifi", rx, y + 1, 18, wifi_col);

    if s.muted {
        rx -= 24;
        canvas.draw_icon("mute", rx, y + 1, 16, Color::AMBER);
    }

    // Subtle hairline separator
    canvas.fill_rect(
        SAFE_X,
        y + STATUS_H - 4,
        DISPLAY_WIDTH as i32 - SAFE_X * 2,
        1,
        Color::SURFACE_HI,
    );
}

fn render_timeline_dots(canvas: &mut Canvas, active: usize, total: usize) {
    let shown = total.min(12);
    let dot_gap = 12;
    let total_w = (shown as i32 - 1) * dot_gap;
    let start_x = DISPLAY_WIDTH as i32 - SAFE_X - total_w - 4;
    let y = DISPLAY_HEIGHT as i32 - SAFE_Y - 10;
    for i in 0..shown {
        let is_active = i == active.min(shown - 1);
        canvas.fill_circle(
            start_x + (i as i32) * dot_gap,
            y,
            if is_active { 4 } else { 2 },
            if is_active { Color::CYAN } else { Color::BORDER },
        );
    }
}

fn render_spec_in_rect<'a>(
    canvas: &mut Canvas,
    atlas: &mut FontAtlas,
    spec: &'a ScreenSpec,
    rect: (i32, i32, i32, i32),
) -> Option<&'a str> {
    let (x, y, w, h) = rect;
    match spec {
        ScreenSpec::Card {
            title,
            body,
            subtitle,
            footer,
            accent,
            icon,
            progress,
        } => {
            let acc = accent
                .as_deref()
                .map(Color::parse_name_or_hex)
                .unwrap_or(Color::CYAN);
            canvas.fill_round_rect(x, y, w, h, 14, Color::SURFACE);
            canvas.stroke_round_rect(x, y, w, h, 14, Color::BORDER);
            canvas.fill_round_rect(x, y + 14, 4, (h - 28).max(10), 2, acc);

            let mut tx = x + 20;
            let ty = y + 18;
            if let Some(ic) = icon {
                canvas.draw_icon(ic, tx, ty + 2, 24, acc);
                tx += 34;
            }
            canvas.draw_text(atlas, tx, ty, title, 24.0, Color::WHITE, FontFace::Bold);

            let mut cur_y = ty + 34;
            if let Some(sub) = subtitle {
                canvas.draw_text(atlas, x + 20, cur_y, sub, 15.0, acc, FontFace::Regular);
                cur_y += 24;
            }
            if !body.is_empty() {
                let avail_lines = ((y + h - cur_y - 26) / 26).max(1) as usize;
                canvas.draw_text_wrapped(
                    atlas,
                    x + 20,
                    cur_y + 4,
                    w - 40,
                    avail_lines,
                    body,
                    19.0,
                    Color::WHITE,
                    FontFace::Regular,
                );
            }
            if let Some(p) = progress {
                canvas.draw_progress_bar(x + 20, y + h - 24, w - 40, 8, *p, acc);
            }
            footer.as_deref()
        }
        ScreenSpec::Metric {
            title,
            value,
            unit,
            subtitle,
            footer,
            accent,
            progress,
            sparkline,
        } => {
            let acc = accent
                .as_deref()
                .map(Color::parse_name_or_hex)
                .unwrap_or(Color::CYAN);
            canvas.fill_round_rect(x, y, w, h, 14, Color::SURFACE);
            canvas.stroke_round_rect(x, y, w, h, 14, Color::BORDER);

            canvas.draw_text(
                atlas,
                x + 22,
                y + 18,
                &title.to_ascii_uppercase(),
                14.0,
                acc,
                FontFace::Bold,
            );
            let val_size = if value.len() <= 5 {
                84.0
            } else if value.len() <= 8 {
                64.0
            } else {
                44.0
            };
            let after_x =
                canvas.draw_text(atlas, x + 20, y + 48, value, val_size, Color::WHITE, FontFace::Mono);
            if let Some(u) = unit {
                canvas.draw_text(
                    atlas,
                    after_x + 10,
                    y + 48 + (val_size * 0.45) as i32,
                    u,
                    22.0,
                    Color::MUTED,
                    FontFace::Bold,
                );
            }
            if let Some(sub) = subtitle {
                canvas.draw_text_wrapped(
                    atlas,
                    x + 22,
                    y + h - 68,
                    w - 44,
                    2,
                    sub,
                    16.0,
                    Color::MUTED,
                    FontFace::Regular,
                );
            }
            if !sparkline.is_empty() {
                draw_sparkline(canvas, x + 22, y + h - 42, w - 44, 24, sparkline, acc);
            } else if let Some(p) = progress {
                canvas.draw_progress_bar(x + 22, y + h - 24, w - 44, 8, *p, acc);
            }
            footer.as_deref()
        }
        ScreenSpec::List {
            title,
            items,
            selected,
            footer,
            accent,
        } => {
            let acc = accent
                .as_deref()
                .map(Color::parse_name_or_hex)
                .unwrap_or(Color::CYAN);
            canvas.draw_text(atlas, x + 4, y + 2, title, 20.0, acc, FontFace::Bold);

            let row_h = 46;
            let list_top = y + 32;
            let max_visible = ((h - 36) / row_h).max(1) as usize;
            let sel = if items.is_empty() {
                0
            } else {
                (*selected).min(items.len() - 1)
            };
            let start = sel.saturating_sub(max_visible / 2).min(items.len().saturating_sub(max_visible));

            if items.is_empty() {
                canvas.fill_round_rect(x, list_top + 10, w, 64, 10, Color::SURFACE);
                canvas.draw_text(
                    atlas,
                    x + 20,
                    list_top + 32,
                    "No items yet",
                    18.0,
                    Color::MUTED,
                    FontFace::Regular,
                );
            } else {
                for (offset, item) in items.iter().skip(start).take(max_visible).enumerate() {
                    let idx = start + offset;
                    let ry = list_top + (offset as i32) * row_h;
                    let is_sel = idx == sel;
                    if is_sel {
                        canvas.fill_round_rect(x, ry, w, row_h - 4, 10, Color::SURFACE_HI);
                        canvas.stroke_round_rect(x, ry, w, row_h - 4, 10, acc);
                    } else {
                        canvas.fill_round_rect(x, ry, w, row_h - 4, 10, Color::SURFACE);
                    }
                    let mut ix = x + 14;
                    if let Some(ref ic) = item.icon {
                        canvas.draw_icon(ic, ix, ry + 11, 20, if is_sel { acc } else { Color::MUTED });
                        ix += 30;
                    }
                    canvas.draw_text(
                        atlas,
                        ix,
                        ry + 10,
                        &item.label,
                        18.0,
                        if is_sel { Color::WHITE } else { Color::MUTED },
                        if is_sel { FontFace::Bold } else { FontFace::Regular },
                    );
                    let right_text = item.badge.as_deref().or(item.detail.as_deref());
                    if let Some(rt) = right_text {
                        let rw = atlas.measure_text(rt, 14.0, FontFace::Mono) as i32;
                        canvas.draw_text(
                            atlas,
                            x + w - rw - 14,
                            ry + 13,
                            rt,
                            14.0,
                            if is_sel { acc } else { Color::MUTED },
                            FontFace::Mono,
                        );
                    }
                }
            }
            footer.as_deref()
        }
        ScreenSpec::Split {
            title,
            left,
            right,
            footer,
        } => {
            canvas.draw_text(atlas, x + 2, y, title, 18.0, Color::CYAN, FontFace::Bold);
            let gap = 12;
            let half_w = (w - gap) / 2;
            let inner_y = y + 26;
            let inner_h = h - 26;
            let _ = render_spec_in_rect(canvas, atlas, left, (x, inner_y, half_w, inner_h));
            let _ = render_spec_in_rect(
                canvas,
                atlas,
                right,
                (x + half_w + gap, inner_y, half_w, inner_h),
            );
            footer.as_deref()
        }
        ScreenSpec::Composite {
            title,
            blocks,
            footer,
            accent,
        } => {
            let acc = accent
                .as_deref()
                .map(Color::parse_name_or_hex)
                .unwrap_or(Color::CYAN);
            canvas.fill_round_rect(x, y, w, h, 14, Color::SURFACE);
            canvas.stroke_round_rect(x, y, w, h, 14, Color::BORDER);

            let mut cy = y + 16;
            if let Some(t) = title {
                canvas.draw_text(atlas, x + 20, cy, t, 21.0, acc, FontFace::Bold);
                cy += 30;
            }
            for block in blocks {
                if cy >= y + h - 10 {
                    break;
                }
                match block {
                    UiBlock::Heading { text, color } => {
                        let c = color
                            .as_deref()
                            .map(Color::parse_name_or_hex)
                            .unwrap_or(Color::WHITE);
                        canvas.draw_text(atlas, x + 20, cy, text, 20.0, c, FontFace::Bold);
                        cy += 28;
                    }
                    UiBlock::Text { text, color, size } => {
                        let c = color
                            .as_deref()
                            .map(Color::parse_name_or_hex)
                            .unwrap_or(Color::WHITE);
                        let sz = size.unwrap_or(17.0);
                        cy = canvas.draw_text_wrapped(
                            atlas,
                            x + 20,
                            cy,
                            w - 40,
                            3,
                            text,
                            sz,
                            c,
                            FontFace::Regular,
                        ) + 4;
                    }
                    UiBlock::Metric {
                        label,
                        value,
                        unit,
                        accent: ma,
                    } => {
                        let mc = ma
                            .as_deref()
                            .map(Color::parse_name_or_hex)
                            .unwrap_or(acc);
                        canvas.draw_text(atlas, x + 20, cy + 8, label, 15.0, Color::MUTED, FontFace::Regular);
                        let val_str = match unit {
                            Some(u) => format!("{value} {u}"),
                            None => value.clone(),
                        };
                        let vw = atlas.measure_text(&val_str, 24.0, FontFace::Mono) as i32;
                        canvas.draw_text(
                            atlas,
                            x + w - vw - 20,
                            cy + 2,
                            &val_str,
                            24.0,
                            mc,
                            FontFace::Mono,
                        );
                        cy += 34;
                    }
                    UiBlock::Progress {
                        label,
                        value,
                        accent: pa,
                    } => {
                        let pc = pa
                            .as_deref()
                            .map(Color::parse_name_or_hex)
                            .unwrap_or(acc);
                        if let Some(l) = label {
                            canvas.draw_text(atlas, x + 20, cy, l, 14.0, Color::MUTED, FontFace::Regular);
                            cy += 18;
                        }
                        canvas.draw_progress_bar(x + 20, cy, w - 40, 8, *value, pc);
                        cy += 16;
                    }
                    UiBlock::List { items, selected } => {
                        for (i, it) in items.iter().take(4).enumerate() {
                            let is_sel = i == *selected;
                            if is_sel {
                                canvas.fill_round_rect(x + 14, cy, w - 28, 28, 6, Color::SURFACE_HI);
                            }
                            canvas.draw_text(
                                atlas,
                                x + 22,
                                cy + 5,
                                &it.label,
                                15.0,
                                if is_sel { Color::WHITE } else { Color::MUTED },
                                FontFace::Regular,
                            );
                            cy += 30;
                        }
                    }
                    UiBlock::Divider => {
                        canvas.fill_rect(x + 20, cy + 4, w - 40, 1, Color::BORDER);
                        cy += 10;
                    }
                    UiBlock::Spacer { height } => {
                        cy += *height;
                    }
                }
            }
            footer.as_deref()
        }
        ScreenSpec::Canvas { commands, footer, .. } => {
            render_draw_commands(canvas, atlas, commands);
            footer.as_deref()
        }
    }
}

fn draw_sparkline(
    canvas: &mut Canvas,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    values: &[f32],
    color: Color,
) {
    if values.len() < 2 {
        return;
    }
    let min_v = values.iter().copied().fold(f32::INFINITY, f32::min);
    let max_v = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let span = (max_v - min_v).max(1e-3);
    let step = w as f32 / (values.len() - 1) as f32;
    for i in 0..values.len() - 1 {
        let x0 = x + (i as f32 * step).round() as i32;
        let x1 = x + ((i + 1) as f32 * step).round() as i32;
        let n0 = (values[i] - min_v) / span;
        let n1 = (values[i + 1] - min_v) / span;
        let y0 = y + h - (n0 * h as f32).round() as i32;
        let y1 = y + h - (n1 * h as f32).round() as i32;
        canvas.draw_line(x0, y0, x1, y1, color, 2);
    }
}

pub fn render_draw_commands(canvas: &mut Canvas, atlas: &mut FontAtlas, commands: &[DrawCmd]) {
    for cmd in commands {
        match cmd {
            DrawCmd::Clear { color } => {
                let c = color
                    .as_deref()
                    .map(Color::parse_name_or_hex)
                    .unwrap_or(Color::BLACK);
                canvas.clear(c);
            }
            DrawCmd::Rect {
                x,
                y,
                w,
                h,
                color,
                fill,
            } => {
                let c = Color::parse_name_or_hex(color);
                if *fill {
                    canvas.fill_rect(*x, *y, *w, *h, c);
                } else {
                    canvas.stroke_rect(*x, *y, *w, *h, c, 2);
                }
            }
            DrawCmd::RoundRect {
                x,
                y,
                w,
                h,
                radius,
                color,
                fill,
            } => {
                let c = Color::parse_name_or_hex(color);
                if *fill {
                    canvas.fill_round_rect(*x, *y, *w, *h, *radius, c);
                } else {
                    canvas.stroke_round_rect(*x, *y, *w, *h, *radius, c);
                }
            }
            DrawCmd::Line {
                x0,
                y0,
                x1,
                y1,
                color,
                thickness,
            } => {
                canvas.draw_line(*x0, *y0, *x1, *y1, Color::parse_name_or_hex(color), *thickness);
            }
            DrawCmd::Circle {
                cx,
                cy,
                r,
                color,
                fill,
            } => {
                let c = Color::parse_name_or_hex(color);
                if *fill {
                    canvas.fill_circle(*cx, *cy, *r, c);
                } else {
                    canvas.draw_circle(*cx, *cy, *r, c);
                }
            }
            DrawCmd::Text {
                x,
                y,
                text,
                size,
                color,
                bold,
                mono,
            } => {
                let c = color
                    .as_deref()
                    .map(Color::parse_name_or_hex)
                    .unwrap_or(Color::WHITE);
                let face = if *mono {
                    FontFace::Mono
                } else if *bold {
                    FontFace::Bold
                } else {
                    FontFace::Regular
                };
                canvas.draw_text(atlas, *x, *y, text, *size, c, face);
            }
            DrawCmd::Icon {
                name,
                x,
                y,
                size,
                color,
            } => {
                let c = color
                    .as_deref()
                    .map(Color::parse_name_or_hex)
                    .unwrap_or(Color::CYAN);
                canvas.draw_icon(name, *x, *y, *size, c);
            }
            DrawCmd::ProgressBar {
                x,
                y,
                w,
                h,
                value,
                color,
            } => {
                let c = color
                    .as_deref()
                    .map(Color::parse_name_or_hex)
                    .unwrap_or(Color::CYAN);
                canvas.draw_progress_bar(*x, *y, *w, *h, *value, c);
            }
            DrawCmd::Bitmap {
                x,
                y,
                w,
                h,
                rgba_b64,
            } => {
                if let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(rgba_b64) {
                    canvas.draw_bitmap_rgba(*x, *y, *w, *h, &raw);
                }
            }
        }
    }
}
