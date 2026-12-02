//! The `client_click_input` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The local player's attack/use input for one client tick, before the
    /// engine consumes it (`Minecraft.handleKeybinds`): `vanilla` carries the
    /// engine's current values — the delays (`miss_time`, `right_click_delay`,
    /// `use_delay`), the clicks queued this tick (`attack_clicks`, `use_clicks`)
    /// and the held buttons (`attack_down`, `use_down`). `held_repeat` is
    /// `false` for the queued-click phase and `true` for the held use/attack
    /// repeat within the same client tick. Return `Some` to replace the whole
    /// input or `None` to keep vanilla.
    #[hook(side = "client", contract = "replace", out = "input")]
    fn client_click_input(held_repeat: bool, vanilla: ClickInput, input: &mut Option<ClickInput>);
}
