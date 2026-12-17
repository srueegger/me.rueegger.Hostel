// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Where the guest screen sits inside the widget: scaled to fit, keeping its
//! aspect ratio, centered. Also maps pointer positions back to the guest.

/// The guest screen placed in the widget, in widget coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    pub width: f64,
    pub height: f64,
}

impl Placement {
    /// Fits a `guest_width` x `guest_height` screen into the widget. The
    /// screen is never scaled up beyond `max_scale` (1.0 keeps pixels sharp
    /// when the widget is larger than the guest screen).
    pub fn fit(
        widget_width: f64,
        widget_height: f64,
        guest_width: f64,
        guest_height: f64,
        max_scale: f64,
    ) -> Option<Placement> {
        if guest_width <= 0.0 || guest_height <= 0.0 || widget_width <= 0.0 || widget_height <= 0.0
        {
            return None;
        }
        let scale = (widget_width / guest_width)
            .min(widget_height / guest_height)
            .min(max_scale);
        let width = guest_width * scale;
        let height = guest_height * scale;
        Some(Placement {
            x: ((widget_width - width) / 2.0).floor(),
            y: ((widget_height - height) / 2.0).floor(),
            scale,
            width,
            height,
        })
    }

    /// The guest pixel under a widget position, clamped to the screen.
    pub fn guest_position(self, x: f64, y: f64, guest_width: f64, guest_height: f64) -> (i32, i32) {
        let gx = ((x - self.x) / self.scale).clamp(0.0, guest_width - 1.0);
        let gy = ((y - self.y) / self.scale).clamp(0.0, guest_height - 1.0);
        (gx as i32, gy as i32)
    }
}

/// The guest resolution to ask for when the widget has this size: device
/// pixels, rounded down to an even width (some guest drivers need it).
pub fn requested_resolution(
    widget_width: i32,
    widget_height: i32,
    scale_factor: f64,
) -> Option<(i32, i32)> {
    let width = ((widget_width as f64 * scale_factor) as i32) & !1;
    let height = (widget_height as f64 * scale_factor) as i32;
    (width >= 320 && height >= 200).then_some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_wide_widget_with_side_bars() {
        let p = Placement::fit(2000.0, 1000.0, 1024.0, 768.0, 2.0).unwrap();
        assert!((p.scale - 1000.0 / 768.0).abs() < 1e-9);
        assert_eq!(p.y, 0.0);
        assert!(p.x > 0.0);
        assert!((p.x * 2.0 + p.width - 2000.0).abs() <= 1.0);
    }

    #[test]
    fn never_scales_beyond_the_limit() {
        let p = Placement::fit(4000.0, 3000.0, 800.0, 600.0, 1.0).unwrap();
        assert_eq!(p.scale, 1.0);
        assert_eq!((p.x, p.y), (1600.0, 1200.0));
    }

    #[test]
    fn maps_pointer_to_guest_pixels() {
        let p = Placement::fit(1600.0, 1200.0, 800.0, 600.0, 2.0).unwrap();
        assert_eq!(p.scale, 2.0);
        assert_eq!(p.guest_position(0.0, 0.0, 800.0, 600.0), (0, 0));
        assert_eq!(p.guest_position(801.0, 401.0, 800.0, 600.0), (400, 200));
        // Outside the screen: clamped to the edge
        assert_eq!(p.guest_position(5000.0, -10.0, 800.0, 600.0), (799, 0));
    }

    #[test]
    fn empty_sizes_have_no_placement() {
        assert_eq!(Placement::fit(0.0, 100.0, 800.0, 600.0, 1.0), None);
        assert_eq!(Placement::fit(100.0, 100.0, 0.0, 600.0, 1.0), None);
    }

    #[test]
    fn resolution_follows_device_pixels() {
        assert_eq!(requested_resolution(1001, 700, 1.0), Some((1000, 700)));
        assert_eq!(requested_resolution(800, 600, 2.0), Some((1600, 1200)));
        assert_eq!(requested_resolution(100, 100, 1.0), None);
        // Fractional scaling (125 %): exact device pixels, not rounded up to 2x
        assert_eq!(requested_resolution(1200, 800, 1.25), Some((1500, 1000)));
    }
}
