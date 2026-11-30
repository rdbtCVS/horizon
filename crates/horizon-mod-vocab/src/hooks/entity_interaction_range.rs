//! The `entity_interaction_range` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The player's interaction range for `attribute`
    /// (`minecraft:block_interaction_range` or
    /// `minecraft:entity_interaction_range`), asked each tick and before
    /// every attack or entity use. `survival` and `creative` are vanilla's
    /// values; set `range` to replace the attribute's answer.
    #[hook(side = "client", contract = "replace", out = "range")]
    fn entity_interaction_range();
}
