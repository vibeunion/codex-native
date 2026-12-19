//! Command center behavior preferences and horizontal attachment strip scroll clamping.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandCenterBehavior {
    pub auto_close_on_switch: bool,
    pub preserve_query_on_reopen: bool,
}

impl Default for CommandCenterBehavior {
    fn default() -> Self {
        Self {
            auto_close_on_switch: true,
            preserve_query_on_reopen: false,
        }
    }
}

/// Computes the clamped horizontal scroll offset for a composer attachment strip under wheel input.
pub fn compute_attachment_scroll_offset(
    current_offset: f32,
    wheel_delta: f32,
    viewport_width: f32,
    content_width: f32,
) -> f32 {
    let max_offset = (content_width - viewport_width).max(0.0);
    (current_offset + wheel_delta).clamp(0.0, max_offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_horizontal_attachment_scroll_offset() {
        assert_eq!(
            compute_attachment_scroll_offset(0.0, -50.0, 200.0, 500.0),
            0.0
        );
        assert_eq!(
            compute_attachment_scroll_offset(0.0, 120.0, 200.0, 500.0),
            120.0
        );
        assert_eq!(
            compute_attachment_scroll_offset(250.0, 100.0, 200.0, 500.0),
            300.0
        );
        assert_eq!(
            compute_attachment_scroll_offset(10.0, 20.0, 400.0, 200.0),
            0.0
        );
    }
}
