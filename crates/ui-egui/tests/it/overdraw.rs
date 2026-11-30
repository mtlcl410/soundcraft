use egui::epaint::Primitive;
use egui::{Pos2, RawInput, Rect, vec2};
use soundcraft_ui_egui::{Services, SoundApp};

/// The area of all triangles one frame of `app` draws, as a multiple of the window's area.
fn painted_per_window_area(app: &mut SoundApp) -> f32 {
    let ctx = egui::Context::default();
    soundcraft_ui_egui::framework::install_headless(&ctx);
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0));
    let mut last = None;
    for _ in 0..4 {
        let mut out = ctx.run_ui(RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
        last = Some(out);
    }
    let out = last.unwrap();
    let mut area = 0.0;
    for clipped in ctx.tessellate(out.shapes, out.pixels_per_point) {
        let Primitive::Mesh(mesh) = clipped.primitive else { continue };
        for t in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| mesh.vertices[i as usize].pos);
            area += ((b - a).x * (c - a).y - (b - a).y * (c - a).x).abs() * 0.5;
        }
    }
    area / screen.area()
}

/// A renderer without a GPU (WARP on Windows) pays for every pixel each fill covers, so the Edit window paints its
/// background once and not under what covers it (#405).
#[test]
fn the_edit_window_paints_little_more_than_its_area() {
    let empty = painted_per_window_area(&mut SoundApp::new(soundcraft_engine::Engine::default(), None, Services::default()));
    assert!(empty < 1.8, "an empty session paints {empty:.2} times the window's area");
    let demo = painted_per_window_area(&mut SoundApp::new(soundcraft_engine::demo::demo_engine(), None, Services::default()));
    assert!(demo < 2.6, "the demo session paints {demo:.2} times the window's area");
}
