//! Private R7, selected NVIDIA compute programs from recompdev/tequila v0.8.1
//! (7a1051a, GPL-3.0-or-later). Exact R6 DXIL and interface matches only.
//! Their original sources are beside the embedded binaries in shaders/r7.
//! Form 0 only. No replacement of alternate dispatches or of a shader swap.
use std::sync::OnceLock;

struct Variant {
    hash: u64,
    binds: &'static str,
    original: [u8; 16],
    code: &'static [u8],
}

macro_rules! shader {
    ($hash:expr, $file:literal, $binds:literal, $original:expr) => {
        Variant { hash: $hash, binds: $binds, original: $original,
            code: include_bytes!(concat!("../../shaders/r7/", $file, ".compute.dxil")) }
    };
}

const VARIANTS: &[Variant] = &[
    shader!(0x0c02_8454_b585_43f0, "0c028454b58543f0", "92a48d1eeb3d5a39", [0xeb, 0x4d, 0xbd, 0xbd, 0xe9, 0xa2, 0x12, 0xee, 0x39, 0xea, 0xfc, 0xf8, 0x25, 0x36, 0xa3, 0xc2]),
    shader!(0x2f03_a2df_1050_3cef, "2f03a2df10503cef", "262d988e35347c52", [0x70, 0x44, 0x3b, 0xb0, 0x16, 0x14, 0xea, 0x60, 0x65, 0x52, 0xc1, 0x4c, 0xcd, 0x20, 0x26, 0x6e]),
    shader!(0x39f0_e9ae_b156_a61c, "39f0e9aeb156a61c", "358419ff40c52b2e", [0x4f, 0x60, 0x4b, 0x17, 0xfd, 0xf5, 0xac, 0x1b, 0x38, 0x3f, 0x89, 0x1a, 0xe6, 0x34, 0xd2, 0x2c]),
    shader!(0x3b47_1c12_2be7_9b3e, "3b471c122be79b3e", "2b5799969c905409", [0xf6, 0x13, 0xf4, 0x9c, 0x32, 0x65, 0x6f, 0xca, 0xe0, 0x8c, 0x9e, 0x0f, 0x9c, 0x8b, 0x11, 0xc2]),
    shader!(0x3e28_ebd6_128b_d351, "3e28ebd6128bd351", "d4d08c5482fc8bc2", [0x1e, 0x72, 0xe7, 0xe4, 0xb8, 0x3e, 0x19, 0x73, 0x72, 0xda, 0xf3, 0xd8, 0x0e, 0xf4, 0xb8, 0x79]),
    shader!(0x422b_8982_321f_5205, "422b8982321f5205", "1de968086fdc61b2", [0x68, 0x78, 0xaf, 0x17, 0xc2, 0x64, 0x9d, 0x70, 0xb9, 0xe4, 0xcd, 0xf3, 0x74, 0x1a, 0x59, 0x73]),
    shader!(0x4e65_e428_0be4_7b4b, "4e65e4280be47b4b", "20c79870cda5e15e", [0x4e, 0x63, 0x49, 0xb4, 0x7d, 0x50, 0x04, 0x93, 0x5b, 0x92, 0xca, 0x18, 0x55, 0x5f, 0xdf, 0x27]),
    shader!(0x565c_c0b3_8920_b229, "565cc0b38920b229", "f32b219eb8071872", [0xb3, 0x7a, 0xae, 0xf8, 0x98, 0x9d, 0xa9, 0x12, 0x41, 0x2a, 0x01, 0xf7, 0xc3, 0x32, 0x88, 0x3b]),
    shader!(0x5b6e_ed17_c131_f881, "5b6eed17c131f881", "99f67003c4a64cfc", [0xde, 0x33, 0x27, 0xd1, 0x5a, 0xf1, 0xe1, 0xcd, 0x9d, 0xd4, 0x98, 0x6e, 0x64, 0x5c, 0x83, 0x92]),
    shader!(0x5c62_24a6_bc3a_4066, "5c6224a6bc3a4066", "26d9d6d93414a1d9", [0x6b, 0x70, 0xab, 0x61, 0x58, 0x79, 0x48, 0x58, 0x60, 0xe3, 0xe4, 0x44, 0x2e, 0x23, 0xc6, 0x77]),
    shader!(0x6802_9c67_dca0_1425, "68029c67dca01425", "b5db60922ed8f5ae", [0xb9, 0xa6, 0x2a, 0xc4, 0x03, 0x56, 0x5e, 0xb3, 0x19, 0x4c, 0xa5, 0x19, 0xe7, 0xd0, 0xdd, 0x5a]),
    shader!(0x6bb4_93a3_9685_ddcc, "6bb493a39685ddcc", "f531441bff707250", [0x59, 0x94, 0xed, 0x23, 0x1e, 0x15, 0x3b, 0xf4, 0xc2, 0x53, 0x87, 0xdd, 0xfc, 0x44, 0xd6, 0x1a]),
    shader!(0x84ca_b312_955c_0693, "84cab312955c0693", "abc0ab29a968e087", [0xd0, 0x03, 0x2a, 0xf3, 0x81, 0x52, 0x03, 0x19, 0x1a, 0xd0, 0x5a, 0xe1, 0x8c, 0x69, 0x2d, 0x5f]),
    shader!(0x8f9e_b68d_0c6d_d5cf, "8f9eb68d0c6dd5cf", "777c2c08cbe46f6c", [0xf3, 0x2f, 0x28, 0xa8, 0x70, 0x4b, 0x2a, 0x64, 0x88, 0x49, 0xa1, 0xc7, 0x66, 0x52, 0x60, 0x5c]),
    shader!(0x93cb_d0fb_e56c_13e3, "93cbd0fbe56c13e3", "9abbfed6490d9af0", [0xe7, 0xf3, 0xda, 0x90, 0x25, 0x04, 0x13, 0x04, 0x58, 0x55, 0xc6, 0x77, 0xa6, 0x5c, 0x52, 0x2d]),
    shader!(0xa53a_7977_fe76_2268, "a53a7977fe762268", "450b4f6d387f2093", [0xb2, 0xab, 0x2c, 0x37, 0x36, 0x74, 0x9b, 0x79, 0x38, 0xed, 0x5f, 0x8d, 0x25, 0xa5, 0x2d, 0x44]),
    shader!(0xe6d8_226a_6870_f577, "e6d8226a6870f577", "7a24bd7ee69b7b4a", [0x58, 0x38, 0xdb, 0x64, 0xb1, 0xc2, 0xe1, 0x5f, 0xb2, 0x3e, 0xe4, 0x71, 0xcd, 0x24, 0x76, 0xa9]),
];

fn enabled() -> bool {
    static ALLOWED: OnceLock<bool> = OnceLock::new();
    super::super::is_nvidia() && *ALLOWED.get_or_init(|| {
        !std::env::var("LARP_PC_NATIVE_SHADERS")
            .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no"))
    })
}

// Private R21: a single probe-lighting variant adapted from Ememas07/tequila
// 9c9b4f6d (GPL-3.0-or-later). R7 binding and source guards still apply.
const PROBE: u64 = 0x6bb4_93a3_9685_ddcc;
const R20_LIGHT: &[u8] = include_bytes!("../../shaders/r20/6bb493a39685ddcc.compute.dxil");

fn lighting() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::super::dlss_inputs::says("TEQUILA_R20_LIGHT"))
}

fn selected(v: &Variant, light: bool) -> &'static [u8] {
    if light && v.hash == PROBE { R20_LIGHT } else { v.code }
}

// v1.9.0. Only the usual material pass. Native/swap forms and Max RT
// programs keep the precedence and bindings assigned by Pack::program.
const PAINT: Variant = Variant {
    hash: 0xf0c9_1b4d_2578_f5bf,
    binds: "9ae29088f7ee485c",
    original: [0xda, 0xbb, 0x90, 0xcb, 0xf2, 0x11, 0xee, 0xfc, 0x6d, 0xe3, 0x49, 0x6e, 0xac, 0x06, 0x68, 0xfb],
    code: include_bytes!("../../shaders/paint/f0c91b4d2578f5bf.compute.dxil"),
};

fn paint() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::super::dlss_inputs::says("CUBA_V19_PAINT"))
}

fn paint_program(on: bool, usual: &[u8], bindings: &[u8]) -> Option<&'static [u8]> {
    if !on || usual.len() != 20404 || bindings.len() != 1036 || !compatible(&PAINT, usual, bindings) {
        return None;
    }
    // Require both full identities even if a different pack reuses this key.
    (blake3::hash(usual).to_hex().as_str() == "0ae63ee77c5fb9d740ed266670b68ede004d5b9139981156397af0394ac95263"
        && blake3::hash(bindings).to_hex().as_str() == "9ae29088f7ee485cd1f997ba15f5f153d3c1d6db3ae595ae927235befbca4906")
        .then_some(PAINT.code)
}

// v2.0.0. The profile-specific SSS gather. The stock form 82, the
// title's own programs and shader swaps are not candidates.
const SKIN: Variant = Variant {
    hash: 0x940c_2635_dc13_12f4,
    binds: "75a5d4d05edec7b7",
    original: [0xd1, 0x92, 0x1c, 0xde, 0xf6, 0xa7, 0x0c, 0x68, 0x47, 0xbc, 0xc1, 0xbd, 0x41, 0x31, 0x8b, 0x0b],
    code: include_bytes!("../../shaders/skin/940c2635dc1312f4.compute.dxil"),
};

fn skin() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| super::super::dlss_inputs::says("CUBA_V20_SKIN"))
}

fn skin_program(on: bool, usual: &[u8], bindings: &[u8]) -> Option<&'static [u8]> {
    if !on || usual.len() != 20252 || bindings.len() != 1171 || !compatible(&SKIN, usual, bindings) {
        return None;
    }
    (blake3::hash(usual).to_hex().as_str() == "e95aa366ae65f6c3cd3360f74ab95ea7c49a779ffca171b8e8ec1af57c8bad40"
        && blake3::hash(bindings).to_hex().as_str() == "75a5d4d05edec7b725fbe42d4b287f5ca93a3f4d08be7246b04ce15570b7abfd")
        .then_some(SKIN.code)
}

// Cuba Libre 3.5.0. Beer-XOF and Tequila v1.1.0, GPL-3.0-or-later.
// This is an optional temporal resolve, independent of the existing R20 gather.
const INDIRECT_ID: u64 = 0x34fb_51b8_a031_2e82;
const INDIRECT_CODE: &[u8] = include_bytes!("../../shaders/programs/34fb51b8a0312e82.dxil");

fn steady_light() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| std::env::var("LARP_STEADY_INDIRECT_LIGHT").as_deref() == Ok("1"))
}

fn indirect_program(on: bool, usual: &[u8], bindings: &[u8]) -> Option<&'static [u8]> {
    if !on || usual.len() != 16048 || bindings.len() != 1159 { return None; }
    (blake3::hash(usual).to_hex().as_str() == "1212159065fbff5fbd7598dda8773cfa940153340a4ef8fac8cc4eb46f813a35"
        && blake3::hash(bindings).to_hex().as_str() == "b4e042e2fa5f19105930358c5e4361ed453e229c51ff18c96186dcc514d5e33e")
        .then_some(INDIRECT_CODE)
}

fn v35_set(base: u128, requested: bool) -> u128 {
    if !requested { return base; }
    let mut h = blake3::Hasher::new();
    h.update(&base.to_le_bytes()).update(&INDIRECT_ID.to_le_bytes()).update(INDIRECT_CODE);
    u128::from_le_bytes(h.finalize().as_bytes()[..16].try_into().unwrap())
}

#[test]
fn v35_light_keeps_stock_identity_when_off() {
    let stock = variant_set(true, true, true);
    assert_eq!(v35_set(stock, false), stock);
    assert_ne!(v35_set(stock, true), stock);
    assert!(indirect_program(true, b"", b"").is_none());
}

#[test]
#[ignore = "requires a matching user pack"]
fn v35_light_checks_actual_source_and_bindings() {
    use super::{Pack, Stage, USUAL};
    let path = std::env::var_os("TEQUILA_TEST_PACK").expect("pack fixture");
    let pack = Pack::open(std::path::Path::new(&path)).unwrap();
    let e = pack.entry((INDIRECT_ID, Stage::Compute, USUAL)).unwrap();
    let usual = pack.code(e);
    let bind = &pack.map.bytes()[e.at..e.at + e.bindings];
    assert_eq!(indirect_program(true, &usual, bind), Some(INDIRECT_CODE));
    assert!(indirect_program(false, &usual, bind).is_none());
    let mut bad = bind.to_vec();
    bad[0] ^= 1;
    assert!(indirect_program(true, &usual, &bad).is_none());
    let mut other = usual.to_vec();
    other[120] ^= 1;
    assert!(indirect_program(true, &other, bind).is_none());
    assert!(crate::render::renewed::v35_light_interface(&usual, INDIRECT_CODE));
}

fn variant_set(light: bool, with_paint: bool, with_skin: bool) -> u128 {
    let mut h = blake3::Hasher::new();
    for v in VARIANTS {
        h.update(&v.hash.to_le_bytes()).update(v.binds.as_bytes()).update(&v.original).update(selected(v, light));
    }
    if with_paint {
        h.update(&PAINT.hash.to_le_bytes()).update(PAINT.binds.as_bytes()).update(&PAINT.original).update(PAINT.code);
    }
    if with_skin {
        h.update(&SKIN.hash.to_le_bytes()).update(SKIN.binds.as_bytes()).update(&SKIN.original).update(SKIN.code);
    }
    u128::from_le_bytes(h.finalize().as_bytes()[..16].try_into().unwrap())
}

// The offline audit creates its own device without installing the global
// renderer. Only use this identity after comparing the actual D3D12 header.
#[cfg(test)]
pub(in crate::render) fn audit_identity(vendor: u32) -> u128 {
    if vendor == super::super::driver_profile::NVIDIA && super::super::dlss_inputs::says("LARP_PC_NATIVE_SHADERS") {
        v35_set(variant_set(lighting(), paint(), skin()), steady_light())
    } else {
        0
    }
}

pub(super) fn identity() -> u128 {
    static DIGEST: OnceLock<u128> = OnceLock::new();
    if !enabled() { return 0; }
    *DIGEST.get_or_init(|| v35_set(variant_set(lighting(), paint(), skin()), steady_light()))
}

// The previous digest is only eligible to locate an inventory, never to skip validation.
pub(in crate::render) fn previous_seeds() -> impl Iterator<Item = u128> {
    // v1.9, v1.8 and the earlier pre-lighting set can still locate a complete
    // inventory. Individual PSOs remain keyed by their actual bytecode.
    let light = lighting();
    let on = enabled();
    [(on && steady_light()).then(|| variant_set(light, paint(), skin())),
     (on && skin()).then(|| variant_set(light, paint(), false)),
     (on && paint()).then(|| variant_set(light, false, false)),
     (on && light).then(|| variant_set(false, false, false))].into_iter().flatten()
}

#[test]
fn v20_skin_is_independent_of_lighting_and_paint() {
    let mut keys = std::collections::BTreeSet::new();
    for light in [false, true] {
        for paint in [false, true] {
            for skin in [false, true] {
                assert!(keys.insert(variant_set(light, paint, skin)));
            }
        }
    }
    assert!(VARIANTS.iter().all(|v| v.hash != SKIN.hash));
    assert_ne!(SKIN.hash, PAINT.hash);
}

#[test]
fn v19_paint_has_an_independent_identity_with_and_without_probe_lighting() {
    for light in [false, true] {
        assert_ne!(variant_set(light, true, false), variant_set(light, false, false));
        assert!(!VARIANTS.iter().any(|v| v.hash == PAINT.hash));
    }
}

#[test]
fn r20_only_one_probe_program_changes_with_the_same_interface() {
    assert_ne!(variant_set(true, false, false), variant_set(false, false, false));
    let mut changed = 0;
    for v in VARIANTS {
        let (old, new) = (selected(v, false), selected(v, true));
        assert_eq!(old, v.code);
        if old != new {
            changed += 1;
            assert_eq!(v.hash, PROBE);
            assert_ne!(new[4..20], old[4..20]);
            assert!(crate::render::renewed::r7_same_interface(old, new));
        }
    }
    assert_eq!(changed, 1);
}

fn compatible(v: &Variant, usual: &[u8], bindings: &[u8]) -> bool {
    usual.get(..4) == Some(b"DXBC") && usual.get(4..20) == Some(&v.original[..])
        && &blake3::hash(bindings).to_hex()[..16] == v.binds
}

pub(super) fn select(hash: u64, usual: &[u8], bindings: &[u8]) -> Option<&'static [u8]> {
    if hash == INDIRECT_ID && enabled() && steady_light() {
        let picked = indirect_program(true, usual, bindings);
        static REPORTED: OnceLock<()> = OnceLock::new();
        REPORTED.get_or_init(|| tracing::info!(v35_steady_light=picked.is_some(), "Cuba Libre 3.5: indirect light"));
        return picked;
    }
    if hash == SKIN.hash {
        let on = enabled() && skin();
        let program = skin_program(on, usual, bindings);
        static REPORTED: OnceLock<()> = OnceLock::new();
        REPORTED.get_or_init(|| tracing::info!(
            "Cuba Libre 2.0: skin SSS profile requested={on}, selected={} (CUBA_V20_SKIN)", program.is_some()
        ));
        return program;
    }
    if hash == PAINT.hash {
        let on = enabled() && paint();
        let program = paint_program(on, usual, bindings);
        static REPORTED: OnceLock<()> = OnceLock::new();
        REPORTED.get_or_init(|| tracing::info!(
            "Cuba Libre 1.9: dry car paint reflections requested={on}, selected={} (CUBA_V19_PAINT)", program.is_some()
        ));
        return program;
    }
    let v = &VARIANTS[VARIANTS.binary_search_by_key(&hash, |v| v.hash).ok()?];
    if !enabled() || !compatible(v, usual, bindings) { return None; }
    static FIRST: OnceLock<()> = OnceLock::new();
    FIRST.get_or_init(|| tracing::info!("Private R21: matching NVIDIA compute replacement selected, first={hash:016x}"));
    if v.hash == PROBE {
        static PROBE_SELECTED: OnceLock<()> = OnceLock::new();
        PROBE_SELECTED.get_or_init(|| tracing::info!("Private R21: probe lighting override = {} (TEQUILA_R20_LIGHT)", lighting()));
    }
    Some(selected(v, lighting()))
}

#[cfg(test)]
pub(in crate::render) fn checked(pack: &super::Pack) -> Vec<(u64, &'static [u8])> {
    use super::{Stage, USUAL};
    assert!(VARIANTS.windows(2).all(|p| p[0].hash < p[1].hash));
    VARIANTS.iter().chain([&PAINT, &SKIN]).map(|v| {
        let e = pack.entry((v.hash, Stage::Compute, USUAL)).expect("original in R6 pack");
        let usual = pack.code(e);
        let bindings = &pack.map.bytes()[e.at..e.at + e.bindings];
        assert!(compatible(v, &usual, bindings), "source or bindings {:016x}", v.hash);
        assert!(!compatible(v, v.code, bindings));
        assert!(!compatible(v, &usual, b"wrong"));
        assert_ne!(&usual[4..20], &v.code[4..20]);
        assert!(!crate::render::parts::may_pair(Some(v.hash)));
        assert!(crate::render::renewed::r7_same_interface(&usual, v.code));
        let alt = pack.alternate(v.hash, Stage::Compute, &super::Code(super::Source::Renewed(v.code))).unwrap();
        assert_eq!(&*alt, &*usual);
        // Exercise the selected bytecode with the real pack and recipe, including in the
        // standalone D3D12 test where the process-global adapter may not be installed.
        if v.hash == SKIN.hash {
            assert_eq!(skin_program(true, &usual, bindings), Some(v.code));
            assert!(skin_program(false, &usual, bindings).is_none());
            let mut other = usual.to_vec();
            *other.last_mut().unwrap() ^= 1;
            assert!(skin_program(true, &other, bindings).is_none());
            let mut wrong = bindings.to_vec();
            wrong[0] ^= 1;
            assert!(skin_program(true, &usual, &wrong).is_none());
            assert!(skin_program(true, &usual[..12], bindings).is_none());
        }
        if v.hash == PAINT.hash {
            assert_eq!(paint_program(true, &usual, bindings), Some(v.code));
            assert!(paint_program(false, &usual, bindings).is_none());
            let mut other = usual.to_vec();
            *other.last_mut().unwrap() ^= 1;
            assert!(paint_program(true, &other, bindings).is_none());
            let mut wrong = bindings.to_vec();
            wrong[0] ^= 1;
            assert!(paint_program(true, &usual, &wrong).is_none());
            assert!(paint_program(true, &usual[..12], bindings).is_none());
        }
        let code = selected(v, lighting());
        assert!(crate::render::renewed::r7_same_interface(&usual, code));
        (v.hash, code)
    }).collect()
}

#[cfg(test)]
pub(in crate::render) fn paint_original(pack: &super::Pack) -> super::Code {
    pack.code(pack.entry((PAINT.hash, super::Stage::Compute, super::USUAL)).unwrap())
}

#[cfg(test)]
pub(in crate::render) fn skin_original(pack: &super::Pack) -> super::Code {
    pack.code(pack.entry((SKIN.hash, super::Stage::Compute, super::USUAL)).unwrap())
}
