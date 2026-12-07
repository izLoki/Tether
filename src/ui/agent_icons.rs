//! Agent marks shared by the activity strip, launch cards and session rows. Claude's
//! starburst and Prisma Code's prism are painted; Codex uses the OpenAI blossom from its
//! official desktop app.
//! The bundled SVG is rendered at the display's pixel scale and tinted for the theme.

use std::f32::consts::{PI, TAU};

use eframe::egui::{self, Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2};

use crate::agents::AgentKind;
use crate::theme;

/// Claude's terracotta orange (#D97757).
pub const CLAUDE_ORANGE: Color32 = Color32::from_rgb(0xD9, 0x77, 0x57);
/// Prisma's aqua (#22D3EE), for dark themes; light themes get a deeper teal.
pub const PRISMA_AQUA: Color32 = Color32::from_rgb(0x22, 0xD3, 0xEE);
const PRISMA_TEAL: Color32 = Color32::from_rgb(0x08, 0x91, 0xB2);
/// Rays of the Claude starburst (alternating long / short).
const CLAUDE_RAYS: usize = 10;

/// The colour of an agent's mark in the current theme.
pub fn color(kind: AgentKind) -> Color32 {
    match kind {
        AgentKind::Claude => CLAUDE_ORANGE,
        // Neutral like the brand mark; the text colour reads in light and dark themes.
        AgentKind::Codex => theme::text(),
        AgentKind::Prisma => prisma_color(theme::surface()),
        _ => theme::hue_color(kind.hue()),
    }
}

/// Paints the agent's mark centred in `rect` (square works best).
pub fn paint(p: &Painter, rect: Rect, kind: AgentKind, alpha: f32) {
    let c = color(kind).gamma_multiply(alpha);
    let size = rect.width().min(rect.height());
    let center = rect.center();
    match kind {
        AgentKind::Claude => starburst(p, center, size * 0.5, c),
        AgentKind::Codex => codex_mark(p, center, size * 0.46, c),
        AgentKind::Prisma => prism(p, center, size * 0.5, c),
        _ => sparkle(p, center, size * 0.5, c),
    }
}

/// Tapered rays around a small hub: Claude Code's asterisk-like mark.
fn starburst(p: &Painter, center: Pos2, radius: f32, c: Color32) {
    let base_half = (radius * 0.13).max(0.7);
    for i in 0..CLAUDE_RAYS {
        let a = TAU * i as f32 / CLAUDE_RAYS as f32 - PI / 2.0;
        let dir = Vec2::angled(a);
        let perp = Vec2::new(-dir.y, dir.x);
        let len = if i % 2 == 0 { radius } else { radius * 0.78 };
        let inner = center + dir * radius * 0.18;
        let tip = center + dir * len;
        let pts = vec![inner + perp * base_half, tip + perp * base_half * 0.35, tip - perp * base_half * 0.35, inner - perp * base_half];
        p.add(Shape::convex_polygon(pts, c, Stroke::NONE));
    }
    p.circle_filled(center, radius * 0.2, c);
}

/// Prisma's aqua on a dark background, the deeper teal on a light one.
fn prisma_color(background: Color32) -> Color32 {
    let luma = 0.299 * f32::from(background.r()) + 0.587 * f32::from(background.g()) + 0.114 * f32::from(background.b());
    if luma > 150.0 { PRISMA_TEAL } else { PRISMA_AQUA }
}

/// Prisma Code's mark: a cut prism seen from the front, its ridge left of centre so the
/// lit face is narrow and the shaded one wide, with a facet under the girdle.
fn prism(p: &Painter, center: Pos2, radius: f32, c: Color32) {
    let at = |x: f32, y: f32| center + Vec2::new(x, y) * radius;
    let (top, bottom) = (at(0.0, -0.95), at(0.0, 0.95));
    let (left, right) = (at(-0.82, -0.12), at(0.82, -0.12));
    let ridge = at(-0.22, -0.12);
    let face = |pts: [Pos2; 3], alpha: f32| {
        p.add(Shape::convex_polygon(pts.to_vec(), c.gamma_multiply(alpha), Stroke::NONE));
    };
    face([top, left, ridge], 1.0);
    face([top, ridge, right], 0.62);
    face([left, bottom, ridge], 0.78);
    face([ridge, bottom, right], 0.42);
}

/// The actual brand mark, shared by the activity strip, session rows and launch cards.
fn codex_mark(p: &Painter, center: Pos2, radius: f32, c: Color32) {
    let rect = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
    let pixels = (rect.width() * p.ctx().pixels_per_point()).ceil().max(24.0) as u32;
    let key = egui::Id::new(("codex_brand_mark", pixels));
    let cached = p.ctx().data(|d| d.get_temp::<egui::TextureHandle>(key));
    let texture = cached.unwrap_or_else(|| {
        let image = egui_extras::image::load_svg_bytes_with_size(
            include_bytes!("../../assets/agents/codex.svg"),
            egui::load::SizeHint::Height(pixels),
            &Default::default(),
        )
        .expect("bundled Codex brand SVG");
        let texture = p.ctx().load_texture(format!("codex-brand-{pixels}"), image, egui::TextureOptions::LINEAR);
        p.ctx().data_mut(|d| d.insert_temp(key, texture.clone()));
        texture
    });
    p.image(texture.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), c);
}

/// A four-point star with a small companion.
fn sparkle(p: &Painter, center: Pos2, radius: f32, c: Color32) {
    // Two thin diamonds (each convex) make the four points.
    let star = |o: Pos2, r: f32| {
        let k = r * 0.3;
        let tall = vec![o + Vec2::new(0.0, -r), o + Vec2::new(k, 0.0), o + Vec2::new(0.0, r), o + Vec2::new(-k, 0.0)];
        let wide = vec![o + Vec2::new(-r, 0.0), o + Vec2::new(0.0, -k), o + Vec2::new(r, 0.0), o + Vec2::new(0.0, k)];
        p.add(Shape::convex_polygon(tall, c, Stroke::NONE));
        p.add(Shape::convex_polygon(wide, c, Stroke::NONE));
    };
    star(center + Vec2::new(-radius * 0.12, radius * 0.12), radius * 0.86);
    star(center + Vec2::new(radius * 0.62, -radius * 0.62), radius * 0.32);
}

/// An agent mark as a widget of `size` points (agents panel, menus).
pub fn icon(ui: &mut egui::Ui, kind: AgentKind, size: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    paint(ui.painter(), rect, kind, 1.0);
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_agent_has_a_visible_colour() {
        for k in AgentKind::ALL {
            assert!(color(k).a() > 0, "{k:?}");
        }
        assert_eq!(color(AgentKind::Claude), CLAUDE_ORANGE);
    }

    /// The "+" menu writes the glyph as text, so it has to be in the bundled fonts
    /// (most geometric shapes are not: a missing one shows as an empty box).
    #[test]
    fn prisma_glyph_is_in_the_bundled_fonts_and_its_own() {
        let ctx = egui::Context::default();
        let mut known = false;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            known = ui.fonts_mut(|f| f.has_glyphs(&egui::FontId::proportional(13.0), AgentKind::Prisma.glyph()));
        });
        out.textures_delta.clear();
        assert!(known, "Prisma Code's glyph is not in the bundled fonts");
        let mut others = AgentKind::ALL.into_iter().filter(|k| *k != AgentKind::Prisma);
        assert!(others.all(|k| k.glyph() != AgentKind::Prisma.glyph() && color(k) != color(AgentKind::Prisma)), "glyph and colour are its own");
    }

    #[test]
    fn prisma_is_aqua_on_dark_and_teal_on_light() {
        assert_eq!(prisma_color(Color32::from_rgb(0x12, 0x14, 0x18)), PRISMA_AQUA);
        assert_eq!(prisma_color(Color32::WHITE), PRISMA_TEAL);
        // Neither Claude's orange nor the neutral Codex mark.
        assert!(PRISMA_AQUA.b() > PRISMA_AQUA.r() && PRISMA_TEAL.b() > PRISMA_TEAL.r());
    }
}
