//! The viewer's pure logic: recipe parsing from JSON, the item/recipe index, search, the
//! recipe page's navigation and its layout. No host calls here, so everything is unit-tested.
use std::collections::HashMap;

use serde_json::Value;

// ---------------------------------------------------------------------------------------------
// Parsing: a recipe file into ingredient and result JSON the host resolves.
// ---------------------------------------------------------------------------------------------

/// A recipe as read from its file, before the host resolves ingredients and results.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawRecipe {
    /// Grid width for a shaped recipe (cells row by row, `None` for empty ones); 0 lays the
    /// inputs out as a row.
    pub width: u8,
    /// Each input slot as ingredient JSON text (`"minecraft:stick"`, `"#minecraft:planks"`,
    /// a list), `None` for an empty grid cell.
    pub inputs: Vec<Option<String>>,
    /// Each output as result JSON text (`{"id":…,"count":…}`), with its chance if any.
    pub outputs: Vec<(String, Option<f32>)>,
    /// Lines shown under the recipe: cooking time, heat, fluids.
    pub notes: Vec<String>,
    /// Items the recipe needs beside it but doesn't use up: a blaze burner for heat.
    pub catalysts: Vec<String>,
    /// Create's sequenced assembly: each step, in order.
    pub steps: Vec<RawStep>,
    /// How many times the sequence runs (Create's `loops`); 1 otherwise.
    pub loops: u32,
}

/// One step of a sequenced assembly: what machine, and what it adds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawStep {
    pub kind: String,
    /// The item it adds (ingredient JSON), beside the piece being made.
    pub ingredient: Option<String>,
    /// The fluid a spout pours: id and mB.
    pub fluid: Option<(String, u32)>,
}

/// Reads a recipe file of any type: vanilla's shapes first, then a generic walk that finds the
/// usual field names of mods' own types (Create's `ingredients`/`results`, `heat_requirement`…).
pub fn parse(json: &Value) -> RawRecipe {
    let mut raw = RawRecipe::default();
    let ty = json.get("type").and_then(Value::as_str).unwrap_or("");

    if let (Some(pattern), Some(key)) = (
        json.get("pattern").and_then(Value::as_array),
        json.get("key").and_then(Value::as_object),
    ) {
        let rows: Vec<&str> = pattern.iter().filter_map(Value::as_str).collect();
        let width = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
        raw.width = width.clamp(1, 9) as u8;
        for row in rows {
            let mut cells: Vec<Option<String>> = row
                .chars()
                .map(|c| key.get(&c.to_string()).and_then(ingredient_json))
                .collect();
            cells.resize(width, None);
            raw.inputs.extend(cells);
        }
    } else {
        for field in ["template", "base", "addition"] {
            if let Some(i) = json.get(field).and_then(ingredient_json) {
                raw.inputs.push(Some(i));
            }
        }
        for field in ["ingredients", "ingredient", "inputs", "input", "material"] {
            match json.get(field) {
                Some(Value::Array(list)) if field.ends_with('s') => {
                    for v in list {
                        if let Some(fluid) = fluid_note(v) {
                            raw.notes.push(fluid);
                        } else if let Some(i) = ingredient_json(v) {
                            raw.inputs.push(Some(i));
                        }
                    }
                }
                Some(v) => {
                    if let Some(fluid) = fluid_note(v) {
                        raw.notes.push(fluid);
                    } else if let Some(i) = ingredient_json(v) {
                        raw.inputs.push(Some(i));
                    }
                }
                None => {}
            }
        }
        if ty.ends_with("crafting_shapeless") || ty.ends_with("shapeless") {
            raw.width = 3;
        }
    }

    for field in ["result", "results", "output", "outputs"] {
        match json.get(field) {
            Some(Value::Array(list)) => {
                for v in list {
                    push_output(&mut raw, v);
                }
            }
            Some(v) => push_output(&mut raw, v),
            None => {}
        }
    }

    if let Some(t) = json.get("cookingtime").and_then(Value::as_u64) {
        raw.notes.push(format!("{:.1}s", t as f64 / 20.0));
    } else if let Some(t) = json.get("processing_time").or(json.get("processingTime")).and_then(Value::as_u64) {
        raw.notes.push(format!("{:.1}s", t as f64 / 20.0));
    }
    if let Some(heat) = json.get("heat_requirement").or(json.get("heatRequirement")).and_then(Value::as_str) {
        if heat != "none" {
            raw.notes.push(kind_title(heat));
            raw.catalysts.push("create:blaze_burner".into());
        }
    }
    if json.get("keep_held_item").and_then(Value::as_bool) == Some(true) {
        raw.notes.push("Held item kept".into());
    }
    raw.loops = 1;
    // Create's sequenced assembly: the base item is the input; each step keeps its machine and
    // what it adds beside the piece being made (the transitional item).
    if let Some(steps) = json.get("sequence").and_then(Value::as_array) {
        let transitional_id = json
            .get("transitional_item")
            .and_then(|t| t.get("id").or(t.get("item")))
            .and_then(Value::as_str)
            .map(|s| Value::String(s.to_string()).to_string());
        for step in steps {
            let mut out = RawStep { kind: step.get("type").and_then(Value::as_str).unwrap_or("").to_string(), ..Default::default() };
            for v in step.get("ingredients").and_then(Value::as_array).into_iter().flatten() {
                if let Some(fluid) = fluid_of(v) {
                    out.fluid = Some(fluid);
                } else if let Some(i) = ingredient_json(v).filter(|i| Some(i) != transitional_id.as_ref()) {
                    out.ingredient.get_or_insert(i);
                }
            }
            raw.steps.push(out);
        }
        raw.loops = json.get("loops").and_then(Value::as_u64).unwrap_or(1).max(1) as u32;
        // The chance numbers here are Create's weights, not fractions: the pool shows no percent.
        for o in raw.outputs.iter_mut() {
            o.1 = None;
        }
    }
    raw
}

fn push_output(raw: &mut RawRecipe, v: &Value) {
    if let Some(fluid) = fluid_note(v) {
        raw.notes.push(format!("→ {fluid}"));
    } else if let Some(out) = result_json(v) {
        let chance = v.get("chance").and_then(Value::as_f64).map(|c| c as f32);
        raw.outputs.push((out, chance.filter(|c| *c < 1.0)));
    }
}

/// An ingredient as the JSON text the host reads: a bare id, `#tag`, or a list of them.
/// Older and mods' object forms (`{"item":…}`, `{"tag":…}`) are rewritten to those.
pub fn ingredient_json(v: &Value) -> Option<String> {
    fn one(v: &Value) -> Option<String> {
        match v {
            Value::String(s) => Some(s.clone()),
            Value::Object(o) => {
                if let Some(i) = o.get("item").or(o.get("id")).and_then(Value::as_str) {
                    Some(i.to_string())
                } else {
                    o.get("tag").and_then(Value::as_str).map(|t| format!("#{t}"))
                }
            }
            _ => None,
        }
    }
    match v {
        Value::Array(list) => {
            let all: Vec<Value> = list.iter().filter_map(one).map(Value::String).collect();
            (!all.is_empty()).then(|| Value::Array(all).to_string())
        }
        // A list in the tag syntax must not be wrapped twice.
        other => one(other).map(|s| Value::String(s).to_string()),
    }
}

/// A result as `{"id":…,"count":…}` JSON text, from a bare id or `{"id"|"item":…,"count":…}`.
pub fn result_json(v: &Value) -> Option<String> {
    let (id, count) = match v {
        Value::String(s) => (s.clone(), 1),
        Value::Object(o) => (
            o.get("id").or(o.get("item")).and_then(Value::as_str)?.to_string(),
            o.get("count").and_then(Value::as_u64).unwrap_or(1),
        ),
        _ => return None,
    };
    Some(serde_json::json!({ "id": id, "count": count }).to_string())
}

fn fluid_note(v: &Value) -> Option<String> {
    let (fluid, amount) = fluid_of(v)?;
    let name = fluid.rsplit(':').next().unwrap_or(&fluid).replace('_', " ");
    Some(format!("{amount} mB {name}"))
}

/// A fluid ingredient or result: its id and mB.
fn fluid_of(v: &Value) -> Option<(String, u32)> {
    let o = v.as_object()?;
    // An ingredient names its `fluid`; a result is an `id` with an `amount` (a fluid) instead of a `count`.
    let fluid = match o.get("fluid").or(o.get("fluidTag")).and_then(Value::as_str) {
        Some(f) => f,
        None if o.contains_key("amount") && !o.contains_key("count") => o.get("id").and_then(Value::as_str)?,
        None => return None,
    };
    let amount = o.get("amount").and_then(Value::as_u64).unwrap_or(1000);
    Some((fluid.to_string(), amount as u32))
}

// ---------------------------------------------------------------------------------------------
// The index: items, recipes resolved to item ids, and lookups.
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub name: String,
}

/// A recipe resolved to item ids: what the page draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Display {
    pub id: String,
    pub kind: String,
    pub width: u8,
    /// Each slot's candidates, in display order; empty for an empty cell.
    pub inputs: Vec<Vec<String>>,
    /// (item, count, chance)
    pub outputs: Vec<(String, u32, Option<f32>)>,
    pub notes: Vec<String>,
    pub catalysts: Vec<String>,
    /// A sequenced assembly's steps; empty otherwise.
    pub steps: Vec<Step>,
    pub loops: u32,
}

/// A sequenced assembly step resolved: its machine and what it adds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    pub kind: String,
    /// The added item's candidates; empty when it adds none.
    pub ingredient: Vec<String>,
    pub fluid: Option<(String, u32)>,

}

#[derive(Debug, Default)]
pub struct Index {
    pub items: Vec<Item>,
    pub recipes: Vec<Display>,
    by_output: HashMap<String, Vec<usize>>,
    by_input: HashMap<String, Vec<usize>>,
}

impl Index {
    pub fn new(items: Vec<Item>, recipes: Vec<Display>) -> Self {
        let mut by_output: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_input: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, r) in recipes.iter().enumerate() {
            for (out, _, _) in &r.outputs {
                push_unique(by_output.entry(out.clone()).or_default(), i);
            }
            for slot in r.inputs.iter().chain(r.steps.iter().map(|s| &s.ingredient)) {
                for item in slot {
                    push_unique(by_input.entry(item.clone()).or_default(), i);
                }
            }
        }
        Self { items, recipes, by_output, by_input }
    }

    pub fn name<'a>(&'a self, id: &'a str) -> &'a str {
        self.items.iter().find(|i| i.id == id).map(|i| i.name.as_str()).unwrap_or(id)
    }

    /// Indices into `items` matching `query`: every word must match the name or id; `@mod`
    /// limits to a namespace.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        (0..self.items.len())
            .filter(|&i| {
                let item = &self.items[i];
                let name = item.name.to_lowercase();
                words.iter().all(|w| match w.strip_prefix('@') {
                    Some(ns) => item.id.split(':').next().is_some_and(|n| n.starts_with(ns)),
                    None => name.contains(w.as_str()) || item.id.contains(w.as_str()),
                })
            })
            .collect()
    }

    /// The recipes making (`Mode::Recipes`) or using (`Mode::Uses`) `item`, grouped into tabs by
    /// recipe type, crafting first.
    pub fn tabs(&self, item: &str, mode: Mode) -> Vec<Tab> {
        let found = match mode {
            Mode::Recipes => self.by_output.get(item),
            Mode::Uses => self.by_input.get(item),
        };
        let mut tabs: Vec<Tab> = Vec::new();
        for &r in found.map(Vec::as_slice).unwrap_or(&[]) {
            let kind = &self.recipes[r].kind;
            match tabs.iter_mut().find(|t| &t.kind == kind) {
                Some(t) => t.recipes.push(r),
                None => tabs.push(Tab { kind: kind.clone(), recipes: vec![r] }),
            }
        }
        tabs.sort_by_key(|t| (kind_order(&t.kind), t.kind.clone()));
        tabs
    }
}

fn push_unique(v: &mut Vec<usize>, i: usize) {
    if v.last() != Some(&i) {
        v.push(i);
    }
}

fn kind_order(kind: &str) -> usize {
    const ORDER: [&str; 7] = [
        "minecraft:crafting",
        "minecraft:smelting",
        "minecraft:blasting",
        "minecraft:smoking",
        "minecraft:campfire_cooking",
        "minecraft:stonecutting",
        "minecraft:smithing",
    ];
    ORDER.iter().position(|k| *k == kind).unwrap_or(ORDER.len())
}

/// The block a recipe type is made at, for its tab's icon.
pub fn station(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "minecraft:crafting" => "minecraft:crafting_table",
        "minecraft:smelting" => "minecraft:furnace",
        "minecraft:blasting" => "minecraft:blast_furnace",
        "minecraft:smoking" => "minecraft:smoker",
        "minecraft:campfire_cooking" => "minecraft:campfire",
        "minecraft:stonecutting" => "minecraft:stonecutter",
        "minecraft:smithing" => "minecraft:smithing_table",
        "create:mixing" => "create:mechanical_mixer",
        "create:compacting" => "create:mechanical_press",
        "create:pressing" => "create:mechanical_press",
        "create:crushing" => "create:crushing_wheel",
        "create:milling" => "create:millstone",
        "create:cutting" => "create:mechanical_saw",
        "create:deploying" => "create:deployer",
        "create:filling" => "create:spout",
        "create:emptying" => "create:item_drain",
        "create:splashing" | "create:haunting" => "create:encased_fan",
        "create:mechanical_crafting" => "create:mechanical_crafter",
        "create:sequenced_assembly" => "create:precision_mechanism",
        "create:item_application" => "create:andesite_casing",
        "create:sandpaper_polishing" => "create:sand_paper",
        _ => return None,
    })
}

/// The mod an item comes from, as its tooltip names it: "Minecraft", "Create (Rust)"; another
/// mod's namespace in words.
pub fn mod_name(item: &str) -> String {
    let ns = item.split_once(':').map_or("minecraft", |(ns, _)| ns);
    match ns {
        "minecraft" => "Minecraft".into(),
        "create" => "Create (Rust)".into(),
        "horizon" => "Horizon".into(),
        "horizon_recipes" => "Recipes".into(),
        other => kind_title(other),
    }
}

/// A recipe type's id as a title: `create:sequenced_assembly` → "Sequenced Assembly".
pub fn kind_title(kind: &str) -> String {
    let path = kind.rsplit(':').next().unwrap_or(kind);
    path.split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------------------------------------
// The recipe page: what it shows and how the player moves through it.
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Recipes,
    Uses,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub kind: String,
    pub recipes: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub item: String,
    pub mode: Mode,
    pub tabs: Vec<Tab>,
    pub tab: usize,
    pub first: usize,
}

/// The open recipe page and the ones before it (Back).
#[derive(Debug, Default)]
pub struct Viewer {
    pub history: Vec<Page>,
}

impl Viewer {
    pub fn current(&self) -> Option<&Page> {
        self.history.last()
    }
    /// Opens `item`'s page; false (nothing changes) when it has no recipes in that mode.
    pub fn open(&mut self, index: &Index, item: &str, mode: Mode) -> bool {
        let tabs = index.tabs(item, mode);
        if tabs.is_empty() {
            return false;
        }
        if self.current().is_some_and(|p| p.item == item && p.mode == mode) {
            return true;
        }
        self.history.push(Page { item: item.to_string(), mode, tabs, tab: 0, first: 0 });
        true
    }
    pub fn back(&mut self) {
        self.history.pop();
    }
    pub fn close(&mut self) {
        self.history.clear();
    }
    pub fn tab(&mut self, tab: usize) {
        if let Some(p) = self.history.last_mut().filter(|p| tab < p.tabs.len()) {
            p.tab = tab;
            p.first = 0;
        }
    }
    /// Turns the page by `per_page` recipes, wrapping around as JEI does.
    pub fn turn(&mut self, forward: bool, per_page: usize) {
        let Some(p) = self.history.last_mut() else { return };
        let n = p.tabs[p.tab].recipes.len();
        let per = per_page.max(1);
        let pages = n.div_ceil(per).max(1);
        let page = p.first / per;
        let next = if forward { (page + 1) % pages } else { (page + pages - 1) % pages };
        p.first = next * per;
    }
}

// ---------------------------------------------------------------------------------------------
// Layout: the page as widgets, shared by drawing and clicking.
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Close,
    Back,
    Tab(usize),
    Turn(bool),
    /// An item on the page: left shows its recipes, right its uses.
    Item(String),
    /// The "+" of a recipe: move its ingredients into the open grid.
    Transfer(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Widget {
    /// The raised grey window (vanilla's container look).
    Window([f32; 4]),
    /// A creative-style category tab with its station's icon.
    Tab { rect: [f32; 4], icon: String, selected: bool, action: Action },
    /// The raised column at the left holding the stations a category needs.
    CatalystTab([f32; 4]),
    /// A recessed bar behind a title (category name, page number).
    Bar([f32; 4]),
    /// Text centred on `cx`.
    Title { cx: f32, y: f32, text: String },
    /// The inset box a recipe sits on.
    RecipeBox([f32; 4]),
    Slot([f32; 2]),
    /// Create's light, low-contrast slot.
    SubtleSlot([f32; 2]),
    /// A soft elliptical shadow under a machine.
    Shadow([f32; 4]),
    /// Create's white arrow: right from the machine, then down onto the output (↴).
    CurvedArrow { from: [f32; 2], to: [f32; 2] },
    Item { at: [f32; 2], id: String, count: u32 },
    /// A light slot of another size (a big mechanical crafting pattern shrinks).
    SizedSlot { at: [f32; 2], size: f32 },
    /// An item drawn `size` pixels across.
    SizedItem { at: [f32; 2], id: String, size: f32 },
    /// Text centred on `cx`, in a colour.
    Label { cx: f32, y: f32, text: String, argb: u32 },
    /// A fluid filling a slot, with its amount for the tooltip.
    Fluid { at: [f32; 2], id: String, amount: u32 },
    /// A checkered leftover slot; `unknown` shows "?" (one of the pool).
    ChanceSlot { at: [f32; 2], unknown: bool },
    /// The loop mark and "xN" under a sequence's arrow.
    Loop { at: [f32; 2], text: String },
    /// A white number with a shadow, its bottom-right corner at `right_bottom`.
    Count { right_bottom: [f32; 2], text: String },
    Text { at: [f32; 2], text: String, argb: u32 },
    /// The big grey "makes" arrow, `len` long.
    Arrow { at: [f32; 2], len: f32 },
    /// The shapeless-recipe mark.
    Shapeless([f32; 2]),
    /// A raised grey button.
    Button { rect: [f32; 4], label: String, action: Action },
    /// A whole-slot click target.
    Hit { rect: [f32; 4], action: Action },
    /// An isometric, animated diorama of the machines (Create's categories).
    /// `step` draws a sequenced assembly step's machine.
    Scene { rect: [f32; 4], kind: String, heated: bool, step: bool },
}

pub const SLOT: f32 = 18.0;
pub const TAB_W: f32 = 28.0;
pub const TAB_H: f32 = 30.0;
/// Where the first recipe starts below the window's top: under both bars.
const HEADER: f32 = 38.0;
const SCENE: f32 = 78.0;
const SCENE_W: f32 = 60.0;
const MECH: &str = "create:mechanical_crafting";
const SEQ: &str = "create:sequenced_assembly";
const SEQ_SCENE_TOP: f32 = 31.0;
const SEQ_SCENE_H: f32 = 32.0;
const SEQ_LOOP: f32 = 9.0;
/// The leftovers' row pitch: a pixel tighter than slots so a pool of 8 fits one row.
const POOL_PITCH: f32 = 17.0;

/// How many leftovers fit a row of a card `card_w` wide.
fn pool_per_row(card_w: f32) -> usize {
    (((card_w - 8.0) / POOL_PITCH) as usize).max(1)
}

/// `1` → "I", for a sequence's step columns.
pub fn roman(mut n: usize) -> String {
    let mut s = String::new();
    for (v, r) in [(10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")] {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}
/// The column right of a mechanical crafting pattern: crafter, arrow, output.
const MECH_COLUMN: f32 = 52.0;

/// A mechanical crafting pattern's cell size: 18, smaller for a wide or tall one.
fn mech_cell(r: &Display, card_w: f32) -> f32 {
    let width = (r.width as usize).max(1) as f32;
    let rows = r.inputs.len().div_ceil(width as usize).max(1) as f32;
    SLOT.min(((card_w - MECH_COLUMN - 8.0) / width).floor()).min((130.0 / rows).floor())
}
/// Room right of a recipe's card for its "+".
const PLUS_ROOM: f32 = 16.0;

/// Whether this category draws a machine scene.
pub fn has_scene(kind: &str) -> bool {
    crate::scenes::preset(kind, false).is_some()
}

fn grid_cols(r: &Display) -> usize {
    if r.kind == "minecraft:crafting" {
        3
    } else if r.width > 0 {
        r.width as usize
    } else if has_scene(&r.kind) {
        r.inputs.len().clamp(1, 2)
    } else {
        r.inputs.len().clamp(1, 3)
    }
}

fn grid_rows(r: &Display) -> usize {
    if r.kind == "minecraft:crafting" {
        return 3;
    }
    r.inputs.len().div_ceil(grid_cols(r)).max(1)
}

fn out_rows(r: &Display) -> usize {
    r.outputs.len().div_ceil(2).max(1)
}

/// Room under the outputs for their chances.
fn chance_room(r: &Display) -> f32 {
    if r.outputs.iter().any(|o| o.2.is_some()) { 10.0 } else { 0.0 }
}

/// Height of one recipe's box on the page.
pub fn recipe_height(r: &Display) -> f32 {
    if r.kind == SEQ {
        let pool = r.outputs.len().saturating_sub(1);
        let pool_rows = pool.div_ceil(pool_per_row(148.0)) as f32;
        let looped = if r.loops > 1 { SEQ_LOOP } else { 0.0 };
        return SEQ_SCENE_TOP + SEQ_SCENE_H + 2.0 + SLOT + 3.0 + looped + pool_rows * POOL_PITCH + if pool > 0 { 4.0 } else { 0.0 };
    }
    if r.kind == MECH {
        let rows = r.inputs.len().div_ceil((r.width as usize).max(1)).max(1) as f32;
        return (rows * mech_cell(r, 148.0) + 12.0).max(96.0);
    }
    if has_scene(&r.kind) {
        let rows = r.inputs.len().div_ceil(2).max(out_rows(r)) as f32;
        return SCENE.max(rows * (SLOT + chance_room(r)) + 30.0);
    }
    let mut body = (grid_rows(r).max(out_rows(r)) as f32 * SLOT + chance_room(r)).max(SLOT);
    if has_scene(&r.kind) {
        body = body.max(SCENE);
    }
    let notes = if r.notes.is_empty() { 0.0 } else { 10.0 };
    body + notes + 10.0
}

/// How many recipes of this tab fit under the bars, from `first` on.
pub fn per_page(index: &Index, page: &Page, rect: [f32; 4]) -> usize {
    let mut room = rect[3] - HEADER - 4.0;
    let mut n = 0;
    for &r in &page.tabs[page.tab].recipes[page.first.min(page.tabs[page.tab].recipes.len())..] {
        room -= recipe_height(&index.recipes[r]) + 2.0;
        if room < 0.0 {
            break;
        }
        n += 1;
    }
    n.max(1)
}

/// The blocks a category is made with, shown in the column at the left as JEI does.
pub fn catalysts(kind: &str) -> Vec<&'static str> {
    match kind {
        "minecraft:crafting" => vec!["minecraft:crafting_table", "create:mechanical_crafter"],
        "minecraft:smelting" => vec!["minecraft:furnace"],
        "minecraft:blasting" => vec!["minecraft:blast_furnace"],
        "minecraft:smoking" => vec!["minecraft:smoker"],
        "minecraft:campfire_cooking" => vec!["minecraft:campfire", "minecraft:soul_campfire"],
        "create:mixing" => vec!["create:mechanical_mixer", "create:basin", "create:blaze_burner"],
        "create:compacting" => vec!["create:mechanical_press", "create:basin", "create:blaze_burner"],
        "create:pressing" => vec!["create:mechanical_press", "create:depot"],
        "create:deploying" | "create:item_application" => vec!["create:deployer", "create:depot"],
        "create:filling" => vec!["create:spout", "create:depot"],
        "create:emptying" => vec!["create:item_drain"],
        "create:splashing" | "create:haunting" => vec!["create:encased_fan"],
        _ => station(kind).into_iter().collect(),
    }
}

/// Lays out `page` as a JEI window over `rect` (the container window), with its category
/// tabs above it and its stations' column left of it; `tick` cycles tag ingredients.
pub fn layout(index: &Index, page: &Page, rect: [f32; 4], tick: u64, can_transfer: bool) -> Vec<Widget> {
    let [x, y, w, _h] = rect;
    let mut out = Vec::new();
    let tab = &page.tabs[page.tab];
    let n = page.tabs.len();

    // Tabs: a row of as many as fit, the row holding the selected one.
    let fit = ((w / TAB_W) as usize).max(1);
    let start = page.tab / fit * fit;
    let mut selected_tab = None;
    for (i, t) in page.tabs.iter().enumerate().skip(start).take(fit) {
        let icon = station(&t.kind)
            .map(str::to_string)
            .or_else(|| index.recipes[t.recipes[0]].outputs.first().map(|o| o.0.clone()))
            .unwrap_or_else(|| page.item.clone());
        let r = [x + (i - start) as f32 * TAB_W, y - TAB_H + 4.0, TAB_W - 2.0, TAB_H];
        let w = Widget::Tab { rect: r, icon, selected: i == page.tab, action: Action::Tab(i) };
        if i == page.tab {
            selected_tab = Some(w); // drawn after the window, joined to it
        } else {
            out.push(w);
        }
    }
    out.push(Widget::Window(rect));
    out.extend(selected_tab);

    let cats = catalysts(&tab.kind);
    if !cats.is_empty() {
        out.push(Widget::CatalystTab([x - 24.0, y + 4.0, 26.0, 8.0 + cats.len() as f32 * SLOT]));
        for (k, id) in cats.iter().enumerate() {
            let at = [x - 20.0, y + 8.0 + k as f32 * SLOT];
            out.push(Widget::Slot(at));
            out.push(Widget::Hit { rect: [at[0], at[1], SLOT, SLOT], action: Action::Item(id.to_string()) });
            out.push(Widget::Item { at: [at[0] + 1.0, at[1] + 1.0], id: id.to_string(), count: 1 });
        }
    }

    // Category bar and page bar, each with arrows at its ends.
    let per = per_page(index, page, rect);
    let pages = tab.recipes.len().div_ceil(per).max(1);
    for (row, text, prev, next) in [
        (0.0, kind_title(&tab.kind), Action::Tab((page.tab + n - 1) % n), Action::Tab((page.tab + 1) % n)),
        (15.0, format!("{}/{}", page.first / per + 1, pages), Action::Turn(false), Action::Turn(true)),
    ] {
        let by = y + 6.0 + row;
        out.push(Widget::Bar([x + 18.0, by, w - 36.0, 13.0]));
        out.push(Widget::Title { cx: x + w / 2.0, y: by + 3.0, text });
        out.push(Widget::Button { rect: [x + 5.0, by, 13.0, 13.0], label: "<".into(), action: prev });
        out.push(Widget::Button { rect: [x + w - 18.0, by, 13.0, 13.0], label: ">".into(), action: next });
    }

    let mut top = y + HEADER;
    for &ri in tab.recipes.iter().skip(page.first).take(per) {
        let r = &index.recipes[ri];
        let bh = recipe_height(r);
        // The card leaves room at its right for the "+" outside it.
        let (bx, bw) = (x + 6.0, w - 12.0 - PLUS_ROOM);
        let bottom = top + bh;
        out.push(Widget::RecipeBox([bx, top, bw, bh]));
        let item = |out: &mut Vec<Widget>, at: [f32; 2], id: String, count: u32, subtle: bool| {
            out.push(if subtle { Widget::SubtleSlot(at) } else { Widget::Slot(at) });
            out.push(Widget::Hit { rect: [at[0], at[1], SLOT, SLOT], action: Action::Item(id.clone()) });
            out.push(Widget::Item { at: [at[0] + 1.0, at[1] + 1.0], id, count });
        };
        let pick = |slot: &Vec<String>| slot[(tick / 20) as usize % slot.len()].clone();
        let cr = chance_room(r);
        if r.kind == SEQ {
            // Create's page: a column per step (numeral, its ingredient, its machine), then the
            // base item → result row with the loops, then the pool of leftovers.
            let n = r.steps.len().max(1);
            let col_w = ((bw - 8.0) / n as f32).min(32.0);
            let x0 = bx + (bw - col_w * n as f32) / 2.0;
            for (i, step) in r.steps.iter().enumerate() {
                let cx = x0 + (i as f32 + 0.5) * col_w;
                out.push(Widget::Label { cx, y: top + 4.0, text: roman(i + 1), argb: 0xFF808080 });
                let at = [cx - SLOT / 2.0, top + 12.0];
                if let Some((fluid, amount)) = &step.fluid {
                    out.push(Widget::SubtleSlot(at));
                    out.push(Widget::Fluid { at: [at[0] + 1.0, at[1] + 1.0], id: fluid.clone(), amount: *amount });
                } else if !step.ingredient.is_empty() {
                    item(&mut out, at, pick(&step.ingredient), 1, true);
                }
                let scene = [cx - col_w / 2.0, top + SEQ_SCENE_TOP, col_w, SEQ_SCENE_H];
                out.push(Widget::Shadow([cx - 10.0, scene[1] + scene[3] - 7.0, 20.0, 6.0]));
                out.push(Widget::Scene { rect: scene, kind: step.kind.clone(), heated: false, step: true });
            }
            let row = top + SEQ_SCENE_TOP + SEQ_SCENE_H + 2.0;
            let pool = &r.outputs[r.outputs.len().min(1)..];
            if let Some(base) = r.inputs.first().filter(|s| !s.is_empty()) {
                item(&mut out, [bx + 6.0, row], pick(base), 1, true);
            }
            let unknown = if pool.is_empty() { 0.0 } else { SLOT + 2.0 };
            let rx = bx + bw - 6.0 - SLOT - unknown;
            if let Some((id, count, _)) = r.outputs.first() {
                item(&mut out, [rx, row], id.clone(), *count, true);
            }
            if !pool.is_empty() {
                out.push(Widget::ChanceSlot { at: [rx + SLOT + 2.0, row], unknown: true });
            }
            let ax = bx + 6.0 + SLOT + 4.0;
            out.push(Widget::Arrow { at: [ax, row + 5.0], len: rx - 4.0 - ax });
            let mut y = row + SLOT + 1.0;
            if r.loops > 1 {
                out.push(Widget::Loop { at: [(ax + rx) / 2.0 - 12.0, y], text: format!("x{}", r.loops) });
                y += SEQ_LOOP;
            }
            let per_row = pool_per_row(bw);
            for (j, (id, count, _)) in pool.iter().enumerate() {
                let at = [bx + 4.0 + (j % per_row) as f32 * POOL_PITCH, y + 2.0 + (j / per_row) as f32 * POOL_PITCH];
                out.push(Widget::ChanceSlot { at, unknown: false });
                out.push(Widget::Hit { rect: [at[0], at[1], SLOT, SLOT], action: Action::Item(id.clone()) });
                out.push(Widget::Item { at: [at[0] + 1.0, at[1] + 1.0], id: id.clone(), count: *count });
            }
        } else if r.kind == MECH {
            // Create's page: the pattern's filled cells at their places, one crafter with how
            // many are needed, and a curved arrow down to the output.
            let width = (r.width as usize).max(1);
            let rows = r.inputs.len().div_ceil(width).max(1);
            let rx = bx + bw - MECH_COLUMN;
            let cell = mech_cell(r, bw);
            let gx = bx + 4.0 + ((rx - bx - 8.0) - width as f32 * cell) / 2.0;
            let gy = top + (bh - rows as f32 * cell) / 2.0;
            let mut filled = 0;
            for (i, slot) in r.inputs.iter().enumerate().filter(|(_, s)| !s.is_empty()) {
                filled += 1;
                let at = [gx + (i % width) as f32 * cell, gy + (i / width) as f32 * cell];
                let id = pick(slot);
                out.push(Widget::SizedSlot { at, size: cell });
                out.push(Widget::Hit { rect: [at[0], at[1], cell, cell], action: Action::Item(id.clone()) });
                out.push(Widget::SizedItem { at: [at[0] + 1.0, at[1] + 1.0], id, size: cell - 2.0 });
            }
            out.push(Widget::Shadow([rx + 4.0, top + 36.0, 44.0, 9.0]));
            out.push(Widget::Scene { rect: [rx + 8.0, top + 4.0, 36.0, 38.0], kind: r.kind.clone(), heated: false, step: false });
            out.push(Widget::Count { right_bottom: [rx + 48.0, top + 44.0], text: filled.to_string() });
            let out_at = [rx + 17.0, bottom - 24.0];
            out.push(Widget::CurvedArrow { from: [rx + 6.0, top + 52.0], to: [out_at[0] + SLOT / 2.0, out_at[1] - 3.0] });
            if let Some((id, count, _)) = r.outputs.first() {
                item(&mut out, out_at, id.clone(), *count, true);
            }
        } else if has_scene(&r.kind) {
            // Create's look: the machine big in the middle, the items low at its base's level.
            let cols = r.inputs.len().clamp(1, 2);
            let rows = r.inputs.len().div_ceil(cols).max(1);
            let iy = bottom - 6.0 - rows as f32 * SLOT;
            for (i, slot) in r.inputs.iter().enumerate().filter(|(_, s)| !s.is_empty()) {
                let at = [bx + 4.0 + (i % cols) as f32 * SLOT, iy + (i / cols) as f32 * SLOT];
                item(&mut out, at, pick(slot), 1, true);
            }
            let sx = bx + 4.0 + 2.0 * SLOT + 4.0;
            let scene = [sx, top + 4.0, SCENE_W, bh - 8.0];
            out.push(Widget::Shadow([sx + 12.0, bottom - 15.0, SCENE_W - 24.0, 9.0]));
            let heated = r.catalysts.iter().any(|c| c.contains("blaze_burner"));
            out.push(Widget::Scene { rect: scene, kind: r.kind.clone(), heated, step: false });
            let ox = bx + bw - 4.0 - 2.0 * SLOT;
            let orows = out_rows(r);
            let oy = bottom - 6.0 - orows as f32 * (SLOT + cr);
            for (j, (id, count, chance)) in r.outputs.iter().enumerate() {
                let at = [ox + (j % 2) as f32 * SLOT, oy + (j / 2) as f32 * (SLOT + cr)];
                item(&mut out, at, id.clone(), *count, true);
                if let Some(c) = chance {
                    out.push(Widget::Text { at: [at[0] + 1.0, at[1] + SLOT + 1.0], text: format!("{:.0}%", c * 100.0), argb: 0xFF404040 });
                }
            }
            // From beside the machine's head, right, then down onto the first output (↴).
            out.push(Widget::CurvedArrow { from: [sx + SCENE_W - 8.0, top + 16.0], to: [ox + SLOT / 2.0, oy - 3.0] });
            if !r.notes.is_empty() {
                out.push(Widget::Text { at: [bx + 4.0, top + 4.0], text: r.notes.join("  "), argb: 0xFF505050 });
            }
        } else {
            let cols = grid_cols(r);
            let rows = grid_rows(r);
            let body = (rows.max(out_rows(r)) as f32 * SLOT + cr).max(SLOT);
            let mid = top + 5.0 + body / 2.0;
            let left = bx + 6.0;
            let gtop = mid - rows as f32 * SLOT / 2.0;
            let shaped = r.width > 0;
            for i in 0..cols * rows {
                // A shaped recipe narrower than the grid keeps its own columns.
                let cell = if shaped && r.kind == "minecraft:crafting" {
                    let (row, col) = (i / 3, i % 3);
                    if col < r.width as usize { r.inputs.get(row * r.width as usize + col) } else { None }
                } else {
                    r.inputs.get(i)
                };
                let at = [left + (i % cols) as f32 * SLOT, gtop + (i / cols) as f32 * SLOT];
                match cell.filter(|s| !s.is_empty()) {
                    Some(slot) => item(&mut out, at, pick(slot), 1, false),
                    None if r.kind == "minecraft:crafting" || cell.is_some() => out.push(Widget::Slot(at)),
                    None => {}
                }
            }
            let cx = left + cols as f32 * SLOT + 4.0;
            out.push(Widget::Arrow { at: [cx + 2.0, mid - 4.0], len: 22.0 });
            let cx = cx + 30.0;
            let otop = mid - (out_rows(r) as f32 * SLOT + cr) / 2.0;
            for (j, (id, count, chance)) in r.outputs.iter().enumerate() {
                let at = [cx + (j % 2) as f32 * SLOT, otop + (j / 2) as f32 * (SLOT + cr)];
                item(&mut out, at, id.clone(), *count, false);
                if let Some(c) = chance {
                    out.push(Widget::Text { at: [at[0] + 1.0, at[1] + SLOT + 1.0], text: format!("{:.0}%", c * 100.0), argb: 0xFF404040 });
                }
            }
            if r.kind == "minecraft:crafting" && !shaped {
                out.push(Widget::Shapeless([bx + bw - 12.0, top + 3.0]));
            }
            if !r.notes.is_empty() {
                out.push(Widget::Text { at: [left, bottom - 11.0], text: r.notes.join("  "), argb: 0xFF505050 });
            }
        }
        if can_transfer && r.kind == "minecraft:crafting" {
            out.push(Widget::Button {
                rect: [bx + bw + 3.0, bottom - 12.0, 12.0, 12.0],
                label: "+".into(),
                action: Action::Transfer(r.id.clone()),
            });
        }
        top += bh + 2.0;
    }
    out
}

/// The area the page takes, tabs and stations' column included: clicks there are the page's.
pub fn page_area(rect: [f32; 4]) -> [f32; 4] {
    [rect[0] - 24.0, rect[1] - TAB_H + 4.0, rect[2] + 24.0, rect[3] + TAB_H - 4.0]
}

/// The action under `mouse`, if any: buttons and tabs first, then items.
pub fn hit(widgets: &[Widget], mouse: [f32; 2]) -> Option<Action> {
    let inside = |r: &[f32; 4]| mouse[0] >= r[0] && mouse[1] >= r[1] && mouse[0] < r[0] + r[2] && mouse[1] < r[1] + r[3];
    widgets.iter().rev().find_map(|w| match w {
        Widget::Button { rect, action, .. } | Widget::Tab { rect, action, .. } | Widget::Hit { rect, action } if inside(rect) => {
            Some(action.clone())
        }
        _ => None,
    })
}

// ---------------------------------------------------------------------------------------------
// The item list beside the screen: a grid of pages, turned with the wheel or the arrows.
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemGrid {
    pub area: [f32; 4],
    pub prev: [f32; 4],
    pub next: [f32; 4],
    pub search: [f32; 4],
    pub cols: usize,
    pub rows: usize,
    pub page: usize,
    pub pages: usize,
    /// Each shown cell: its slot rect and the index into the shown list.
    pub cells: Vec<([f32; 4], usize)>,
}

impl ItemGrid {
    /// The list in `area` (`[x, y, w, h]`), `total` items, at `page` (clamped).
    pub fn new(area: [f32; 4], total: usize, page: usize) -> Self {
        let [x, y, w, h] = area;
        let cols = ((w / SLOT) as usize).max(1);
        let rows = (((h - 50.0) / SLOT) as usize).max(1);
        let per = cols * rows;
        let pages = total.div_ceil(per).max(1);
        let page = page.min(pages - 1);
        let gx = x + (w - cols as f32 * SLOT) / 2.0;
        let cells = (page * per..total.min((page + 1) * per))
            .map(|i| {
                let k = i - page * per;
                ([gx + (k % cols) as f32 * SLOT, y + 24.0 + (k / cols) as f32 * SLOT, SLOT, SLOT], i)
            })
            .collect();
        Self {
            area,
            prev: [x, y, 20.0, 20.0],
            next: [x + w - 20.0, y, 20.0, 20.0],
            search: [x, y + h - 20.0, w, 20.0],
            cols,
            rows,
            page,
            pages,
            cells,
        }
    }

    /// The page after turning forwards or back, wrapping as JEI does.
    pub fn turned(&self, forward: bool) -> usize {
        if forward { (self.page + 1) % self.pages } else { (self.page + self.pages - 1) % self.pages }
    }

    pub fn cell_at(&self, p: [f32; 2]) -> Option<usize> {
        self.cells.iter().find(|(r, _)| inside(*r, p)).map(|(_, i)| *i)
    }
}

pub fn inside(rect: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= rect[0] && p[1] >= rect[1] && p[0] < rect[0] + rect[2] && p[1] < rect[1] + rect[3]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shaped_keeps_empty_cells_and_width() {
        let r = parse(&json!({
            "type": "minecraft:crafting_shaped",
            "pattern": ["##", "# "],
            "key": {"#": "#minecraft:planks"},
            "result": {"id": "minecraft:crafting_table", "count": 1}
        }));
        assert_eq!(r.width, 2);
        assert_eq!(r.inputs.len(), 4);
        assert_eq!(r.inputs[3], None);
        assert_eq!(r.inputs[0].as_deref(), Some("\"#minecraft:planks\""));
        assert_eq!(r.outputs.len(), 1);
    }

    #[test]
    fn smelting_reads_ingredient_and_time() {
        let r = parse(&json!({
            "type": "minecraft:smelting", "ingredient": "minecraft:iron_ore",
            "result": {"id": "minecraft:iron_ingot"}, "cookingtime": 200
        }));
        assert_eq!(r.inputs, vec![Some("\"minecraft:iron_ore\"".into())]);
        assert_eq!(r.notes, vec!["10.0s".to_string()]);
    }

    #[test]
    fn create_mixing_with_fluids_heat_and_chances() {
        let r = parse(&json!({
            "type": "create:mixing",
            "ingredients": [{"item": "minecraft:gravel"}, {"tag": "c:dusts/redstone"}, {"fluid": "minecraft:water", "amount": 250}],
            "results": [{"item": "minecraft:flint", "count": 2}, {"id": "minecraft:iron_nugget", "chance": 0.25}],
            "heat_requirement": "heated"
        }));
        assert_eq!(r.inputs, vec![Some("\"minecraft:gravel\"".into()), Some("\"#c:dusts/redstone\"".into())]);
        assert_eq!(r.outputs[1].1, Some(0.25));
        assert!(r.notes.contains(&"250 mB water".to_string()));
        assert!(r.notes.contains(&"Heated".to_string()));
    }

    #[test]
    fn create_fluid_results_heat_catalyst_and_sequences() {
        let lava = parse(&json!({"type": "create:mixing", "heat_requirement": "superheated",
            "ingredients": [{"tag": "c:cobblestones"}], "results": [{"amount": 50, "id": "minecraft:lava"}]}));
        assert!(lava.outputs.is_empty());
        assert!(lava.notes.contains(&"→ 50 mB lava".to_string()));
        assert!(lava.notes.contains(&"Superheated".to_string()));
        assert_eq!(lava.catalysts, vec!["create:blaze_burner".to_string()]);

        let seq = parse(&json!({"type": "create:sequenced_assembly", "ingredient": {"tag": "c:dusts/obsidian"},
            "results": [{"id": "create:sturdy_sheet"}],
            "sequence": [
                {"type": "create:filling", "ingredients": [{"item": "create:unprocessed_obsidian_sheet"}, {"type": "neoforge:single", "amount": 500, "fluid": "minecraft:lava"}], "results": [{"id": "create:unprocessed_obsidian_sheet"}]},
                {"type": "create:deploying", "ingredients": [{"item": "create:unprocessed_obsidian_sheet"}, {"item": "create:cogwheel"}], "results": [{"id": "create:unprocessed_obsidian_sheet"}]}],
            "transitional_item": {"id": "create:unprocessed_obsidian_sheet"}}));
        assert_eq!(seq.inputs, vec![Some("\"#c:dusts/obsidian\"".into())]);
        assert_eq!(seq.steps[0].kind, "create:filling");
        assert_eq!(seq.steps[0].fluid, Some(("minecraft:lava".into(), 500)));
        assert_eq!(seq.steps[1].ingredient.as_deref(), Some("\"create:cogwheel\""));
        assert_eq!(seq.loops, 1);

        let transmute = parse(&json!({"type": "minecraft:crafting_transmute", "input": "#create:toolboxes",
            "material": "minecraft:green_dye", "result": {"id": "create:green_toolbox"}}));
        assert_eq!(transmute.inputs.len(), 2);
    }

    #[test]
    fn every_create_recipe_file_parses_to_something() {
        // The create-jei instance's Create data, when it is on this computer.
        let dir = std::path::Path::new(env!("HOME")).join(
            "Library/Application Support/horizon-launcher/versions/native-f1bb66f-999254d44649/horizon-native-mods/create_rs/data/create/recipe",
        );
        let Ok(_) = std::fs::metadata(&dir) else { return };
        let mut stack = vec![dir];
        let (mut files, mut empty) = (0, Vec::new());
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
                files += 1;
                let r = parse(&v);
                if (r.inputs.iter().flatten().count() == 0 || r.outputs.is_empty()) && r.notes.is_empty() {
                    empty.push(p.display().to_string());
                }
            }
        }
        assert!(files > 1000, "{files}");
        assert!(empty.is_empty(), "{} of {files} read as nothing: {:#?}", empty.len(), &empty[..empty.len().min(10)]);
    }

    #[test]
    fn smithing_template_base_addition() {
        let r = parse(&json!({
            "type": "minecraft:smithing_transform",
            "template": "minecraft:netherite_upgrade_smithing_template",
            "base": "minecraft:diamond_sword", "addition": "#minecraft:netherite_tool_materials",
            "result": {"id": "minecraft:netherite_sword"}
        }));
        assert_eq!(r.inputs.len(), 3);
    }

    fn index() -> Index {
        let items = ["oak_log", "oak_planks", "stick", "crafting_table", "charcoal"]
            .iter()
            .map(|s| Item { id: format!("minecraft:{s}"), name: s.replace('_', " ") })
            .collect();
        let d = |id: &str, kind: &str, ins: &[&str], out: &str| Display {
            id: id.into(),
            kind: kind.into(),
            width: 0,
            inputs: ins.iter().map(|i| vec![format!("minecraft:{i}")]).collect(),
            outputs: vec![(format!("minecraft:{out}"), 1, None)],
            notes: vec![],
            catalysts: vec![],
            ..Default::default()
        };
        Index::new(
            items,
            vec![
                d("planks", "minecraft:crafting", &["oak_log"], "oak_planks"),
                d("stick", "minecraft:crafting", &["oak_planks", "oak_planks"], "stick"),
                d("charcoal", "minecraft:smelting", &["oak_log"], "charcoal"),
            ],
        )
    }

    #[test]
    fn search_words_and_namespace() {
        let ix = index();
        assert_eq!(ix.search("oak").len(), 2);
        assert_eq!(ix.search("oak plank").len(), 1);
        assert_eq!(ix.search("@minecraft").len(), 5);
        assert_eq!(ix.search("@create").len(), 0);
    }

    #[test]
    fn uses_group_by_type_crafting_first() {
        let ix = index();
        let tabs = ix.tabs("minecraft:oak_log", Mode::Uses);
        assert_eq!(tabs.iter().map(|t| t.kind.as_str()).collect::<Vec<_>>(), ["minecraft:crafting", "minecraft:smelting"]);
        // The stick uses planks twice but is listed once.
        assert_eq!(ix.tabs("minecraft:oak_planks", Mode::Uses)[0].recipes, vec![1]);
    }

    #[test]
    fn viewer_history_and_paging_wrap() {
        let ix = index();
        let mut v = Viewer::default();
        assert!(!v.open(&ix, "minecraft:crafting_table", Mode::Recipes), "no recipe: no page");
        assert!(v.open(&ix, "minecraft:oak_log", Mode::Uses));
        assert!(v.open(&ix, "minecraft:stick", Mode::Recipes));
        v.back();
        assert_eq!(v.current().unwrap().item, "minecraft:oak_log");
        v.turn(false, 1);
        assert_eq!(v.current().unwrap().first, 0, "one recipe in the first tab: wraps to itself");
        v.tab(1);
        assert_eq!(v.current().unwrap().tab, 1);
    }

    #[test]
    fn layout_hits_items_and_buttons() {
        let ix = index();
        let mut v = Viewer::default();
        v.open(&ix, "minecraft:stick", Mode::Recipes);
        let rect = [100.0, 50.0, 176.0, 166.0];
        let w = layout(&ix, v.current().unwrap(), rect, 0, true);
        // The page bar's right arrow, then the first grid cell of the first recipe box.
        assert_eq!(hit(&w, [100.0 + 176.0 - 12.0, 50.0 + 6.0 + 15.0 + 5.0]), Some(Action::Turn(true)));
        let first = w.iter().find_map(|x| match x { Widget::Hit { rect, action: Action::Item(id) } => Some((*rect, id.clone())), _ => None }).unwrap();
        assert_eq!(hit(&w, [first.0[0] + 4.0, first.0[1] + 4.0]), Some(Action::Item(first.1)));
        let card = w.iter().find_map(|x| match x { Widget::RecipeBox(r) => Some(*r), _ => None }).unwrap();
        let plus = w.iter().find_map(|x| match x { Widget::Button { rect, action: Action::Transfer(_), .. } => Some(*rect), _ => None }).unwrap();
        assert!(plus[0] >= card[0] + card[2], "the + sits outside the card");
        assert_eq!(plus[1] + plus[3], card[1] + card[3], "aligned to its bottom");
        assert!(w.iter().any(|x| matches!(x, Widget::Tab { selected: true, .. })));
        assert!(w.iter().any(|x| matches!(x, Widget::CatalystTab(_))));
    }

    #[test]
    fn item_grid_pages_wrap_and_hit() {
        let g = ItemGrid::new([200.0, 4.0, 180.0, 230.0], 1000, 0);
        assert_eq!(g.cols, 10);
        assert!(g.pages > 1);
        assert_eq!(g.turned(false), g.pages - 1);
        assert_eq!(g.turned(true), 1);
        let (r, i) = g.cells[3];
        assert_eq!(g.cell_at([r[0] + 2.0, r[1] + 2.0]), Some(i));
        let last = ItemGrid::new(g.area, 1000, 999);
        assert_eq!(last.page, last.pages - 1);
    }

    #[test]
    fn create_layout_puts_items_low_and_arrow_to_output() {
        let mixing = Display {
            id: "create:mixing/brass_ingot".into(),
            kind: "create:mixing".into(),
            width: 0,
            inputs: vec![vec!["minecraft:copper_ingot".into()], vec!["create:zinc_ingot".into()]],
            outputs: vec![("create:brass_ingot".into(), 2, None)],
            notes: vec!["Heated".into()],
            catalysts: vec!["create:blaze_burner".into()],
            ..Default::default()
        };
        let ix = Index::new(Vec::new(), vec![mixing]);
        let mut v = Viewer::default();
        v.open(&ix, "create:brass_ingot", Mode::Recipes);
        let w = layout(&ix, v.current().unwrap(), [0.0, 0.0, 176.0, 166.0], 0, true);
        let card = w.iter().find_map(|x| match x { Widget::RecipeBox(r) => Some(*r), _ => None }).unwrap();
        let low = card[1] + card[3] * 2.0 / 3.0 - SLOT;
        let slots: Vec<[f32; 2]> = w.iter().filter_map(|x| match x { Widget::SubtleSlot(a) => Some(*a), _ => None }).collect();
        assert_eq!(slots.len(), 3);
        assert!(slots.iter().all(|s| s[1] >= low), "{slots:?} below {low}");
        let out = slots[2];
        let to = w.iter().find_map(|x| match x { Widget::CurvedArrow { to, .. } => Some(*to), _ => None }).unwrap();
        assert!(to[0] > out[0] && to[0] < out[0] + SLOT && to[1] < out[1]);
        let shadow = w.iter().position(|x| matches!(x, Widget::Shadow(_))).unwrap();
        let scene = w.iter().position(|x| matches!(x, Widget::Scene { .. })).unwrap();
        assert!(shadow < scene, "the shadow is drawn first, under the machine");
        assert!(!w.iter().any(|x| matches!(x, Widget::Button { action: Action::Transfer(_), .. })));
    }

    fn mech(width: u8, cells: &[bool]) -> Display {
        Display {
            id: "create:mechanical_crafting/x".into(),
            kind: MECH.into(),
            width,
            inputs: cells.iter().map(|&c| if c { vec!["create:andesite_alloy".into()] } else { Vec::new() }).collect(),
            outputs: vec![("create:crushing_wheel".into(), 2, None)],
            notes: Vec::new(),
            catalysts: Vec::new(),
            ..Default::default()
        }
    }

    fn mech_page(d: Display) -> Vec<Widget> {
        let ix = Index::new(Vec::new(), vec![d]);
        let mut v = Viewer::default();
        v.open(&ix, "create:crushing_wheel", Mode::Recipes);
        layout(&ix, v.current().unwrap(), [0.0, 0.0, 176.0, 166.0], 0, true)
    }

    #[test]
    fn mechanical_crafting_layout() {
        // The reference's crushing wheel: a 5 by 5 pattern without its four corners.
        let cells: Vec<bool> = (0..25).map(|i| ![0, 4, 20, 24].contains(&i)).collect();
        let w = mech_page(mech(5, &cells));
        let card = w.iter().find_map(|x| match x { Widget::RecipeBox(r) => Some(*r), _ => None }).unwrap();
        let slots: Vec<([f32; 2], f32)> = w.iter().filter_map(|x| match x { Widget::SizedSlot { at, size } => Some((*at, *size)), _ => None }).collect();
        assert_eq!(slots.len(), 21);
        let column = card[0] + card[2] - MECH_COLUMN;
        for (at, size) in &slots {
            assert!(at[0] >= card[0] && at[0] + size <= column && at[1] >= card[1] && at[1] + size <= card[1] + card[3], "{at:?}");
        }
        assert!(w.iter().any(|x| matches!(x, Widget::Count { text, .. } if text == "21")));
        let out = w.iter().find_map(|x| match x { Widget::SubtleSlot(a) => Some(*a), _ => None }).unwrap();
        let to = w.iter().find_map(|x| match x { Widget::CurvedArrow { to, .. } => Some(*to), _ => None }).unwrap();
        assert!(to[0] > out[0] && to[0] < out[0] + SLOT && to[1] < out[1]);
        assert!(out[1] + SLOT <= card[1] + card[3]);
    }

    #[test]
    fn a_nine_by_nine_pattern_still_fits() {
        let w = mech_page(mech(9, &[true; 81]));
        let card = w.iter().find_map(|x| match x { Widget::RecipeBox(r) => Some(*r), _ => None }).unwrap();
        assert!(card[1] + card[3] <= 166.0, "{card:?}");
        let column = card[0] + card[2] - MECH_COLUMN;
        assert!(w.iter().all(|x| match x { Widget::SizedSlot { at, size } => at[0] + size <= column, _ => true }));
    }

    #[test]
    fn every_create_mechanical_crafting_file_fills_its_grid() {
        let dir = std::path::Path::new(
            "/Users/hector/Library/Application Support/horizon-launcher/versions/native-f1bb66f-999254d44649/horizon-native-mods/create_rs/data/create/recipe/mechanical_crafting",
        );
        let Ok(files) = std::fs::read_dir(dir) else { return };
        let mut n = 0;
        for f in files.flatten() {
            let json: Value = serde_json::from_slice(&std::fs::read(f.path()).unwrap()).unwrap();
            let raw = parse(&json);
            let rows = json["pattern"].as_array().unwrap();
            assert_eq!(raw.inputs.len(), raw.width as usize * rows.len(), "{:?}", f.path());
            let cells: Vec<bool> = raw.inputs.iter().map(Option::is_some).collect();
            let w = mech_page(mech(raw.width, &cells));
            let card = w.iter().find_map(|x| match x { Widget::RecipeBox(r) => Some(*r), _ => None }).unwrap();
            assert!(card[1] + card[3] <= 166.0, "{:?}", f.path());
            n += 1;
        }
        assert!(n > 0);
    }

    fn seq_file(name: &str) -> Option<Value> {
        let p = std::path::Path::new(env!("HOME")).join(format!(
            "Library/Application Support/horizon-launcher/versions/native-f1bb66f-999254d44649/horizon-native-mods/create_rs/data/create/recipe/sequenced_assembly/{name}.json"
        ));
        serde_json::from_slice(&std::fs::read(p).ok()?).ok()
    }

    /// A parsed sequence as the index would hold it, ingredient JSON standing in for item ids.
    fn seq_display(raw: RawRecipe) -> Display {
        let id = |j: &String| j.trim_matches('"').to_string();
        Display {
            id: "create:sequenced_assembly/x".into(),
            kind: SEQ.into(),
            inputs: raw.inputs.iter().map(|i| i.iter().map(id).collect()).collect(),
            outputs: raw.outputs.iter().enumerate().map(|(k, _)| (format!("m:out{k}"), 1, None)).collect(),
            steps: raw
                .steps
                .iter()
                .map(|s| Step { kind: s.kind.clone(), ingredient: s.ingredient.iter().map(id).collect(), fluid: s.fluid.clone() })
                .collect(),
            loops: raw.loops,
            ..Default::default()
        }
    }

    fn seq_page(d: Display) -> Vec<Widget> {
        let ix = Index::new(Vec::new(), vec![d]);
        let mut v = Viewer::default();
        v.open(&ix, "m:out0", Mode::Recipes);
        layout(&ix, v.current().unwrap(), [0.0, 0.0, 176.0, 166.0], 0, true)
    }

    #[test]
    fn precision_mechanism_sequence_page() {
        let Some(json) = seq_file("precision_mechanism") else { return };
        let raw = parse(&json);
        assert_eq!(raw.loops, 5);
        assert_eq!(raw.inputs.len(), 1);
        let adds: Vec<_> = raw.steps.iter().map(|s| s.ingredient.clone().unwrap_or_default()).collect();
        assert_eq!(adds, vec!["\"create:cogwheel\"", "\"create:large_cogwheel\"", "\"#c:nuggets/iron\""]);
        assert!(raw.steps.iter().all(|s| s.kind == "create:deploying"));
        assert_eq!(raw.outputs.len(), 9);

        let w = seq_page(seq_display(raw));
        let numerals: Vec<_> = w.iter().filter_map(|x| match x { Widget::Label { text, .. } => Some(text.as_str()), _ => None }).collect();
        assert_eq!(numerals, vec!["I", "II", "III"]);
        assert!(w.iter().any(|x| matches!(x, Widget::Loop { text, .. } if text == "x5")));
        assert_eq!(w.iter().filter(|x| matches!(x, Widget::ChanceSlot { unknown: true, .. })).count(), 1);
        let card = w.iter().find_map(|x| match x { Widget::RecipeBox(r) => Some(*r), _ => None }).unwrap();
        let pool: Vec<[f32; 2]> = w.iter().filter_map(|x| match x { Widget::ChanceSlot { at, unknown: false } => Some(*at), _ => None }).collect();
        assert_eq!(pool.len(), 8);
        assert!(pool.iter().all(|a| a[1] + SLOT <= card[1] + card[3] && a[0] + SLOT <= card[0] + card[2]));
        assert!(card[1] + card[3] <= 166.0);
        assert_eq!(w.iter().filter(|x| matches!(x, Widget::Scene { step: true, .. })).count(), 3);
    }

    #[test]
    fn a_single_loop_sequence_without_leftovers_is_shorter() {
        let raw = parse(&json!({"type": "create:sequenced_assembly", "ingredient": {"item": "create:sturdy_sheet"},
            "loops": 1, "results": [{"id": "create:track"}],
            "sequence": [{"type": "create:pressing", "ingredients": [{"item": "create:incomplete_track"}], "results": [{"id": "create:incomplete_track"}]}],
            "transitional_item": {"id": "create:incomplete_track"}}));
        let d = seq_display(raw);
        let short = recipe_height(&d);
        let w = seq_page(d);
        assert!(!w.iter().any(|x| matches!(x, Widget::Loop { .. } | Widget::ChanceSlot { .. })));
        let mut longer = seq_display(parse(&seq_file("precision_mechanism").unwrap_or(json!({}))));
        longer.kind = SEQ.into();
        if !longer.steps.is_empty() {
            assert!(short < recipe_height(&longer));
        }
    }

    #[test]
    fn every_create_sequence_fits() {
        for name in ["precision_mechanism", "sturdy_sheet", "track"] {
            let Some(json) = seq_file(name) else { return };
            let w = seq_page(seq_display(parse(&json)));
            let card = w.iter().find_map(|x| match x { Widget::RecipeBox(r) => Some(*r), _ => None }).unwrap();
            assert!(card[1] + card[3] <= 166.0, "{name}: {card:?}");
        }
    }

    #[test]
    fn create_categories_have_scenes_and_stations() {
        assert!(has_scene("create:mixing"));
        assert!(!has_scene("minecraft:crafting"));
        assert_eq!(catalysts("create:pressing"), vec!["create:mechanical_press", "create:depot"]);
    }

    #[test]
    fn mod_names() {
        assert_eq!(mod_name("minecraft:stone"), "Minecraft");
        assert_eq!(mod_name("create:brass_ingot"), "Create (Rust)");
        assert_eq!(mod_name("some_mod:thing"), "Some Mod");
    }

    #[test]
    fn titles() {
        assert_eq!(kind_title("create:sequenced_assembly"), "Sequenced Assembly");
    }
}
