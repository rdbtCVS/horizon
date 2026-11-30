//! The `client_targeting` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The crosshair targets a hangable entity: `kind` is `"painting"` or
    /// `"item_frame"` and `id` its network id. Set `canceled` to `true` and
    /// the entity is skipped: the look continues to the block behind it.
    /// Client-side, fired from `Game::painting_hit` and `Game::frame_hit`.
    #[hook(side = "client", contract = "cancel", out = "canceled")]
    fn client_targeting();
}
