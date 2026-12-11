//! The look of the recipe window: JEI's frame (rounded pixel corners, tabs joined to the
//! window, flat bars, small arrow buttons) and Create's recipe cards (light slots, a soft
//! shadow under the machine, the white curved arrow).
use mod_api::DrawContext;

const FACE: u32 = 0xFFC6C6C6;
const LIGHT: u32 = 0xFFFFFFFF;
const SHADE: u32 = 0xFF555555;
const OUTLINE: u32 = 0xFF000000;
const SHADOW: u32 = 0x40000000;

/// A raised panel with pixel-rounded corners: a 1 px black outline missing its corner pixels,
/// a 2 px bevel (white top and left, dark bottom and right, corners cut), then the face.
/// `open_bottom` leaves the bottom edge off (a tab joining the window).
fn rounded(d: &mut dyn DrawContext, [x, y, w, h]: [f32; 4], face: u32, open_bottom: bool) {
    let b = if open_bottom { 0.0 } else { 1.0 };
    // Outline: four edges, each a pixel short of the corners.
    d.fill([x + 1.0, y, w - 2.0, 1.0], OUTLINE);
    d.fill([x, y + 1.0, 1.0, h - 1.0 - b], OUTLINE);
    d.fill([x + w - 1.0, y + 1.0, 1.0, h - 1.0 - b], OUTLINE);
    if !open_bottom {
        d.fill([x + 1.0, y + h - 1.0, w - 2.0, 1.0], OUTLINE);
    }
    // The inside corner pixels of the outline make the curve.
    d.fill([x + 1.0, y + 1.0, 1.0, 1.0], OUTLINE);
    d.fill([x + w - 2.0, y + 1.0, 1.0, 1.0], OUTLINE);
    if !open_bottom {
        d.fill([x + 1.0, y + h - 2.0, 1.0, 1.0], OUTLINE);
        d.fill([x + w - 2.0, y + h - 2.0, 1.0, 1.0], OUTLINE);
    }
    // Bevel and face.
    let ih = h - 2.0 - b * 2.0;
    d.fill([x + 2.0, y + 1.0, w - 4.0, 2.0], LIGHT);
    d.fill([x + 1.0, y + 2.0, 2.0, ih], LIGHT);
    d.fill([x + w - 3.0, y + 3.0, 2.0, ih - 1.0 + b], if open_bottom { LIGHT } else { SHADE });
    if !open_bottom {
        d.fill([x + 3.0, y + h - 3.0, w - 5.0, 2.0], SHADE);
        d.fill([x + 2.0, y + h - 3.0, 1.0, 1.0], FACE); // where light meets shade
        d.fill([x + w - 3.0, y + 2.0, 1.0, 1.0], FACE);
    }
    d.fill([x + 3.0, y + 3.0, w - 6.0, h - 6.0 + if open_bottom { 3.0 } else { 0.0 }], face);
}

pub fn window(d: &mut dyn DrawContext, rect: [f32; 4]) {
    rounded(d, rect, FACE, false);
}

/// A category tab. The selected one is drawn after the window and runs into it (its face
/// covers the window's top border); the others sit lower and darker, behind the window.
pub fn tab(d: &mut dyn DrawContext, [x, y, w, h]: [f32; 4], selected: bool) {
    if selected {
        rounded(d, [x, y, w, h], FACE, true);
        // Over the window's top border: the face carries on into the window.
        d.fill([x + 1.0, y + h - 4.0, 2.0, 7.0], LIGHT);
        d.fill([x + 3.0, y + h - 4.0, w - 6.0, 7.0], FACE);
        d.fill([x + w - 3.0, y + h - 4.0, 2.0, 4.0], LIGHT);
    } else {
        rounded(d, [x, y + 3.0, w, h - 3.0], 0xFF8B8B8B, true);
    }
}

/// A flat mid-grey bar behind a title or the page number.
pub fn bar(d: &mut dyn DrawContext, rect: [f32; 4]) {
    d.fill(rect, 0xFF8B8B8B);
}

/// A recipe's card: a light raised edge, no inset, gently rounded.
pub fn recipe_box(d: &mut dyn DrawContext, [x, y, w, h]: [f32; 4]) {
    d.fill([x + 1.0, y, w - 2.0, 1.0], LIGHT);
    d.fill([x, y + 1.0, 1.0, h - 2.0], LIGHT);
    d.fill([x + 1.0, y + h - 1.0, w - 2.0, 1.0], 0xFFA0A0A0);
    d.fill([x + w - 1.0, y + 1.0, 1.0, h - 2.0], 0xFFA0A0A0);
    d.fill([x + 1.0, y + 1.0, w - 2.0, h - 2.0], 0xFFD6D6D6);
}

/// Vanilla's slot: dark top-left, white bottom-right, grey inside.
pub fn slot(d: &mut dyn DrawContext, [x, y]: [f32; 2]) {
    d.fill([x, y, 18.0, 18.0], 0xFF373737);
    d.fill([x + 1.0, y + 1.0, 17.0, 17.0], LIGHT);
    d.fill([x + 1.0, y + 1.0, 16.0, 16.0], 0xFF8B8B8B);
}

/// Create's slot: a light square barely set off from the card.
pub fn subtle_slot(d: &mut dyn DrawContext, [x, y]: [f32; 2], size: f32) {
    d.fill([x, y, size, size], 0xFFB0B0B0);
    d.fill([x + 1.0, y + 1.0, size - 2.0, size - 2.0], 0xFFBDBDBD);
}

/// A soft ellipse under a machine, one fill per row.
pub fn ellipse_shadow(d: &mut dyn DrawContext, [x, y, w, h]: [f32; 4]) {
    let (cx, cy, rx, ry) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
    let rows = h as i32;
    for i in 0..rows {
        let dy = (y + i as f32 + 0.5 - cy) / ry;
        let half = rx * (1.0 - dy * dy).max(0.0).sqrt();
        if half >= 1.0 {
            d.fill([(cx - half).round(), y + i as f32, (2.0 * half).round(), 1.0], SHADOW);
        }
    }
}

/// A straight white "makes" arrow pointing right, with a soft shadow; 9 high.
pub fn arrow(d: &mut dyn DrawContext, [x, y]: [f32; 2], len: f32) {
    for (off, c) in [(1.0, SHADOW), (0.0, 0xFFF0F0F0)] {
        d.fill([x + off, y + 3.0 + off, len - 5.0, 3.0], c);
        for i in 0..5 {
            let i = i as f32;
            d.fill([x + len - 5.0 + i + off, y + i + off, 1.0, 9.0 - 2.0 * i], c);
        }
    }
}

/// Create's curved arrow: right from `from`, a rounded bend, then down to `to` with a head.
pub fn curved_arrow(d: &mut dyn DrawContext, from: [f32; 2], to: [f32; 2]) {
    let r = 3.0; // the bend's radius
    for (off, c) in [(1.0, SHADOW), (0.0, 0xFFF4F4F4)] {
        let (fx, fy, tx, ty) = (from[0] + off, from[1] + off, to[0] + off, to[1] + off);
        let corner = tx - 1.0;
        d.fill([fx, fy, (corner - r - fx).max(0.0), 2.0], c);
        // The bend: three steps.
        d.fill([corner - r, fy, 2.0, 2.0], c);
        d.fill([corner - r + 2.0, fy + 1.0, 1.0, 2.0], c);
        d.fill([corner - 1.0, fy + 2.0, 2.0, 2.0], c);
        let down = fy + r + 1.0;
        d.fill([corner, down, 2.0, (ty - 4.0 - down).max(0.0)], c);
        // The head, pointing down.
        for i in 0..4 {
            let i = i as f32;
            d.fill([corner - 3.0 + i, ty - 4.0 + i, 8.0 - 2.0 * i, 1.0], c);
        }
    }
}

/// The shapeless mark: two crossed arrows, 9 by 9.
pub fn shapeless(d: &mut dyn DrawContext, [x, y]: [f32; 2]) {
    let c = 0xFF707070;
    for i in 0..8 {
        let i = i as f32;
        d.fill([x + i, y + i, 1.0, 1.0], c);
        d.fill([x + i, y + 7.0 - i, 1.0, 1.0], c);
    }
    d.fill([x + 5.0, y, 3.0, 1.0], c);
    d.fill([x + 7.0, y, 1.0, 3.0], c);
    d.fill([x + 5.0, y + 7.0, 3.0, 1.0], c);
    d.fill([x + 7.0, y + 5.0, 1.0, 3.0], c);
}

/// JEI's small button: raised grey, no black outline, a solid triangle (`<`, `>`) or a plus.
pub fn button(d: &mut dyn DrawContext, [x, y, w, h]: [f32; 4], label: &str, hover: bool) {
    let face = if hover { 0xFFA8B4E0 } else { 0xFFA0A0A0 };
    d.fill([x, y, w, h], 0xFF6E6E6E);
    d.fill([x, y, w - 1.0, h - 1.0], 0xFFDDDDDD);
    d.fill([x + 1.0, y + 1.0, w - 2.0, h - 2.0], face);
    let ink = 0xFFFFFFFF;
    let (cx, cy) = ((x + w / 2.0).floor(), (y + h / 2.0).floor());
    match label {
        "<" | ">" => {
            // A filled triangle, 4 wide and 7 high, one column per step.
            for i in 0..4 {
                let i = i as f32;
                let col = if label == ">" { cx - 2.0 + i } else { cx + 1.0 - i };
                d.fill([col, cy - 3.0 + i, 1.0, 7.0 - 2.0 * i], ink);
            }
        }
        "+" => {
            d.fill([cx - 3.0, cy - 1.0, 7.0, 2.0], ink);
            d.fill([cx - 1.0, cy - 3.0, 2.0, 7.0], ink);
        }
        other => {
            let tw = d.text_width(other);
            d.text(other, [x + (w - tw) / 2.0, y + (h - 8.0) / 2.0], ink, true);
        }
    }
}

/// A leftover's slot: a fine grey checkerboard; "?" stands for the whole pool.
pub fn chance_slot(d: &mut dyn DrawContext, [x, y]: [f32; 2], unknown: bool) {
    d.fill([x, y, 18.0, 18.0], 0xFFB0B0B0);
    for row in 0..8 {
        for col in 0..8 {
            let c = if (row + col) % 2 == 0 { 0xFFB8B8B8 } else { 0xFFC8C8C8 };
            d.fill([x + 1.0 + col as f32 * 2.0, y + 1.0 + row as f32 * 2.0, 2.0, 2.0], c);
        }
    }
    if unknown {
        let tw = d.text_width("?");
        d.text("?", [x + (18.0 - tw) / 2.0, y + 5.0], 0xFFFFFFFF, true);
    }
}

/// The loop mark (a ring with a gap and a head) and its "xN", in grey.
pub fn loop_icon(d: &mut dyn DrawContext, [x, y]: [f32; 2], text: &str) {
    let c = 0xFF808080;
    // A 7 by 7 ring, open at its top right.
    d.fill([x + 2.0, y, 2.0, 1.0], c);
    d.fill([x + 1.0, y + 1.0, 1.0, 1.0], c);
    d.fill([x, y + 2.0, 1.0, 3.0], c);
    d.fill([x + 1.0, y + 5.0, 1.0, 1.0], c);
    d.fill([x + 2.0, y + 6.0, 3.0, 1.0], c);
    d.fill([x + 5.0, y + 5.0, 1.0, 1.0], c);
    d.fill([x + 6.0, y + 2.0, 1.0, 3.0], c);
    // The head, on the gap.
    d.fill([x + 4.0, y, 3.0, 1.0], c);
    d.fill([x + 5.0, y + 1.0, 1.0, 1.0], c);
    d.text(text, [x + 9.0, y], c, false);
}
