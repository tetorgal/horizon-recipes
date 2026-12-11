//! The machines Create's categories are drawn with: small isometric dioramas, as JEI's Create
//! add-on shows them (mixer over basin, press over depot…). Pure data; `lib.rs` turns it into a
//! `Scene`, giving block entities the data that makes their parts turn and move.

/// How a block in a scene moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anim {
    Still,
    /// Its kinetic parts turn (cogs, millstone, fan, saw, wheels).
    Spin,
    /// A mixer's head goes down into the basin, stirs, comes back up.
    Mixer,
    /// A press's head stamps down and back.
    Press,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub pos: [i32; 3],
    /// A block state as `/setblock` takes it.
    pub state: &'static str,
    /// Its block entity's type, when it has one to draw.
    pub entity: Option<&'static str>,
    pub anim: Anim,
}

const fn part(pos: [i32; 3], state: &'static str, entity: Option<&'static str>, anim: Anim) -> Part {
    Part { pos, state, entity, anim }
}

const BASIN: Part = part([0, 0, 0], "create:basin", Some("create:basin"), Anim::Still);
const DEPOT: Part = part([0, 0, 0], "create:depot", Some("create:depot"), Anim::Still);
const BURNER: Part = part([0, -1, 0], "create:blaze_burner", Some("create:blaze_burner"), Anim::Still);

/// The scene for a category, `heated` adding a blaze burner under a basin.
pub fn preset(kind: &str, heated: bool) -> Option<Vec<Part>> {
    let mixer = part([0, 2, 0], "create:mechanical_mixer", Some("create:mechanical_mixer"), Anim::Mixer);
    let press = part([0, 2, 0], "create:mechanical_press[facing=north]", Some("create:mechanical_press"), Anim::Press);
    let mut parts = match kind {
        "create:mixing" => vec![mixer, BASIN],
        "create:compacting" => vec![press, BASIN],
        "create:pressing" => vec![press, DEPOT],
        "create:deploying" | "create:item_application" => {
            vec![part([0, 2, 0], "create:deployer[facing=down]", Some("create:deployer"), Anim::Spin), DEPOT]
        }
        "create:filling" => vec![part([0, 2, 0], "create:spout", Some("create:spout"), Anim::Still), DEPOT],
        "create:emptying" => vec![part([0, 0, 0], "create:item_drain", Some("create:item_drain"), Anim::Still)],
        "create:milling" => vec![part([0, 0, 0], "create:millstone", Some("create:millstone"), Anim::Spin)],
        "create:crushing" => vec![
            part([0, 0, -1], "create:crushing_wheel[axis=x]", Some("create:crushing_wheel"), Anim::Spin),
            part([0, 0, 1], "create:crushing_wheel[axis=x]", Some("create:crushing_wheel"), Anim::Spin),
        ],
        "create:cutting" => vec![part([0, 0, 0], "create:mechanical_saw[facing=up]", Some("create:mechanical_saw"), Anim::Spin)],
        "create:splashing" => vec![
            part([-1, 0, 0], "create:encased_fan[facing=east]", Some("create:encased_fan"), Anim::Spin),
            part([1, 0, 0], "minecraft:water", None, Anim::Still),
        ],
        "create:haunting" => vec![
            part([-1, 0, 0], "create:encased_fan[facing=east]", Some("create:encased_fan"), Anim::Spin),
            part([1, -1, 0], "minecraft:soul_soil", None, Anim::Still),
            part([1, 0, 0], "minecraft:soul_fire", None, Anim::Still),
        ],
        // Mechanical crafting keeps its big grid instead: no room for a machine.
        _ => return None,
    };
    if heated && parts.contains(&BASIN) {
        parts.push(BURNER);
    }
    Some(parts)
}

/// A sequenced assembly step's machine: the deployer and spout over a depot, the press alone.
pub fn step_preset(kind: &str) -> Option<Vec<Part>> {
    match kind {
        "create:pressing" => Some(vec![part([0, 2, 0], "create:mechanical_press[facing=north]", Some("create:mechanical_press"), Anim::Press)]),
        _ => preset(kind, false),
    }
}

/// The one mechanical crafter its recipe page shows, cogs turning.
pub fn crafter_scene() -> Vec<Part> {
    vec![part([0, 0, 0], "create:mechanical_crafter[facing=north]", Some("create:mechanical_crafter"), Anim::Spin)]
}

/// The middle of the parts' blocks and their largest extent, for the camera.
pub fn bounds(parts: &[Part]) -> ([f32; 3], f32) {
    let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
    for p in parts {
        for a in 0..3 {
            lo[a] = lo[a].min(p.pos[a]);
            hi[a] = hi[a].max(p.pos[a] + 1);
        }
    }
    let center = [0, 1, 2].map(|a| (lo[a] + hi[a]) as f32 / 2.0);
    let extent = (0..3).map(|a| (hi[a] - lo[a]) as f32).fold(1.0, f32::max);
    (center, extent)
}

/// The mixer's `(Ticks, Since)` at game time `now` so its head loops: down for 20 ticks, stirs,
/// back up by 40, then a rest (Create's client counts on from the pair the server sent).
pub fn mixer_cycle(now: i64) -> (i32, i64) {
    let e = now.rem_euclid(56);
    if e <= 20 { (0, now - e) } else { (21, now - (e - 21)) }
}

/// The press's `(Ticks, Since)` at `now`, at 64 rpm (8 progress a tick, half a stroke at 120).
pub fn press_cycle(now: i64) -> (i32, i64) {
    let e = now.rem_euclid(44);
    if e < 15 { (0, now - e) } else { (120, now - (e - 15)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heated_mixing_adds_a_burner_and_bounds_cover_it() {
        let p = preset("create:mixing", true).unwrap();
        assert!(p.contains(&BURNER));
        let (c, e) = bounds(&p);
        assert_eq!(c, [0.5, 1.0, 0.5]);
        assert_eq!(e, 4.0);
        assert!(preset("create:pressing", true).unwrap().iter().all(|x| x != &BURNER));
    }

    #[test]
    fn cycles_restart() {
        assert_eq!(mixer_cycle(56), (0, 56));
        assert_eq!(mixer_cycle(56 + 30), (21, 56 + 21));
        assert_eq!(press_cycle(44 + 20), (120, 44 + 15));
    }
}
