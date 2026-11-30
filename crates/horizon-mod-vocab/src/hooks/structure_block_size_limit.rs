//! The `structure_block_size_limit` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Maximum size/offset limit for structure block operations.
    /// `limit` starts as the vanilla limit (48); a replace listener can override it.
    /// Server-side.
    #[hook(side = "server", contract = "replace", out = "limit")]
    fn structure_block_size_limit();
}
