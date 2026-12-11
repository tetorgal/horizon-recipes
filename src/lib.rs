//! Recipes: a JEI-style viewer. Every item in a list beside container screens (its pages turned
//! with the wheel), with a search field; R over an item shows its recipes, U its uses, one tab per
//! recipe type (vanilla's and mods' own, read from their JSON), Create's with their machines
//! drawn turning. The recipe page is drawn over the container.
//! A "+" under a crafting recipe fills the grid; with "Click gives items" on, in creative mode, a
//! click on the panel gives the item.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use mod_api::client::widgets::{Outcome, TextField, WidgetId, Widgets};
use mod_api::item::containers::ModBlockEntityFields;
use mod_api::{
    ClientHost, ClientTickPostEvent, DrawContext, Flow, Hooks, Identifier, ItemKey, ItemStack, KeyRegistration,
    RecipesReceivedEvent, Registrar, RegistrationContext, Scene, SceneBlock, SceneBlockEntity, SceneView,
    ScreenCharTypedPreEvent, ScreenClosingEvent, ScreenKeyPressedPreEvent, ScreenMouseButtonPressedPreEvent,
    ScreenMouseScrolledPreEvent, ScreenRenderPostEvent, ScreenRoomEvent, SettingSpec, Text,
};

pub mod model;
mod painter;
pub mod scenes;
use model::{inside, Action, Display, Index, Item, ItemGrid, Mode, Viewer, Widget, SLOT};

pub const ID: &str = "horizon_recipes";

/// The settings on the mod's page in Options > Mods.
pub fn settings() -> [SettingSpec; 1] {
    [SettingSpec::toggle("give", "horizon_recipes.setting.give", false).tooltip("horizon_recipes.setting.give.tooltip")]
}

/// Recipe types read when the client can't list the registry.
const VANILLA_KINDS: [&str; 10] = [
    "minecraft:crafting",
    "minecraft:crafting_shaped",
    "minecraft:crafting_shapeless",
    "minecraft:crafting_transmute",
    "minecraft:smelting",
    "minecraft:blasting",
    "minecraft:smoking",
    "minecraft:campfire_cooking",
    "minecraft:stonecutting",
    "minecraft:smithing",
];

/// Mods' recipe types the client's registry may not list: Create's.
const MOD_KINDS: [&str; 16] = [
    "create:mixing",
    "create:compacting",
    "create:pressing",
    "create:crushing",
    "create:milling",
    "create:cutting",
    "create:deploying",
    "create:filling",
    "create:emptying",
    "create:splashing",
    "create:haunting",
    "create:item_application",
    "create:mechanical_crafting",
    "create:sequenced_assembly",
    "create:sandpaper_polishing",
    "create:potion_mixing",
];

/// Crafting recipes the server half read from their files, for a game build whose recipe API
/// gives no crafting (the Create build): shared with the client half in single player, which
/// runs in the same module. `None` until the probe has finished.
static PROBED: Mutex<Option<Vec<(String, Arc<serde_json::Value>)>>> = Mutex::new(None);
/// Bumped each time `PROBED` is filled, so the client builds its index again.
static PROBED_GENERATION: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Create's crafting folders: its files there are named after what they make, mostly.
const CREATE_CRAFTING_DIRS: [&str; 8] =
    ["appliances", "copper", "curiosities", "kinetics", "logistics", "materials", "palettes", "schematics"];

/// Reads `<ns>:recipe/<item>.json` (and Create's crafting folders) for every item, a slice per
/// server tick, keeping the crafting ones.
#[derive(Default)]
struct CraftingProbe {
    started: bool,
    candidates: Vec<String>,
    next: usize,
    found: Vec<(String, Arc<serde_json::Value>)>,
}

impl CraftingProbe {
    const PER_TICK: usize = 400;

    /// True once finished (or not needed).
    fn step(&mut self, host: &mut dyn mod_api::ServerHost) -> bool {
        if !self.started {
            self.started = true;
            if !host.recipes_of_type("minecraft:crafting").is_empty() {
                return true; // the game gives crafting: nothing to do
            }
            for key in host.item_keys() {
                let id = key.id(&*host);
                let Some((ns, path)) = id.split_once(':') else { continue };
                self.candidates.push(format!("{ns}:recipe/{path}.json"));
                if ns == "create" {
                    for dir in CREATE_CRAFTING_DIRS {
                        self.candidates.push(format!("create:recipe/crafting/{dir}/{path}.json"));
                    }
                }
            }
        }
        let end = (self.next + Self::PER_TICK).min(self.candidates.len());
        for name in &self.candidates[self.next..end] {
            let Ok(ident) = Identifier::parse(name) else { continue };
            let Some(bytes) = host.resource(mod_api::PackType::ServerData, &ident) else { continue };
            let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) else { continue };
            let ty = json.get("type").and_then(|t| t.as_str()).unwrap_or("");
            if ty.starts_with("minecraft:crafting_shaped") || ty.starts_with("minecraft:crafting_shapeless") {
                let id = name.trim_end_matches(".json").replacen("recipe/", "", 1);
                self.found.push((id, Arc::new(json)));
            }
        }
        self.next = end;
        self.next >= self.candidates.len()
    }
}

/// What waits for a tick, where the host may be changed.
enum Pending {
    Give(ItemKey, u32, String),
    Transfer(String, bool),
}

/// Every item and every recipe of every type, resolved through the host a slice per call: one
/// hook call may take only about 100 ms, so the index is made over a few dozen frames.
#[derive(Default)]
struct Builder {
    started: bool,
    item_keys: Vec<ItemKey>,
    item_i: usize,
    items: Vec<Item>,
    keys: HashMap<String, ItemKey>,
    kinds: Vec<String>,
    kind_i: usize,
    current: Option<Arc<[mod_api::Recipe]>>,
    recipe_i: usize,
    ingredients: HashMap<String, Vec<String>>,
    recipes: Vec<Display>,
    seen: std::collections::HashSet<String>,
    extra: Vec<(String, Arc<serde_json::Value>)>,
    extra_i: usize,
}

/// Host lookups one call may make while building.
const WORK_PER_CALL: usize = 150;

impl Builder {
    /// Goes on for about `work` host lookups; true once everything is read.
    fn step(&mut self, host: &mut dyn ClientHost, mut work: usize) -> bool {
        if !self.started {
            self.started = true;
            self.extra = PROBED.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
            self.item_keys = host.item_keys();
            // The client's registry may list only some types (not crafting, nor mods' own), so
            // the known ones are always asked as well; each type once.
            self.kinds = VANILLA_KINDS.iter().chain(MOD_KINDS.iter()).map(|s| s.to_string()).collect();
            for id in host.registry_entries("minecraft:recipe_type").unwrap_or_default() {
                let id = id.to_string();
                if !self.kinds.contains(&id) {
                    self.kinds.push(id);
                }
            }
        }
        while self.item_i < self.item_keys.len() {
            if work == 0 {
                return false;
            }
            let key = self.item_keys[self.item_i];
            self.item_i += 1;
            work -= 1;
            let id = key.id(&*host);
            if id == "minecraft:air" {
                continue;
            }
            let name = host.hover_name(&ItemStack::of(key));
            self.keys.insert(id.clone(), key);
            self.items.push(Item { id, name });
        }
        while self.kind_i < self.kinds.len() {
            let kind = self.kinds[self.kind_i].clone();
            let list = match &self.current {
                Some(list) => list.clone(),
                None => {
                    let list = host.recipes_of_type(&kind);
                    self.current = Some(list.clone());
                    list
                }
            };
            while self.recipe_i < list.len() {
                if work == 0 {
                    return false;
                }
                let recipe = &list[self.recipe_i];
                self.recipe_i += 1;
                work = work.saturating_sub(1);
                let (id, json) = (recipe.id.clone(), recipe.json.clone());
                self.add(host, &id, &kind, &json, &mut work);
            }
            self.current = None;
            self.recipe_i = 0;
            self.kind_i += 1;
        }
        self.step_extra(host, work)
    }

    /// Crafting recipes the server half read from their files when the game gave none (see
    /// `CraftingProbe`): read after the types.
    fn step_extra(&mut self, host: &mut dyn ClientHost, mut work: usize) -> bool {
        while self.extra_i < self.extra.len() {
            if work == 0 {
                return false;
            }
            let (id, json) = self.extra[self.extra_i].clone();
            self.extra_i += 1;
            work = work.saturating_sub(1);
            self.add(host, &id, "minecraft:crafting", &json, &mut work);
        }
        true
    }

    fn add(&mut self, host: &mut dyn ClientHost, id: &str, kind: &str, json: &serde_json::Value, work: &mut usize) {
        let raw = model::parse(json);
        let outputs: Vec<(String, u32, Option<f32>)> = raw
            .outputs
            .iter()
            .filter_map(|(json, chance)| {
                let stack = host.recipe_result(json).ok().flatten()?;
                Some((stack.item().id(&*host), stack.count(), *chance))
            })
            .collect();
        if outputs.is_empty() && raw.notes.is_empty() {
            return; // special crafting (dyes, maps…): nothing fixed to show
        }
        // Some builds file crafting under its serializers' names: one Crafting tab for all.
        let shown_kind = if kind.starts_with("minecraft:crafting") { "minecraft:crafting".to_string() } else { kind.to_string() };
        if !self.seen.insert(id.to_string()) {
            return;
        }
        let mut inputs = Vec::with_capacity(raw.inputs.len());
        for cell in &raw.inputs {
            inputs.push(match cell {
                None => Vec::new(),
                Some(json) => match self.ingredients.get(json) {
                    Some(found) => found.clone(),
                    None => {
                        *work = work.saturating_sub(1);
                        let found = resolve_ingredient(&*host, json);
                        self.ingredients.insert(json.clone(), found.clone());
                        found
                    }
                },
            });
        }
        let mut steps = Vec::with_capacity(raw.steps.len());
        for step in &raw.steps {
            let ingredient = match &step.ingredient {
                None => Vec::new(),
                Some(json) => match self.ingredients.get(json) {
                    Some(found) => found.clone(),
                    None => {
                        *work = work.saturating_sub(1);
                        let found = resolve_ingredient(&*host, json);
                        self.ingredients.insert(json.clone(), found.clone());
                        found
                    }
                },
            };
            steps.push(model::Step { kind: step.kind.clone(), ingredient, fluid: step.fluid.clone() });
        }
        self.recipes.push(Display {
            id: id.to_string(),
            kind: shown_kind,
            width: raw.width,
            inputs,
            outputs,
            notes: raw.notes,
            catalysts: raw.catalysts,
            steps,
            loops: raw.loops,
        });
    }

    fn finish(self) -> (Index, HashMap<String, ItemKey>) {
        (Index::new(self.items, self.recipes), self.keys)
    }
}

#[derive(Default)]
struct State {
    builder: Option<Builder>,
    index: Option<Index>,
    keys: HashMap<String, ItemKey>,
    /// The list now: indices into `index.items`.
    shown: Vec<usize>,
    /// The list's page.
    page: usize,
    /// The list as last drawn: where its cells, arrows and search field are.
    grid: Option<ItemGrid>,
    /// The search field; taken out while the SDK's widgets work on it.
    search: Option<(Widgets, WidgetId)>,
    viewer: Viewer,
    pending: Vec<Pending>,
    /// Block states asked of the game once, for scenes.
    states: HashMap<&'static str, Option<mod_api::BlockState>>,
    tick: u64,
    frames: u64,
    probed_seen: u32,
    in_world: bool,
    dirty: bool,
}

#[derive(Default)]
struct Recipes {
    // Never held across a host call: a host call can fire another of this mod's hooks.
    state: Mutex<State>,
    /// The server half's probe; `None` once finished.
    probe: Mutex<Option<CraftingProbe>>,
}

/// Screens the list and recipe page show on: every container screen, and creative's.
fn listed(screen: &mod_api::ScreenView<'_>) -> bool {
    screen.id == "inventory" || screen.id == "creative"
}

/// How wide the list beside the window wants to be.
const ROOM: f32 = 172.0;

impl Recipes {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn open(&self, item: &str, mode: Mode) -> bool {
        let mut st = self.state();
        let st = &mut *st;
        match &st.index {
            Some(index) => st.viewer.open(index, item, mode),
            None => false,
        }
    }

    fn act(&self, action: Action, right: bool, shift: bool, rect: [f32; 4]) {
        let mut st = self.state();
        let st = &mut *st;
        match action {
            Action::Close => st.viewer.close(),
            Action::Back => st.viewer.back(),
            Action::Tab(t) => st.viewer.tab(t),
            Action::Turn(fwd) => {
                if let (Some(index), Some(page)) = (&st.index, st.viewer.current()) {
                    let per = model::per_page(index, page, rect);
                    st.viewer.turn(fwd, per);
                }
            }
            Action::Item(id) => {
                if let Some(index) = &st.index {
                    st.viewer.open(index, &id, if right { Mode::Uses } else { Mode::Recipes });
                }
            }
            Action::Transfer(id) => st.pending.push(Pending::Transfer(id, shift)),
        }
    }

    /// Filters the list again from the search field's text.
    fn research(&self) {
        let mut st = self.state();
        let query = st.search.as_ref().and_then(|(w, id)| w.text_field(*id)).map(|f| f.value().to_string()).unwrap_or_default();
        let shown = match &st.index {
            Some(index) => index.search(&query),
            None => return,
        };
        st.shown = shown;
        st.page = 0;
    }

    /// Runs `f` on the search field's widgets, outside the lock (they call the host).
    fn with_search<R>(&self, f: impl FnOnce(&mut Widgets, WidgetId) -> R) -> Option<R> {
        let (mut widgets, id) = self.state().search.take()?;
        let r = f(&mut widgets, id);
        self.state().search = Some((widgets, id));
        Some(r)
    }

    fn search_focused(&self) -> bool {
        self.state().search.as_ref().is_some_and(|(w, _)| w.focused().is_some())
    }

    /// Builds the index once a world is open, then runs what clicks queued.
    fn update(&self, host: &mut dyn ClientHost) {
        let (rebuild, pending) = {
            let mut st = self.state();
            if !st.in_world {
                return;
            }
            let generation = PROBED_GENERATION.load(std::sync::atomic::Ordering::Relaxed);
            if generation != st.probed_seen {
                st.probed_seen = generation;
                st.dirty = true;
                st.builder = None;
            }
            (st.dirty || st.index.is_none(), std::mem::take(&mut st.pending))
        };
        if !host.on(ID) {
            return;
        }
        if rebuild {
            // A slice of the index each call; the list comes once it is whole.
            let mut builder = self.state().builder.take().unwrap_or_default();
            if !builder.step(host, WORK_PER_CALL) {
                self.state().builder = Some(builder);
                return;
            }
            let (index, keys) = builder.finish();
            {
                let mut st = self.state();
                st.index = Some(index);
                st.keys = keys;
                st.dirty = false;
                if st.search.is_none() {
                    let mut w = Widgets::new();
                    let mut field = TextField::new([0.0; 4], 64);
                    field.message = "Search".into();
                    let id = w.add_text_field(field);
                    st.search = Some((w, id));
                }
            }
            self.research();
        }
        for p in pending {
            match p {
                Pending::Give(key, count, id) => {
                    if host.give(key, count).is_err() {
                        self.open(&id, Mode::Recipes);
                    }
                }
                Pending::Transfer(id, max) => host.transfer_recipe_id(&id, max),
            }
        }
    }

    fn widgets(&self, rect: [f32; 4]) -> Option<Vec<Widget>> {
        let st = self.state();
        let (index, page) = (st.index.as_ref()?, st.viewer.current()?);
        Some(model::layout(index, page, rect, st.tick.max(st.frames / 3), true))
    }

    /// The item id under the pointer: on the recipe page, in the list, or in a slot.
    fn hovered(&self, host: &dyn ClientHost, rect: [f32; 4], mouse: [f32; 2]) -> Option<String> {
        if let Some(widgets) = self.widgets(rect) {
            if let Some(Action::Item(id)) = model::hit(&widgets, mouse) {
                return Some(id);
            }
        }
        {
            let st = self.state();
            if let (Some(grid), Some(index)) = (&st.grid, &st.index) {
                if let Some(i) = grid.cell_at(mouse) {
                    return st.shown.get(i).map(|&k| index.items[k].id.clone());
                }
            }
        }
        host.screen_hovered_item().map(|k| k.id(host))
    }

    /// Draws the item list right of the window: arrows and page, the grid, the search field.
    fn draw_list(&self, host: &dyn ClientHost, draw: &mut dyn DrawContext, rect: [f32; 4], mouse: [f32; 2]) -> Option<String> {
        let size = draw.size();
        let x = rect[0] + rect[2] + 6.0;
        let area = [x, 4.0, size[0] - x - 4.0, size[1] - 8.0];
        if area[2] < SLOT * 2.0 {
            self.state().grid = None;
            return None;
        }
        let (grid, items, keys) = {
            let mut st = self.state();
            let grid = ItemGrid::new(area, st.shown.len(), st.page);
            st.page = grid.page;
            let items: Vec<String> = match &st.index {
                Some(ix) => grid.cells.iter().map(|(_, i)| ix.items[st.shown[*i]].id.clone()).collect(),
                None => return None,
            };
            st.grid = Some(grid.clone());
            (grid, items, st.keys.clone())
        };
        painter::button(draw, grid.prev, "<", inside(grid.prev, mouse));
        painter::button(draw, grid.next, ">", inside(grid.next, mouse));
        let label = format!("{}/{}", grid.page + 1, grid.pages);
        let tw = draw.text_width(&label);
        draw.text(&label, [grid.area[0] + (grid.area[2] - tw) / 2.0, grid.area[1] + 6.0], 0xFFFFFFFF, true);
        let mut tooltip = None;
        for ((r, _), id) in grid.cells.iter().zip(&items) {
            if inside(*r, mouse) {
                draw.fill([r[0] + 1.0, r[1] + 1.0, 16.0, 16.0], 0x80FFFFFF);
                tooltip = Some(id.clone());
            }
            if let Some(key) = keys.get(id) {
                draw.item(*key, [r[0] + 1.0, r[1] + 1.0], 16.0);
            }
        }
        let search = grid.search;
        self.with_search(|w, id| {
            if let Some(f) = w.text_field_mut(id) {
                f.rect = search;
            }
            let _ = w.draw(draw, host, mouse);
        });
        tooltip
    }
}

fn resolve_ingredient(host: &dyn ClientHost, json: &str) -> Vec<String> {
    match host.recipe_ingredient(json) {
        Ok(Some(ing)) if !ing.order.is_empty() => ing.order.clone(),
        Ok(Some(ing)) => {
            let mut all: Vec<String> = ing.items.iter().cloned().collect();
            all.sort();
            all
        }
        _ => Vec::new(),
    }
}

fn key_of(host: &dyn ClientHost, keys: &HashMap<String, ItemKey>, id: &str) -> Option<ItemKey> {
    keys.get(id).copied().or_else(|| host.item_key(&Identifier::parse(id).ok()?))
}

fn is_key(name: &str, k: &str) -> bool {
    name == format!("key.keyboard.{k}")
}

/// Whether `key` is what mapping `name` is bound to now (R and U by default).
fn bound(host: &dyn ClientHost, name: &str, default: &str, key: &str) -> bool {
    match host.mod_key(ID, name) {
        Some((k, _)) => k == key,
        None => key == default,
    }
}

const SHIFT: u32 = 1;

/// The blue, italic line naming an item's mod, as JEI puts under every item name.
fn mod_line(id: &str) -> Text {
    let mut style = mod_api::text::TextStyle::default();
    style.color = Some("blue".into());
    style.italic = Some(true);
    Text::literal(model::mod_name(id)).with_style(style)
}

/// An item's tooltip on the list and the recipe page: its name, then its mod.
fn item_lines(name: String, id: &str) -> Vec<Text> {
    vec![Text::literal(name), mod_line(id)]
}

/// The block entity data that sets a scene's part moving.
fn scene_entity(part: &scenes::Part, now: i64) -> Option<SceneBlockEntity> {
    let id = Identifier::parse(part.entity?).ok()?;
    let mut nbt = mod_api::Compound::new();
    let float = |v: f32| mod_api::Tag::Float(v.to_bits());
    if part.anim != scenes::Anim::Still {
        nbt.insert("Speed".into(), float(64.0));
    }
    let cycle = match part.anim {
        scenes::Anim::Mixer => Some(scenes::mixer_cycle(now)),
        scenes::Anim::Press => Some(scenes::press_cycle(now)),
        _ => None,
    };
    if let Some((ticks, since)) = cycle {
        nbt.insert("Running".into(), mod_api::Tag::Byte(1));
        nbt.insert("Ticks".into(), mod_api::Tag::Int(ticks));
        nbt.insert("Since".into(), mod_api::Tag::Long(since));
    }
    Some(SceneBlockEntity::new(id, ModBlockEntityFields { nbt, items: Vec::new(), data: Vec::new() }))
}

fn draw(
    host: &dyn ClientHost,
    draw: &mut dyn DrawContext,
    widgets: &[Widget],
    keys: &HashMap<String, ItemKey>,
    states: &dyn Fn(&'static str) -> Option<mod_api::BlockState>,
    names: &dyn Fn(&str) -> String,
    mouse: [f32; 2],
) {
    let mut tooltip: Option<Vec<Text>> = None;
    // The level's time: what Create's renderers move the heads against.
    let now = host.level(host.dimension()).and_then(|l| l.game_time(host)).unwrap_or(0);
    for w in widgets {
        match w {
            Widget::Window(r) => painter::window(draw, *r),
            Widget::Tab { rect, icon, selected, .. } => {
                painter::tab(draw, *rect, *selected);
                if let Some(key) = key_of(host, keys, icon) {
                    draw.item(key, [rect[0] + 5.0, rect[1] + if *selected { 6.0 } else { 8.0 }], 16.0);
                }
            }
            Widget::CatalystTab(r) => painter::window(draw, *r),
            Widget::Bar(r) => painter::bar(draw, *r),
            Widget::Title { cx, y, text } => {
                let tw = draw.text_width(text);
                draw.text(text, [cx - tw / 2.0, *y], 0xFFFFFFFF, true);
            }
            Widget::RecipeBox(r) => painter::recipe_box(draw, *r),
            Widget::Slot(at) => painter::slot(draw, *at),
            Widget::SubtleSlot(at) => painter::subtle_slot(draw, *at, 18.0),
            Widget::SizedSlot { at, size } => painter::subtle_slot(draw, *at, *size),
            Widget::SizedItem { at, id, size } => {
                if let Some(key) = key_of(host, keys, id) {
                    draw.item(key, *at, *size);
                }
                if inside([at[0], at[1], *size, *size], mouse) {
                    tooltip = Some(item_lines(names(id), id));
                }
            }
            Widget::Label { cx, y, text, argb } => {
                let tw = draw.text_width(text);
                draw.text(text, [cx - tw / 2.0, *y], *argb, false);
            }
            Widget::Fluid { at, id, amount } => {
                draw.fluid(id, *at, 16.0);
                if inside([at[0], at[1], 16.0, 16.0], mouse) {
                    tooltip = Some(vec![Text::literal(format!("{} ({amount} mB)", host.fluid_name(id))), mod_line(id)]);
                }
            }
            Widget::ChanceSlot { at, unknown } => painter::chance_slot(draw, *at, *unknown),
            Widget::Loop { at, text } => painter::loop_icon(draw, *at, text),
            Widget::Count { right_bottom, text } => {
                let tw = draw.text_width(text);
                draw.text(text, [right_bottom[0] - tw, right_bottom[1] - 8.0], 0xFFFFFFFF, true);
            }
            Widget::Shadow(r) => painter::ellipse_shadow(draw, *r),
            Widget::CurvedArrow { from, to } => painter::curved_arrow(draw, *from, *to),
            Widget::Item { at, id, count } => {
                if let Some(key) = key_of(host, keys, id) {
                    draw.item(key, *at, 16.0);
                }
                if *count > 1 {
                    let t = count.to_string();
                    let tw = draw.text_width(&t);
                    draw.text(&t, [at[0] + 17.0 - tw, at[1] + 9.0], 0xFFFFFFFF, true);
                }
                if inside([at[0], at[1], 16.0, 16.0], mouse) {
                    tooltip = Some(item_lines(names(id), id));
                }
            }
            Widget::Text { at, text, argb } => draw.text(text, *at, *argb, false),
            Widget::Arrow { at, len } => painter::arrow(draw, *at, *len),
            Widget::Shapeless(at) => painter::shapeless(draw, *at),
            Widget::Button { rect, label, .. } => painter::button(draw, *rect, label, inside(*rect, mouse)),
            Widget::Hit { .. } => {}
            Widget::Scene { rect, kind, heated, step } => {
                let parts = if *step {
                    let Some(parts) = scenes::step_preset(kind) else { continue };
                    parts
                } else if kind == "create:mechanical_crafting" { scenes::crafter_scene() } else {
                    let Some(parts) = scenes::preset(kind, *heated) else { continue };
                    parts
                };
                let blocks: Vec<SceneBlock> = parts
                    .iter()
                    .filter_map(|p| Some(SceneBlock::new(p.pos, states(p.state)?, scene_entity(p, now))))
                    .collect();
                // Every step column shares one three-block frame, so machines line up and match in size.
                let (center, extent) = if *step { ([0.5, 1.5, 0.5], 3.0) } else { scenes::bounds(&parts) };
                // Ponder's own camera: a three-quarter view from above.
                let view = SceneView::new(center, -35.0, 35.0, rect[3] / (extent.max(1.6) * 1.05));
                // The scene's box is two corners, not a size.
                let corners = [rect[0], rect[1], rect[0] + rect[2], rect[1] + rect[3]];
                let _ = draw.draw_scene(corners, &Scene::new(blocks), view);
            }
        }
    }
    if let Some(lines) = tooltip {
        let _ = draw.gui_tooltip(&lines, mouse);
    }
}

#[mod_api::horizon_mod]
impl Hooks for Recipes {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        for setting in settings() {
            let _ = r.register_setting(setting);
        }
        r.register_key_mapping(KeyRegistration::new("recipe", "key.keyboard.r").label("horizon_recipes.key.recipe"));
        r.register_key_mapping(KeyRegistration::new("uses", "key.keyboard.u").label("horizon_recipes.key.uses"));
    }

    /// On the server (single player's included): have it send every recipe type the viewer
    /// shows, so the client sees the server's table, data packs included.
    fn datapack_sync(&self, host: &mut dyn mod_api::ServerHost, event: &mut mod_api::DatapackSyncEvent<'_>) {
        let mut kinds: Vec<String> = VANILLA_KINDS.iter().chain(MOD_KINDS.iter()).map(|s| s.to_string()).collect();
        for id in host.registry_entries("minecraft:recipe_type").unwrap_or_default() {
            kinds.push(id.to_string());
        }
        for kind in kinds {
            if !event.recipe_types.contains(&kind) {
                event.recipe_types.push(kind);
            }
        }
    }

    fn server_tick(&self, host: &mut dyn mod_api::ServerHost, _: &mut mod_api::ServerTickEvent<'_>) {
        let mut probe = {
            let mut slot = self.probe.lock().unwrap_or_else(|e| e.into_inner());
            match slot.take() {
                Some(p) => p,
                None if PROBED.lock().unwrap_or_else(|e| e.into_inner()).is_none() => CraftingProbe::default(),
                None => return,
            }
        };
        if probe.step(host) {
            *PROBED.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::mem::take(&mut probe.found));
            PROBED_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        } else {
            *self.probe.lock().unwrap_or_else(|e| e.into_inner()) = Some(probe);
        }
    }

    fn recipes_received(&self, _: &mut dyn ClientHost, _: &mut RecipesReceivedEvent<'_>) {
        let mut st = self.state();
        st.dirty = true;
        st.builder = None; // start again from the new recipes
    }

    fn client_player_logging_in(&self, _: &mut dyn ClientHost, _: &mut mod_api::ClientPlayerLoggingInEvent) {
        let mut st = self.state();
        *st = State::default();
        st.in_world = true;
    }

    fn client_player_logging_out(&self, _: &mut dyn ClientHost, _: &mut mod_api::ClientPlayerLoggingOutEvent) {
        *self.state() = State::default();
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent) {
        self.state().tick += 1;
        self.update(host);
    }

    // Some game builds (native ones) may not tick wasm mods: frames drive the same work.
    fn render_frame_pre(&self, host: &mut dyn ClientHost, _: &mut mod_api::RenderFramePreEvent) {
        self.state().frames += 1;
        self.update(host);
    }

    /// Room right of the window for the list, as JEI takes.
    fn screen_room(&self, _: &dyn ClientHost, event: &mut ScreenRoomEvent<'_>) {
        if self.state().index.is_some() {
            event.right = event.right.max(ROOM);
        }
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if !listed(event.screen) || !host.on(ID) {
            return;
        }
        let rect = event.screen.rect;
        let mouse = event.screen.mouse;
        let list_tip = self.draw_list(host, event.draw, rect, mouse);
        let widgets = self.widgets(rect);
        let (keys, names) = {
            let st = self.state();
            let names: HashMap<String, String> = st
                .index
                .as_ref()
                .map(|ix| ix.items.iter().map(|i| (i.id.clone(), i.name.clone())).collect())
                .unwrap_or_default();
            (st.keys.clone(), names)
        };
        let name = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_string());
        if let Some(widgets) = widgets {
            let states = |s: &'static str| {
                if let Some(found) = self.state().states.get(s) {
                    return *found;
                }
                let found = host.block_state_id(s);
                self.state().states.insert(s, found);
                found
            };
            draw(host, event.draw, &widgets, &keys, &states, &name, mouse);
        }
        if let Some(id) = list_tip {
            let _ = event.draw.gui_tooltip(&item_lines(name(&id), &id), mouse);
        }
    }

    fn screen_mouse_button_pressed_pre(&self, host: &dyn ClientHost, event: &mut ScreenMouseButtonPressedPreEvent<'_>) -> Flow {
        if !listed(event.screen) {
            return Flow::Continue;
        }
        let rect = event.screen.rect;
        let mouse = event.screen.mouse;
        let right = event.button == 1;
        // The search field: a click focuses it, a right click clears it, a click away unfocuses.
        let search_rect = self.state().grid.as_ref().map(|g| g.search);
        if let Some(sr) = search_rect {
            if right && inside(sr, mouse) {
                self.with_search(|w, id| {
                    if let Some(f) = w.text_field_mut(id) {
                        f.set_value("");
                    }
                    w.set_focus(host, Some(id));
                });
                self.research();
                return Flow::Cancel;
            }
            let outcome = self.with_search(|w, _| w.mouse_pressed(host, mouse, event.button, event.modifiers));
            if outcome.is_some_and(|o| o.handled()) {
                return Flow::Cancel;
            }
        }
        // The recipe page.
        if let Some(widgets) = self.widgets(rect) {
            if inside(model::page_area(rect), mouse) {
                if let Some(action) = model::hit(&widgets, mouse) {
                    self.act(action, right, event.modifiers & SHIFT != 0, rect);
                }
                return Flow::Cancel;
            }
        }
        // The list.
        let grid = self.state().grid.clone();
        let Some(grid) = grid else { return Flow::Continue };
        if inside(grid.prev, mouse) || inside(grid.next, mouse) {
            self.state().page = grid.turned(inside(grid.next, mouse));
            return Flow::Cancel;
        }
        let Some(i) = grid.cell_at(mouse) else { return Flow::Continue };
        let (item, key) = {
            let st = self.state();
            let Some(ix) = &st.index else { return Flow::Continue };
            let Some(item) = st.shown.get(i).map(|&k| ix.items[k].id.clone()) else { return Flow::Continue };
            let key = st.keys.get(&item).copied();
            (item, key)
        };
        let give = host.setting_bool("give").unwrap_or(false);
        if let (true, Some(key)) = (give, key) {
            let count = if right { host.max_stack_size(key).unwrap_or(64) } else { 1 };
            self.state().pending.push(Pending::Give(key, count, item));
        } else {
            self.open(&item, if right { Mode::Uses } else { Mode::Recipes });
        }
        Flow::Cancel
    }

    /// The wheel turns the recipe page over it, or the list's page over the list.
    fn screen_mouse_scrolled_pre(&self, _: &dyn ClientHost, event: &mut ScreenMouseScrolledPreEvent<'_>) -> Flow {
        if !listed(event.screen) {
            return Flow::Continue;
        }
        let rect = event.screen.rect;
        let mouse = event.screen.mouse;
        let forward = event.scroll[1] < 0.0;
        if self.widgets(rect).is_some() && inside(model::page_area(rect), mouse) {
            self.act(Action::Turn(forward), false, false, rect);
            return Flow::Cancel;
        }
        let mut st = self.state();
        if let Some(grid) = st.grid.clone().filter(|g| inside(g.area, mouse)) {
            st.page = grid.turned(forward);
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn screen_char_typed_pre(&self, host: &dyn ClientHost, event: &mut ScreenCharTypedPreEvent<'_>) -> Flow {
        if !listed(event.screen) || !self.search_focused() {
            return Flow::Continue;
        }
        let outcome = self.with_search(|w, _| w.char_typed(host, event.c));
        if matches!(outcome, Some(Outcome::Changed(_))) {
            self.research();
        }
        Flow::Cancel
    }

    fn screen_key_pressed_pre(&self, host: &dyn ClientHost, event: &mut ScreenKeyPressedPreEvent<'_>) -> Flow {
        if !listed(event.screen) {
            return Flow::Continue;
        }
        let rect = event.screen.rect;
        // Typing in the search field: every key is the field's (E doesn't close the screen).
        if self.search_focused() {
            if is_key(event.key, "escape") || is_key(event.key, "enter") {
                self.with_search(|w, _| w.set_focus(host, None));
                return Flow::Cancel;
            }
            let outcome = self.with_search(|w, _| w.key_pressed(host, event.key, event.modifiers));
            if matches!(outcome, Some(Outcome::Changed(_))) {
                self.research();
            }
            return Flow::Cancel;
        }
        if self.widgets(rect).is_some() {
            if is_key(event.key, "escape") {
                self.act(Action::Close, false, false, rect);
                return Flow::Cancel;
            }
            if is_key(event.key, "backspace") {
                self.act(Action::Back, false, false, rect);
                return Flow::Cancel;
            }
        }
        if event.repeat {
            return Flow::Continue;
        }
        // R and U over an item: on the page, in the list, or in any slot.
        let mode = if bound(host, "recipe", "key.keyboard.r", event.key) {
            Mode::Recipes
        } else if bound(host, "uses", "key.keyboard.u", event.key) {
            Mode::Uses
        } else {
            return Flow::Continue;
        };
        match self.hovered(host, rect, event.screen.mouse) {
            Some(id) => {
                self.open(&id, mode);
                Flow::Cancel
            }
            None => Flow::Continue,
        }
    }

    /// The game's own item tooltips (slots, the hotbar…) name the item's mod too.
    fn item_tooltip(&self, host: &dyn ClientHost, event: &mut mod_api::ItemTooltipEvent<'_>) {
        if !host.on(ID) {
            return;
        }
        let id = event.stack.item().id(host);
        let line = mod_line(&id);
        if !event.lines.iter().any(|(t, _)| *t == line) {
            event.lines.push((line, u32::MAX));
        }
    }

    fn screen_closing(&self, host: &dyn ClientHost, _: &mut ScreenClosingEvent<'_>) {
        self.state().viewer.close();
        self.with_search(|w, _| w.set_focus(host, None));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_is_one_the_game_takes() {
        for setting in settings() {
            assert_eq!(setting.check(), Ok(()), "{}", setting.key);
        }
    }
}
