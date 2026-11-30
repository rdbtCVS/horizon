use super::*;

/// The hook points. Each does nothing in Horizon.
impl Game<'_> {
    /// The crosshair targets a hangable entity: `kind` is `"painting"` or
    /// `"item_frame"` and `id` its network id. Set `canceled` to `true` and
    /// the entity is skipped: the look continues to the block behind it.
    pub(in crate::game) fn native_client_targeting(
        &self,
        kind: &str,
        id: i32,
        canceled: &mut bool,
    ) {
        self.fire_client_targeting(kind, id, canceled);
    }
}
