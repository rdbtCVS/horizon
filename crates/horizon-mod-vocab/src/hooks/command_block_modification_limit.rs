//! The `command_block_modification_limit` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Maximum block modification limit for `/fill`, `/clone`, and `/fillbiome`.
    /// `limit` starts as the vanilla `MAX_BLOCK_MODIFICATIONS` game rule value;
    /// a replace listener can override it. Server-side.
    #[hook(side = "server", contract = "replace", out = "limit")]
    fn command_block_modification_limit();
}
