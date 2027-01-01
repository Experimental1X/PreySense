//! Model-agnostic Acer Gaming WMI fan fallback (`GetGamingFanBehavior`,
//! `SetGamingFanBehavior`, and `SetGamingFanSpeed`) and legacy Turbo / GPU OC
//! (`GetGamingMiscSetting` / `SetGamingMiscSetting`, `GetGamingLED` / `SetGamingLED`)
//! protocol helpers for laptops without native 5-mode Turbo or verified EC fan tables.
//!
//! Bit-packing, slot discovery, direct-duty encoding, and legacy Turbo/GPU-OC payloads
//! are derived from `yavcsd/rusty-predator` (MIT License; see `THIRD_PARTY_NOTICES.md`).

use preysense_contracts::{GpuOc, PowerMode};

/// Total fan slots supported by the Acer Gaming WMI behavior bitmask.
pub const FAN_SLOTS: usize = 8;

/// WMI method name used to probe per-slot fan behavior.
pub const METHOD_GET_FAN_BEHAVIOR: &str = "GetGamingFanBehavior";

/// WMI method names used to read/write the legacy Turbo LED indicator.
pub const METHOD_GET_GAMING_LED: &str = "GetGamingLED";
pub const METHOD_SET_GAMING_LED: &str = "SetGamingLED";

/// Legacy `AcerGamingFunction` misc/LED payloads.
pub const WMI_MISC_TURBO_FLAG: u64 = 0x0001;
pub const WMI_TURBO_FLAG_OFF: u64 = 0x0001;
pub const WMI_TURBO_FLAG_ON: u64 = 0x0101;
pub const WMI_MISC_GPU_OC: u64 = 0x0005;
pub const WMI_GPU_OC_NORMAL: u64 = 0x0005;
pub const WMI_GPU_OC_FASTER: u64 = 0x0105;
pub const WMI_GPU_OC_TURBO: u64 = 0x0205;
pub const WMI_TURBO_LED_QUERY: u64 = 0x0001;
pub const WMI_TURBO_LED_OFF: u64 = 0x00001;
pub const WMI_TURBO_LED_ON: u64 = 0x10001;

/// CPU fan slot indices in `AcerGamingFunction` bitmaps.
pub const CPU_SLOTS: &[usize] = &[0];

/// GPU fan slot indices in `AcerGamingFunction` bitmaps (two-fan and three-fan layouts).
pub const GPU_SLOTS: &[usize] = &[3, 4];

/// Default two-fan slot mask (`0` CPU + `3` GPU) when firmware returns status 0
/// with unset mode bits or telemetry confirms fans are present.
pub const DEFAULT_TWO_FAN_MASK: u32 = (1 << 0) | (1 << 3);

/// Bitmask covering all controllable CPU/GPU fan slots (`0`, `3`, `4`).
pub const CONTROLLABLE_SLOTS_MASK: u32 = (1 << 0) | (1 << 3) | (1 << 4);

/// Logical fan group addressed by Acer Gaming WMI fan commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WmiFanGroup {
    Cpu,
    Gpu,
}

impl WmiFanGroup {
    /// Returns the firmware slot indices assigned to this fan group.
    #[must_use]
    pub const fn slots(self) -> &'static [usize] {
        match self {
            Self::Cpu => CPU_SLOTS,
            Self::Gpu => GPU_SLOTS,
        }
    }
}

/// Firmware fan mode encoded in `GetGamingFanBehavior` / `SetGamingFanBehavior`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum WmiFanMode {
    Auto = 1,
    Max = 2,
    Custom = 3,
}

impl WmiFanMode {
    /// Decodes a 2-bit mode field from `GetGamingFanBehavior`.
    /// `0` indicates an unset or absent fan slot and returns `None`.
    #[must_use]
    pub const fn from_bits(bits: u64) -> Option<Self> {
        match bits {
            1 => Some(Self::Auto),
            2 => Some(Self::Max),
            3 => Some(Self::Custom),
            _ => None,
        }
    }
}

/// Decodes a slot's mode from a raw `GetGamingFanBehavior(1 << slot)` `gmOutput` value.
/// Returns `None` if the status byte is non-zero, `slot >= FAN_SLOTS`, or the mode bits are `0`.
#[must_use]
pub const fn decode_fan_mode(slot: usize, output: u64) -> Option<WmiFanMode> {
    if slot >= FAN_SLOTS || (output & 0xFF) != 0 {
        return None;
    }
    let value = output >> 8;
    let bits = (value >> (2 * slot)) & 0x3;
    WmiFanMode::from_bits(bits)
}

/// Probes fan slots `0..FAN_SLOTS` via `GetGamingFanBehavior(1 << slot)` and returns
/// the bitmask of slots that report a valid fan mode (`Auto`, `Max`, or `Custom`).
///
/// If at least one `GetGamingFanBehavior` call succeeds with status `0` even when mode
/// bits are `0` (as seen on legacy models like PH315-52), falls back to
/// [`DEFAULT_TWO_FAN_MASK`] (`0x0009`) instead of returning an empty mask.
pub fn discover_present_slots<F>(mut probe_get_behavior: F) -> u32
where
    F: FnMut(u64) -> Option<u64>,
{
    let mut present_mask: u32 = 0;
    let mut any_status_zero = false;
    for slot in 0..FAN_SLOTS {
        if let Some(output) = probe_get_behavior(1u64 << slot) {
            if (output & 0xFF) == 0 {
                any_status_zero = true;
            }
            if decode_fan_mode(slot, output).is_some() {
                present_mask |= 1u32 << slot;
            }
        }
    }
    if !has_controllable_slots(present_mask) && any_status_zero {
        return DEFAULT_TWO_FAN_MASK;
    }
    present_mask
}

/// Returns `true` when `present_mask` includes at least one controllable CPU or GPU slot.
#[must_use]
pub const fn has_controllable_slots(present_mask: u32) -> bool {
    (present_mask & CONTROLLABLE_SLOTS_MASK) != 0
}

/// Iterates the present slot indices belonging to `group`.
pub fn present_slots_for_group(
    group: WmiFanGroup,
    present_mask: u32,
) -> impl Iterator<Item = usize> {
    group
        .slots()
        .iter()
        .copied()
        .filter(move |&slot| (present_mask & (1u32 << slot)) != 0)
}

/// Encodes a `SetGamingFanBehavior` `gmInput` bitmap for `items` across `present_mask`.
///
/// Bits `0..15` carry the slot presence mask and bits `16 + 2*slot` carry each slot's
/// 2-bit [`WmiFanMode`].
#[must_use]
pub fn behavior_input(items: &[(WmiFanGroup, WmiFanMode)], present_mask: u32) -> u64 {
    let mut bitmap: u64 = 0;
    let mut modes: u64 = 0;
    for &(group, mode) in items {
        for &slot in group.slots() {
            if slot < FAN_SLOTS && (present_mask & (1u32 << slot)) != 0 {
                bitmap |= 1u64 << slot;
                modes |= (mode as u64) << (2 * slot);
            }
        }
    }
    bitmap | (modes << 16)
}

/// Encodes a uniform [`WmiFanMode`] across all present CPU and GPU slots.
#[must_use]
pub fn uniform_behavior_input(mode: WmiFanMode, present_mask: u32) -> u64 {
    behavior_input(
        &[(WmiFanGroup::Cpu, mode), (WmiFanGroup::Gpu, mode)],
        present_mask,
    )
}

/// Returns the 1-based firmware fan ID used by `SetGamingFanSpeed` for `slot`.
#[must_use]
pub const fn speed_id(slot: usize) -> u64 {
    (slot as u64) + 1
}

/// Encodes a direct `SetGamingFanSpeed` `gmInput` payload: `(slot + 1) | ((duty as u64) << 8)`.
#[must_use]
pub const fn speed_direct_input(slot: usize, duty: u8) -> u64 {
    speed_id(slot) | ((duty as u64) << 8)
}

/// Decodes `GetGamingMiscSetting(0x0001)` (`gmOutput`) into Turbo flag state (`false`/`true`).
#[must_use]
pub const fn decode_turbo_flag(output: u64) -> Option<bool> {
    if (output & 0xFF) != 0 {
        return None;
    }
    match (output >> 8) & 0xFF {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Encodes `SetGamingMiscSetting` `gmInput` for the legacy Turbo flag (`0x001` off, `0x101` on).
#[must_use]
pub const fn encode_turbo_flag(enabled: bool) -> u64 {
    if enabled {
        WMI_TURBO_FLAG_ON
    } else {
        WMI_TURBO_FLAG_OFF
    }
}

/// Decodes `GetGamingLED(0x0001)` (`gmOutput`) into Turbo LED state (`(payload & 3) == 1`).
#[must_use]
pub const fn decode_turbo_led(output: u64) -> Option<bool> {
    if (output & 0xFF) != 0 {
        return None;
    }
    let payload = output >> 8;
    match payload & 0x3 {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Encodes `SetGamingLED` `gmInput` for the legacy Turbo LED (`0x00001` off, `0x10001` on).
#[must_use]
pub const fn encode_turbo_led(enabled: bool) -> u64 {
    if enabled {
        WMI_TURBO_LED_ON
    } else {
        WMI_TURBO_LED_OFF
    }
}

/// Returns `true` when `GetGamingMiscSetting(0x0005)` reports a supported GPU OC value
/// (`status == 0` and `(value & 0x0F) <= 3`).
#[must_use]
pub const fn decode_gpu_oc_supported(output: u64) -> bool {
    (output & 0xFF) == 0 && ((output >> 8) & 0x0F) <= 3
}

/// Decodes `GetGamingMiscSetting(0x0005)` (`gmOutput`) masking the payload nibble with `& 0x0F`.
#[must_use]
pub const fn decode_gpu_oc(output: u64) -> Option<GpuOc> {
    if (output & 0xFF) != 0 {
        return None;
    }
    match (output >> 8) & 0x0F {
        0 => Some(GpuOc::Normal),
        1 => Some(GpuOc::Faster),
        2 => Some(GpuOc::Turbo),
        _ => None,
    }
}

/// Encodes `SetGamingMiscSetting` `gmInput` for GPU OC (`0x005`, `0x105`, `0x205`).
#[must_use]
pub const fn encode_gpu_oc(oc: GpuOc) -> u64 {
    ((oc as u64) << 8) | WMI_MISC_GPU_OC
}

/// Clamps GPU OC for non-Turbo modes so `0x205` (`GpuOc::Turbo`) is never written outside Turbo.
#[must_use]
pub const fn effective_gpu_oc(oc: GpuOc, turbo_active: bool) -> GpuOc {
    if turbo_active {
        GpuOc::Turbo
    } else if matches!(oc, GpuOc::Turbo) {
        GpuOc::Faster
    } else {
        oc
    }
}

/// Selectable modes advertised on legacy Turbo/GPU-OC firmware when `GetGamingMiscSetting(0x0A)`
/// does not advertise native 5-mode Turbo.
#[must_use]
pub fn legacy_supported_modes() -> Vec<PowerMode> {
    vec![
        PowerMode::Eco,
        PowerMode::Balanced,
        PowerMode::Performance,
        PowerMode::Turbo,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn behavior_bitmap_matches_two_fan_and_three_fan_layouts() {
        let two_fans = (1u32 << 0) | (1u32 << 3);
        assert_eq!(
            uniform_behavior_input(WmiFanMode::Auto, two_fans),
            0x0041_0009
        );
        assert_eq!(
            uniform_behavior_input(WmiFanMode::Max, two_fans),
            0x0082_0009
        );
        assert_eq!(
            uniform_behavior_input(WmiFanMode::Custom, two_fans),
            0x00C3_0009
        );

        let three_fans = (1u32 << 0) | (1u32 << 3) | (1u32 << 4);
        assert_eq!(
            uniform_behavior_input(WmiFanMode::Auto, three_fans),
            0x0141_0019
        );
        assert_eq!(
            uniform_behavior_input(WmiFanMode::Max, three_fans),
            0x0282_0019
        );
        assert_eq!(
            uniform_behavior_input(WmiFanMode::Custom, three_fans),
            0x03C3_0019
        );
    }

    #[test]
    fn direct_speed_payload_matches_slot_ids() {
        assert_eq!(speed_id(0), 1);
        assert_eq!(speed_id(3), 4);
        assert_eq!(speed_id(4), 5);
        assert_eq!(speed_direct_input(0, 50), 0x3201);
        assert_eq!(speed_direct_input(3, 50), 0x3204);
        assert_eq!(speed_direct_input(4, 50), 0x3205);
        assert_eq!(speed_direct_input(0, 0), 0x0001);
        assert_eq!(speed_direct_input(3, 100), 0x6404);
    }

    #[test]
    fn decode_fan_mode_and_slot_discovery_handle_present_and_absent_slots() {
        // Slot 0 = Auto (1 << (8 + 0)), Slot 3 = Custom (3 << (8 + 6)), Slot 4 = Max (2 << (8 + 8))
        let mask = discover_present_slots(|arg| match arg {
            1 => Some(1u64 << 8),
            8 => Some(3u64 << 14),
            16 => Some(2u64 << 16),
            // Status non-zero -> absent
            2 => Some(0x01 | (1u64 << 10)),
            // Mode bits 0 -> absent
            4 => Some(0),
            _ => None,
        });
        assert_eq!(mask, (1 << 0) | (1 << 3) | (1 << 4));
        assert!(has_controllable_slots(mask));
        assert_eq!(
            present_slots_for_group(WmiFanGroup::Cpu, mask).collect::<Vec<_>>(),
            vec![0]
        );
        assert_eq!(
            present_slots_for_group(WmiFanGroup::Gpu, mask).collect::<Vec<_>>(),
            vec![3, 4]
        );

        assert_eq!(decode_fan_mode(0, 1u64 << 8), Some(WmiFanMode::Auto));
        assert_eq!(decode_fan_mode(3, 3u64 << 14), Some(WmiFanMode::Custom));
        assert_eq!(decode_fan_mode(4, 2u64 << 16), Some(WmiFanMode::Max));
        assert_eq!(decode_fan_mode(0, 0x01 | (1u64 << 8)), None);
        assert_eq!(decode_fan_mode(0, 0), None);
        assert_eq!(decode_fan_mode(8, 1u64 << 24), None);
        assert!(!has_controllable_slots(1 << 1));

        // Legacy PH315-52 behavior: status 0 with mode bits 0 falls back to two-fan mask 0x0009.
        assert_eq!(discover_present_slots(|_| Some(0)), DEFAULT_TWO_FAN_MASK);
        // All non-zero status -> unavailable (mask 0).
        assert_eq!(discover_present_slots(|_| Some(0x01)), 0);
    }

    #[test]
    fn legacy_turbo_and_gpu_oc_helpers_encode_and_decode_exact_payloads() {
        assert_eq!(encode_turbo_flag(false), 0x0001);
        assert_eq!(encode_turbo_flag(true), 0x0101);
        assert_eq!(decode_turbo_flag(0x0000), Some(false));
        assert_eq!(decode_turbo_flag(0x0100), Some(true));
        assert_eq!(decode_turbo_flag(0x0101), None);

        assert_eq!(encode_turbo_led(false), 0x00001);
        assert_eq!(encode_turbo_led(true), 0x10001);
        assert_eq!(decode_turbo_led(0x0000), Some(false));
        assert_eq!(decode_turbo_led(0x0100), Some(true));
        assert_eq!(decode_turbo_led(0x0001), None);

        assert_eq!(encode_gpu_oc(GpuOc::Normal), 0x0005);
        assert_eq!(encode_gpu_oc(GpuOc::Faster), 0x0105);
        assert_eq!(encode_gpu_oc(GpuOc::Turbo), 0x0205);
        // Firmware returns 0x2L in upper byte (e.g. 0x20 Normal, 0x21 Faster, 0x22 Turbo)
        assert_eq!(decode_gpu_oc(0x2000), Some(GpuOc::Normal));
        assert_eq!(decode_gpu_oc(0x2100), Some(GpuOc::Faster));
        assert_eq!(decode_gpu_oc(0x2200), Some(GpuOc::Turbo));
        assert_eq!(decode_gpu_oc(0x2001), None);
        assert!(decode_gpu_oc_supported(0x2000));
        assert!(decode_gpu_oc_supported(0x2300));
        assert!(!decode_gpu_oc_supported(0x2400));

        assert_eq!(effective_gpu_oc(GpuOc::Turbo, false), GpuOc::Faster);
        assert_eq!(effective_gpu_oc(GpuOc::Normal, true), GpuOc::Turbo);
    }
}
