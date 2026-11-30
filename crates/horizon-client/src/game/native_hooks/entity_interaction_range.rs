use super::*;

impl Game<'_> {
    /// The player's interaction range for `attribute`.
    pub(in crate::game) fn native_entity_interaction_range(
        &mut self,
        attribute: &str,
        survival: f64,
        creative: f64,
        range: &mut Option<f64>,
    ) {
        self.fire_entity_interaction_range(attribute, survival, creative, range);
    }
}
