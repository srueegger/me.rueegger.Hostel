// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Keyboard: GDK hardware keycodes to PC scan codes (set 1, "XT").
//!
//! Hostel sends the physical key, not the character: the guest applies its
//! own keyboard layout, so a Swiss German keyboard behaves in the guest like
//! a Swiss German keyboard. On Wayland and on X11 with evdev, GDK reports the
//! Linux input code plus 8.
//!
//! SPICE encodes extended keys (E0 prefix) as 0x100 + code.

/// The X11/Wayland keycode offset over Linux input event codes.
const EVDEV_OFFSET: u32 = 8;

/// Linux input event codes from 89 on that do not equal their scan code.
/// Codes 1 to 88 (Escape to F12) are identical in both sets.
const EXTENDED: &[(u32, u32)] = &[
    (89, 0x73),   // KEY_RO (Japanese)
    (92, 0x79),   // KEY_HENKAN
    (93, 0x70),   // KEY_KATAKANAHIRAGANA
    (94, 0x7b),   // KEY_MUHENKAN
    (96, 0x11c),  // KEY_KPENTER
    (97, 0x11d),  // KEY_RIGHTCTRL
    (98, 0x135),  // KEY_KPSLASH
    (99, 0x137),  // KEY_SYSRQ (Print Screen)
    (100, 0x138), // KEY_RIGHTALT (AltGr)
    (102, 0x147), // KEY_HOME
    (103, 0x148), // KEY_UP
    (104, 0x149), // KEY_PAGEUP
    (105, 0x14b), // KEY_LEFT
    (106, 0x14d), // KEY_RIGHT
    (107, 0x14f), // KEY_END
    (108, 0x150), // KEY_DOWN
    (109, 0x151), // KEY_PAGEDOWN
    (110, 0x152), // KEY_INSERT
    (111, 0x153), // KEY_DELETE
    (113, 0x120), // KEY_MUTE
    (114, 0x12e), // KEY_VOLUMEDOWN
    (115, 0x130), // KEY_VOLUMEUP
    (116, 0x15e), // KEY_POWER
    (117, 0x59),  // KEY_KPEQUAL
    (119, 0x146), // KEY_PAUSE
    (121, 0x7e),  // KEY_KPCOMMA
    (124, 0x7d),  // KEY_YEN
    (125, 0x15b), // KEY_LEFTMETA
    (126, 0x15c), // KEY_RIGHTMETA
    (127, 0x15d), // KEY_COMPOSE (Menu)
];

/// The scan code for a GDK hardware keycode, or `None` for keys the guest
/// cannot receive.
pub fn scancode(hardware_keycode: u32) -> Option<u32> {
    let code = hardware_keycode.checked_sub(EVDEV_OFFSET)?;
    match code {
        1..=88 => Some(code),
        _ => EXTENDED
            .iter()
            .find(|(evdev, _)| *evdev == code)
            .map(|(_, scancode)| *scancode),
    }
}

#[cfg(test)]
mod tests {
    use super::scancode;

    // GDK keycodes are Linux input codes + 8.
    fn key(evdev: u32) -> Option<u32> {
        scancode(evdev + 8)
    }

    #[test]
    fn main_block_is_identity() {
        assert_eq!(key(1), Some(0x01)); // Escape
        assert_eq!(key(16), Some(0x10)); // Q
        assert_eq!(key(28), Some(0x1c)); // Enter
        assert_eq!(key(42), Some(0x2a)); // Left Shift
        assert_eq!(key(86), Some(0x56)); // < > on ISO keyboards (Swiss layout)
        assert_eq!(key(88), Some(0x58)); // F12
    }

    #[test]
    fn extended_keys_carry_the_e0_prefix() {
        assert_eq!(key(100), Some(0x138)); // AltGr, needed for @ # | on Swiss keyboards
        assert_eq!(key(97), Some(0x11d)); // Right Ctrl
        assert_eq!(key(103), Some(0x148)); // Up
        assert_eq!(key(111), Some(0x153)); // Delete
        assert_eq!(key(125), Some(0x15b)); // Super
    }

    #[test]
    fn unknown_keys_are_dropped() {
        assert_eq!(scancode(0), None);
        assert_eq!(scancode(8), None);
        assert_eq!(key(90), None);
        assert_eq!(key(500), None);
    }

    #[test]
    fn no_scan_code_is_used_twice() {
        let mut seen = std::collections::HashSet::new();
        for evdev in 1..300 {
            if let Some(code) = key(evdev) {
                assert!(seen.insert(code), "scan code {code:#x} used twice");
            }
        }
    }
}
