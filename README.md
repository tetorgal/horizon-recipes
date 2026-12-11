# Horizon Recipes — JEI for Horizon, with Create support

**Looking for JEI (Just Enough Items) with Create compatibility on Horizon?** This is it.

Horizon Recipes is a recipe viewer for Horizon (the Rust rewrite of Minecraft Java), written as a WASM
mod. It replaces JEI: the searchable item list beside your inventory, recipes and uses for any item, and
**Create's recipe types drawn the way Create's own JEI pages show them**, with animated 3D machines.

## Features

- **Item list** beside every container screen (inventory, chests, crafting table, furnaces…), with search
  (`@create` filters by mod), and paging with the mouse wheel or the arrows.
- **R** over an item shows its recipes, **U** its uses, over the list, any slot, or the recipe page.
  Both keys can be rebound in Controls.
- **JEI-style window**: category tabs, the stations each category needs, and a **+** that moves a crafting
  recipe's ingredients into the grid.
- **Create compatibility** (Create for Horizon, `create_rs`):
  - Mixing, compacting, pressing, milling, crushing, cutting, deploying, filling, draining, washing and
    haunting, each with its **animated machine** (mixer over basin, press over depot, blaze burner when heated).
  - **Mechanical crafting** patterns with the number of crafters needed.
  - **Sequenced assembly** pages: numbered steps with their machines, loops (↻ ×5) and the leftover pool.
- **Mod names** in blue under every item name ("Minecraft", "Create (Rust)"…), in the list and in the game's own tooltips.
- **Cheat mode**: turn on "Click gives items" in Options > Mods to get items by clicking them in creative.

## Install

1. Download or build `horizon_recipes.hmod` and copy it into your instance's `horizon-mods/` folder.
2. In that instance's `horizon-mods.txt`, add:
   ```
   mod.horizon_recipes:true
   mod.jei:false
   ```
   The second line turns off the built-in JEI, which uses the same item panel.

## Build

```sh
cargo test
cargo horizon-mod build --wasm   # → target/horizon-mod/horizon_recipes.hmod
```

Requires `cargo-horizon-mod` and the `wasm32` Rust target.

Keywords: JEI, Just Enough Items, REI, EMI, recipe viewer, Create, Create mod, Horizon, Minecraft.
