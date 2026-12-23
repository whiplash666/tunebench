//! A table drawn as a surface that can be turned with the mouse.

use crate::table::{axis_number, colour};
use crate::tune::{axis_pos, Table};
use crate::lang::tr;
use eframe::egui::{self, pos2, Align2, Color32, FontId, Mesh, Pos2, Sense, Shape, Stroke};

pub struct View3d {
    yaw: f32,
    pitch: f32,
    zoom: f32,
}

impl Default for View3d {
    fn default() -> Self {
        View3d { yaw: -0.65, pitch: 0.55, zoom: 1.0 }
    }
}

impl View3d {
    pub fn show(&mut self, ui: &mut egui::Ui, t: &Table, names: (&str, &str), selection: (usize, usize, usize, usize), live: Option<(f32, f32)>) {
        let (resp, p) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let rect = resp.rect;
        p.rect_filled(rect, 6.0, Color32::from_rgb(14, 16, 21));
        if resp.dragged() {
            let d = resp.drag_delta();
            self.yaw += d.x * 0.01;
            self.pitch = (self.pitch + d.y * 0.01).clamp(0.0, 1.55);
        }
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta().y);
            self.zoom = (self.zoom * (1.0 + scroll * 0.002)).clamp(0.4, 2.5);
        }
        if resp.double_clicked() {
            *self = View3d::default();
        }

        let (lo, hi) = t.range();
        let span = (hi - lo).max(1e-3);
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let scale = rect.width().min(rect.height() * 1.25) * 0.30 * self.zoom;
        let centre = rect.center();
        // x = rpm, y = load (into the screen), z = height. Returns screen point and depth.
        let project = |x: f32, y: f32, z: f32| -> (Pos2, f32) {
            let rx = x * cy - y * sy;
            let ry = x * sy + y * cy;
            let up = z * cp + ry * sp;
            let depth = ry * cp - z * sp;
            (pos2(centre.x + rx * scale, centre.y - up * scale), depth)
        };
        let nx = t.nx();
        let ny = t.ny();
        let gx = |c: f32| c / (nx - 1) as f32 * 2.0 - 1.0;
        let gy = |r: f32| r / (ny - 1) as f32 * 2.0 - 1.0;
        let gz = |v: f32| (v - lo) / span * 0.9 - 0.45;

        let floor = -0.55;
        let grid = Stroke::new(1.0, Color32::from_gray(55));
        for i in 0..=4 {
            let k = i as f32 / 2.0 - 1.0;
            p.line_segment([project(k, -1.0, floor).0, project(k, 1.0, floor).0], grid);
            p.line_segment([project(-1.0, k, floor).0, project(1.0, k, floor).0], grid);
        }

        let (c0, c1, r0, r1) = selection;
        let mut quads: Vec<(f32, Vec<Pos2>, Color32)> = Vec::with_capacity((nx - 1) * (ny - 1));
        for r in 0..ny - 1 {
            for c in 0..nx - 1 {
                let corners = [(c, r), (c + 1, r), (c + 1, r + 1), (c, r + 1)];
                let mut pts = Vec::with_capacity(4);
                let (mut depth, mut avg) = (0.0, 0.0);
                for (cc, rr) in corners {
                    let v = t.get(cc, rr);
                    let (s, d) = project(gx(cc as f32), gy(rr as f32), gz(v));
                    pts.push(s);
                    depth += d;
                    avg += v;
                }
                quads.push((depth, pts, colour(avg / 4.0, lo, hi)));
            }
        }
        quads.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, pts, fill) in quads {
            // The quad is rarely flat, so fill it as two triangles. A plain mesh
            // and single edges avoid the spikes seen when a quad is edge-on.
            let mut mesh = Mesh::default();
            for &pt in &pts {
                mesh.colored_vertex(pt, fill);
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            p.add(Shape::mesh(mesh));
            let edge = Stroke::new(0.7, Color32::from_rgba_unmultiplied(0, 0, 0, 140));
            for i in 0..4 {
                p.line_segment([pts[i], pts[(i + 1) % 4]], edge);
            }
        }

        for r in r0..=r1 {
            for c in c0..=c1 {
                let s = project(gx(c as f32), gy(r as f32), gz(t.get(c, r))).0;
                p.circle_filled(s, 2.5, Color32::WHITE);
            }
        }
        if let Some((rpm, load)) = live {
            let (c, fx) = axis_pos(&t.x, rpm);
            let (r, fy) = axis_pos(&t.y, load);
            let (x, y) = (gx(c as f32 + fx), gy(r as f32 + fy));
            let top = project(x, y, gz(t.lookup(rpm, load))).0;
            p.line_segment([project(x, y, floor).0, top], Stroke::new(1.0, Color32::WHITE));
            p.circle_filled(top, 5.0, Color32::WHITE);
            p.circle_stroke(top, 5.0, Stroke::new(1.5, Color32::BLACK));
        }

        let font = FontId::proportional(11.5);
        let ink = Color32::from_gray(190);
        let label = |x: f32, y: f32, text: String| {
            p.text(project(x, y, floor - 0.08).0, Align2::CENTER_CENTER, text, font.clone(), ink);
        };
        label(0.0, -1.18, names.0.into());
        label(-1.0, -1.12, axis_number(t.x[0]));
        label(1.0, -1.12, axis_number(t.x[nx - 1]));
        label(1.2, 0.0, names.1.into());
        label(1.14, -0.88, axis_number(t.y[0]));
        label(1.14, 1.0, axis_number(t.y[ny - 1]));
        p.text(
            rect.left_top() + egui::vec2(10.0, 8.0),
            Align2::LEFT_TOP,
            tr("Drag to turn · scroll to zoom · double-click to reset"),
            font.clone(),
            Color32::from_gray(120),
        );
    }
}
