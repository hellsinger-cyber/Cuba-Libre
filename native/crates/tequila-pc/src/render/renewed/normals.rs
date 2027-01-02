//! HF6. Based on Tequila #154 and the conservative VIPT policy in #160.
//! Match the entire DXIL of all six local readers before changing anything.
//! Always leave BLAS/TLAS and the disk pack alone. Only the side copy changes.
use super::{Stage, declared, part, traces};
use crate::render::{desc::Pipeline, pack::Pack, pipelines::Pipelines};
use std::time::{Duration, Instant};

pub(in crate::render) const WRITES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/hf6_writer.dxil"));

macro_rules! entry {
    ($id:literal,$name:literal) => {
        ($id, include_bytes!(concat!(env!("OUT_DIR"), "/", $name, "_original.dxil")),
         include_bytes!(concat!(env!("OUT_DIR"), "/", $name, "_hf6.dxil")))
    }
}

static READ: [(u64, &[u8], &[u8]); 6] = [
    entry!(0x08e50a381bf0a55d, "08e50a381bf0a55d"),
    entry!(0x0fa0a1fcb90a8d21, "0fa0a1fcb90a8d21"),
    entry!(0x381ef16494cc782d, "381ef16494cc782d"),
    entry!(0x41d9434155880e8a, "41d9434155880e8a"),
    entry!(0x6d7fe7745ab9c6d8, "6d7fe7745ab9c6d8"),
    entry!(0x8e5d070d8d4793ea, "8e5d070d8d4793ea"),
];

pub(in crate::render) fn reader(hash: u64) -> Option<&'static [u8]> {
    Some(READ[READ.binary_search_by_key(&hash, |r| r.0).ok()?].2)
}

fn compatible(old: &[u8], new: &[u8]) -> bool {
    let groups = |code: &[u8]| -> Option<[u8; 12]> { part(code, b"PSV0")?.get(40..52)?.try_into().ok() };
    traces(old) && traces(new) && declared(old).is_some() && declared(old) == declared(new)
        && groups(old).is_some() && groups(old) == groups(new)
        && part(old,b"SFI0") == part(new,b"SFI0")
}

pub(in crate::render) fn matching(pack: &Pack) -> bool {
    READ.iter().all(|&(hash,old,new)| {
        pack.program(hash, Stage::Compute).is_ok_and(|p| *p.code == *old && compatible(old,new))
    })
}

fn proof_off(value: Option<&str>) -> bool {
    matches!(value.unwrap_or_default().trim(), "" | "0")
}

pub(in crate::render) fn choose(pack: &Pack) -> bool {
    use crate::render::{card, light, vipt};
    ["CUBA_HF6_RT", "LARP_PC_RT_NORMALS"].iter().all(|key|
        !std::env::var(key).is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0"|"off"|"false")))
        && card::get().is_some_and(|c| c.vendor == 0x10de) && card::traces() && light::rays()
        && !vipt::hf6_requested()
        // The proof tool can execute form 82 alongside our usual programs.
        && proof_off(std::env::var("LARP_PC_RENDER_PROVE").ok().as_deref())
        && std::env::var_os("LARP_PC_RENDER_SWAP").is_none()
        && std::env::var_os("LARP_SHADER_REPLACE").is_none_or(|v| v == "1" || v.is_empty())
        && matching(pack)
}

// The regular pipeline machinery keys these by actual DXIL and the existing driver
// fingerprint. Do not mark the entire prepared inventory stale for six new PSOs.
pub(in crate::render) fn preflight(pipelines: &Pipelines) -> bool {
    let now = Instant::now();
    let pending = READ.map(|(hash,_,_)| pipelines.get(&Pipeline::compute(hash,0),false));
    let ok = pending.iter().all(|p| p.comes(Duration::from_secs(20).saturating_sub(now.elapsed())));
    tracing::info!(hf6_readers_ok=ok, hf6_readers_ms=now.elapsed().as_millis() as u64,
                   hf6_from_disk=pipelines.stats().from_disk, "HF6 reflection readers");
    ok
}

#[cfg(test)]
#[path="normals_tests.rs"]
mod tests;
