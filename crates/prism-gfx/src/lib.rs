pub mod canvas;
pub mod dsl;
pub mod renderer;

pub use canvas::{Canvas, FontAtlas, FontFace};
pub use dsl::{Color, DrawCmd, ListItem, ScreenSpec, StatusStrip, UiBlock};
pub use renderer::{render_draw_commands, render_screen, FOOTER_H, SAFE_X, SAFE_Y, STATUS_H};

#[cfg(test)]
mod tests {
    use super::*;
    use prism_hal::framebuffer_to_png;

    fn non_black_pixels(c: &Canvas) -> usize {
        c.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] > 0 || px[1] > 0 || px[2] > 0)
            .count()
    }

    #[test]
    fn renders_all_screen_spec_variants_to_png() {
        let mut canvas = Canvas::new();
        let mut atlas = FontAtlas::new();
        let status = StatusStrip::default();

        let specs = vec![
            ScreenSpec::Card {
                title: "PrismOS".into(),
                body: "Offline-first wearable OS for Google Glass XE.".into(),
                subtitle: Some("READY".into()),
                footer: Some("Swipe > timeline".into()),
                accent: Some("cyan".into()),
                icon: Some("clock".into()),
                progress: Some(0.6),
            },
            ScreenSpec::Metric {
                title: "CPU Temp".into(),
                value: "38.4".into(),
                unit: Some("C".into()),
                subtitle: Some("Nominal".into()),
                footer: None,
                accent: Some("green".into()),
                progress: None,
                sparkline: vec![34.0, 35.0, 36.5, 38.4, 37.9],
            },
            ScreenSpec::List {
                title: "Apps".into(),
                items: vec![ListItem {
                    id: "timer".into(),
                    label: "Timer".into(),
                    detail: Some("Lua".into()),
                    icon: Some("timer".into()),
                    badge: Some("LIVE".into()),
                }],
                selected: 0,
                footer: None,
                accent: None,
            },
            ScreenSpec::Composite {
                title: Some("Dashboard".into()),
                blocks: vec![
                    UiBlock::Heading {
                        text: "Status".into(),
                        color: None,
                    },
                    UiBlock::Metric {
                        label: "Battery".into(),
                        value: "82".into(),
                        unit: Some("%".into()),
                        accent: Some("green".into()),
                    },
                    UiBlock::Progress {
                        label: Some("Charge".into()),
                        value: 0.82,
                        accent: None,
                    },
                ],
                footer: None,
                accent: None,
            },
            ScreenSpec::Canvas {
                show_status: true,
                footer: Some("Custom canvas".into()),
                commands: vec![
                    DrawCmd::RoundRect {
                        x: 40,
                        y: 80,
                        w: 220,
                        h: 120,
                        radius: 12,
                        color: "cyan".into(),
                        fill: false,
                    },
                    DrawCmd::Text {
                        x: 60,
                        y: 120,
                        text: "HUD OK".into(),
                        size: 28.0,
                        color: Some("white".into()),
                        bold: true,
                        mono: false,
                    },
                ],
            },
        ];

        for spec in &specs {
            render_screen(&mut canvas, &mut atlas, spec, &status, Some((0, 3)), None);
            assert!(non_black_pixels(&canvas) > 500);
            let png = framebuffer_to_png(&canvas.rgba).unwrap();
            assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        }
    }
}
