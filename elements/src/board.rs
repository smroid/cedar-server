// Copyright (c) 2026 Steven Rosenthal smr@dt3.org
// See LICENSE file in root directory for license terms.

use std::{fs, sync::OnceLock};

/// Identification of the board we're running on, from the devicetree. Fields
/// are empty where unavailable, e.g. on x86 dev hosts, which have no
/// devicetree.
#[derive(Debug)]
pub struct BoardInfo {
    /// E.g. "Raspberry Pi Zero 2 W Rev 1.0".
    pub model: String,
    pub serial_number: String,
}

/// Returns the board's identification, read once and cached.
pub fn board_info() -> &'static BoardInfo {
    static BOARD_INFO: OnceLock<BoardInfo> = OnceLock::new();
    BOARD_INFO.get_or_init(|| BoardInfo {
        model: read_devicetree_string("model"),
        serial_number: read_devicetree_string("serial-number"),
    })
}

/// Reads a string property from the devicetree root, without the trailing
/// NUL; empty if unavailable.
fn read_devicetree_string(name: &str) -> String {
    fs::read_to_string(format!("/sys/firmware/devicetree/base/{}", name))
        .unwrap_or_default()
        .trim_end_matches('\0')
        .to_string()
}
