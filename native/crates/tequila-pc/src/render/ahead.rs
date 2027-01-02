//! Pipelines made before they are drawn with (`docs/PC_RENDER.md`, "Pipelines before play").
//!
//! The engine creates every pipeline it has while it starts, some 84,000, and draws with a few thousand of them. Which, it says when it
//! draws; then it is late, because a first compile takes a fifth of a second and more. So what is drawn with is written down
//! ([`Drawn`]), and the next start makes that at once, as much of it as may stay ([`super::pipelines::KEPT`]), what was drawn with last first.
//! The rest is a step of its own ([`super::prepare`]), as other games of the PC have it: everything is compiled once and kept on disk
//! ([`super::compiled`]), and from there a pipeline takes some thousandths of a second.
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::hash::Hasher;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Mutex, PoisonError};
use std::thread::JoinHandle;

use super::compiled::{NAMELESS, Name, name};
use super::created;
use super::desc::Pipeline;
use super::fast::Sum;
use super::pipelines::key;

const FILE: &str = "drawn.bin";
/// In front of the file. Behind it each pipeline: the length of the engine's description (u32), whether it was drawn with the quad mask
/// (u32), a sum of the description (u64), and the description ([`created`]). Between them, in the same form, lists of what was drawn with in the
/// minutes before ([`USED`]).
const TAG: &[u8; 8] = b"HPCDRAW1";
const BEFORE: usize = 16;
/// Where others say whether with the quad mask: this is a list of names, behind [`NAMES`].
const USED: u32 = 2;
/// (No description begins like this: a version of this program that knows no such lists passes over them.)
const NAMES: [u8; 16] = [0xff; 16];
/// With more than this of lists in it the file is written anew at a start: in the order they say, without them.
const LISTS: usize = 256 << 10;

/// What was drawn with on Tequila's own long drives through the map, by the classic version and this one: names ([`name_of`]) and nothing else, sixteen
/// bytes each, what was drawn with in the most runs in front. Whoever goes somewhere new, and fast, would wait for the disk at every other street
/// without it. (Written by the test `what_was_drawn_with_is_written_down_for_others`. The idea is LarpSandwich Native's `often.bin`, by MochaMishu,
/// GPL-3.0-or-later; the names are our own.)
pub(super) const OFTEN: &[u8] = include_bytes!("../often.bin");

/// The pipelines of `all` that `names` has, in its order, without those in `drawn`.
pub(super) fn often<'a>(names: &[u8], all: impl IntoIterator<Item = &'a Pipeline>, drawn: &[Wanted]) -> Vec<Wanted> {
    let mut place: HashMap<Name, usize> = names.as_chunks::<16>().0.iter().enumerate().map(|(i, n)| (Name::from_le_bytes(*n), i)).collect();
    drawn.iter().for_each(|(of, quad)| _ = place.remove(&name_of(of, *quad)));
    let mut found = Vec::with_capacity(place.len());
    for of in all {
        for quad in [false, true] {
            // (A compute program has one form.)
            if (!quad || of.compute.is_none())
                && let Some(i) = place.remove(&name_of(of, quad))
            {
                found.push((i, (of.clone(), quad)));
            }
        }
    }
    found.sort_unstable_by_key(|(i, _)| *i);
    found.into_iter().map(|(_, of)| of).collect()
}

/// A pipeline, and whether in the form that leaves out pixels of each four.
pub(crate) type Wanted = (Pipeline, bool);

// Private R3: programs with repeated or long disk-load stalls in the six R2 logs,
// plus the last Ultra Quality session, longest cumulative waits first. Only move
// existing entries inside the original preload window. No cache key changes.
pub(super) fn prioritize(before: &mut [Wanted], room: usize, order: &str) -> usize {
    let count = room.min(before.len());
    let mut rank = HashMap::new();
    for (i, line) in order.lines().enumerate() {
        let mut words = line.split_whitespace();
        let (Some(kind), Some(program), Some(pixel)) = (words.next(), words.next(), words.next()) else { continue };
        let number = |word| u64::from_str_radix(word, 16).ok();
        let Some(program) = number(program) else { continue };
        let pixel = if pixel == "-" { None } else if let Some(p) = number(pixel) { Some(p) } else { continue };
        rank.entry((kind, program, pixel)).or_insert(i);
    }
    let mut promoted = 0;
    let limit = (count / 4).min(160);
    let mut matches: Vec<_> = before[..count].iter().enumerate().filter_map(|(i, (p, _))| {
        let (kind, program) = if let Some(c) = p.compute { ("compute", c) } else if let Some(m) = p.mesh { ("mesh", m) } else { ("vertex", p.vertex?) };
        rank.get(&(kind, program, p.pixel)).map(|&r| (r, i))
    }).collect();
    matches.sort_unstable();
    // Insert at most one variant from each shader pair before admitting more.
    let mut selected = vec![usize::MAX; count];
    let mut seen = std::collections::HashSet::new();
    for &(r, i) in &matches {
        if promoted >= limit { break }
        if seen.insert(r) {
            selected[i] = promoted;
            promoted += 1;
        }
    }
    for &(_, i) in &matches {
        if promoted >= limit { break }
        if selected[i] == usize::MAX {
            selected[i] = promoted;
            promoted += 1;
        }
    }
    // Move the chosen entries to the front, retaining the relative order of the rest.
    if promoted != 0 {
        let mut indices: Vec<_> = (0..count).collect();
        indices.sort_unstable_by_key(|&i| (selected[i], i));
        let ordered: Vec<_> = indices.iter().map(|&i| before[i].clone()).collect();
        before[..count].clone_from_slice(&ordered);
    }
    promoted
}

// R11: four full pipeline descriptions from the R10 1440p stall (107–143 ms
// each). A mesh/pixel pair is not sufficient: two have three render variants.
// The first stage id only avoids serializing the rest of the catalog on startup.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum WarmSet { R11, R12, R13, R14, R16, R18, R19, R21, Cuba11, Cuba16, Cuba18, Cuba20, Cuba21, Cuba24, Cuba25, Cuba29, Cuba34 }

impl WarmSet {
    pub(super) fn targets(self) -> &'static [(u64, Name)] {
        match self {
            Self::R11 => &SLOW[..4],
            Self::R12 => &SLOW[..20],
            Self::R13 => &SLOW[..38],
            Self::R14 => &SLOW[..42],
            Self::R16 => &SLOW[..45],
            Self::R18 => &SLOW[..71],
            Self::R19 => &SLOW[..82],
            Self::R21 => &SLOW[..87],
            Self::Cuba11 => &SLOW[..88],
            Self::Cuba16 => &SLOW[..92],
            Self::Cuba18 => &SLOW[..96],
            Self::Cuba20 => &SLOW[..102],
            Self::Cuba21 => &SLOW[..105],
            Self::Cuba24 => &SLOW[..121],
            Self::Cuba25 => &SLOW[..137],
            Self::Cuba29 => &SLOW[..139],
            Self::Cuba34 => &SLOW,
        }
    }

    // Only allow new draws into slots after all previous priorities fit.
    // A hit in local history must not pre-empt one found later in the catalog.
    fn within(self, room: usize) -> &'static [(u64, Name)] {
        match self {
            Self::Cuba11 | Self::Cuba16 | Self::Cuba18 | Self::Cuba20 | Self::Cuba21 | Self::Cuba24 | Self::Cuba25 | Self::Cuba29 | Self::Cuba34 if room < Self::Cuba11.targets().len() => Self::R21.targets(),
            Self::Cuba16 | Self::Cuba18 | Self::Cuba20 | Self::Cuba21 | Self::Cuba24 | Self::Cuba25 | Self::Cuba29 | Self::Cuba34 => &SLOW[..room.min(self.targets().len())],
            _ => self.targets(),
        }
    }
}

const QUAD_DRAW: (u64, Name) = (0x9f8bed86647076d8, 0x710cf35003464fae3c10864b715ac653);
const SLOW: [(u64, Name); 145] = [
    (0x177fdca597643074, 0xf4d8d837caacd5075a46e418e552e8bd),
    (0xc31b9984b7fa1ab1, 0xb72c12bba2c4e0a5fd4357c66debff09),
    (0x8ad7dd4e65fd5d29, 0xb96b8929c9778be9c574da9aeddc7aec),
    (0x64760ab880e8601e, 0x5bed29d4cf945866675a8ca59813e962),
    // R12: the 13 distinct mesh/pixel pairs with on-demand disk waits in
    // the four R11 sessions. Two are ambiguous: retain all three observed
    // b0ef variants and both 686a variants, never the entire mesh family.
    (0x9dc075b49f6799ac, 0x9208c3e8d00c02589098a4d32f1192f4),
    (0x0ffa8e39edd8d8aa, 0x476d954966cd87afaf90bb7d460fff00),
    (0x9dc075b49f6799ac, 0x4d6a7ef65ec8487146504d09892abad5),
    (0xca2eb17ebc82d5bf, 0xbd3b47ff784a761845e2e19c99180f27),
    (0x40bb369a4f0379c2, 0x2400e6d0d979bb871ca16d788cea3d41),
    (0x686a49d9b277a91e, 0x2be635af722a7c4802a19aa8d4e44a28),
    (0x686a49d9b277a91e, 0xdf421e44394b735ff79a2908e45194ea),
    (0x882382f3a14c64b0, 0xe11c32b4849f6fe2c6b574adf8572247),
    (0xb0ef205a4afc4ca7, 0x1507b17f1a3618672e8b9c06f6b8780a),
    (0xb0ef205a4afc4ca7, 0x39e8f775b2dbb8b7a53f61f4f0a3541a),
    (0xb0ef205a4afc4ca7, 0xb2d87e5252271948fc2cdaeb8511738a),
    (0x6632f5c85751b46c, 0xc4079d2b1c4c6523f18de86e43554713),
    (0x963e89070f3cfff7, 0xcaa92d806ff7e2c3606b78a59f3ec147),
    (0x414e9e5841e21391, 0x032cf17faf8c40b807166a61e5f90964),
    (0xd9a69ea90665280a, 0xbb1727094479931cb565baf102477faa),
    (0x0ab6a0fa6e976109, 0x24bc30b4cc4b18541cfa5d6252ee20fa),
    // R13: exact non-quad PSOs logged by R12 during the two December 28
    // sessions at 15:17 and 15:25, ordered by wait. 17 mesh/pixel variants
    // and a compute PSO. name_of includes the stage, pixel, mask and state.
    (0x5463eaaf1ad67353, 0xa9a71588defcb504a570956a81d110dd),
    (0x61ad81b7121d2e28, 0x3b42bfc92a21c7ee1e9fbd4e3a5e58ce),
    (0x4acfb1d6b5c032ca, 0x43767973544ae220d7f2748e86f9aa7d),
    (0x123d7d62726146e3, 0xbe754aef8768a1013381f14d2e11bf6a),
    (0xab6c8f9d071095c3, 0xac663911046dc9899884fecbed3717f0),
    (0x182ea4f36c906687, 0x1ef70221a2e530f4a4ec91186d83873f),
    (0xc59d3083de4c415f, 0x8010d532d6a023e355e171efed56f881),
    (0xc59d3083de4c415f, 0x888c56f7f88cd615aef122168eceb0ae),
    (0x7b0d6b8079295976, 0x3ac36c7e613f1b365e2985ab95007e3e),
    (0x2de0d937394c98ba, 0xe358f7f2c867962d719fed852cd28b1b),
    (0xf074ee4455275bcf, 0x2ffc95968b873a9253a8d7ef3e641a01),
    (0xf074ee4455275bcf, 0xf473ab810d98b3ad94ccdaa78abfd54f),
    (0xa791db105f8fbb5c, 0x41f966491206672d16f057540ccba713),
    (0xc5ea1d6cb5e9d220, 0x9d9594f88ddabd3cdd1bde84340e8615),
    (0x72ee1d119f68bb42, 0x95f7b7d51122ed846759de4fb94c6442),
    (0x82d469a7fec64cb4, 0x843dc02a31a7f78085dd7e2e39303a64),
    (0x808beb3080f222ac, 0x0900f3bc87100d5b220dcaaad8f2cd08),
    (0xc3c4bb23a4ccb77d, 0x88cc53dedcd392944309b143a6159785),
    // Two 1440p stalls in R13 followed by the two from the 1080p session.
    (0x05eeac5355541c4f, 0xe3ccd2c2c82420601529d6a498ab1143),
    (0x015c49856080e544, 0xec1b6ff286b225af7704a21643819d27),
    (0x73ee597b654e4ca1, 0xad8b51be6dacc93bc43c643f66ba7fd1),
    (0x9f3367c6c6788a91, 0xc91e07294ab41128c3d7aab3cd9e0990),
    // R15 used the R14 set. The two R15 runs logged these exact non-quad
    // draw names at 212, 122 and 55 ms. cached_for_start resolves disk names.
    (0x81a7590d5c2d6820, 0xdada33eb728b47813a58cac1b249132c),
    (0xb09233175cb86373, 0x45ad698001a4fefc19486c14a8066c29),
    (0x5d66b6a9b438796f, 0x3ce9112d1007e2821a7303cfafafd062),
    // R17: 25 slow first uses and one newly archived mission state.
    // Ranked by draw wait, not by compile time. These are draw keys.
    (0x7773c7dfe3ec8a55, 0xa6b48c2c5795de8783962fd6d0b8faed),
    (0x31758b99f0294ea5, 0xa9284bcfb0f621192d0daef9ebdf9b42),
    (0xeb3bbe124091bbae, 0x1a6a0755e2a04fec94e37e6bcf76b261),
    (0x77d5cd749686479e, 0x51b2964e93bc2080a025689e513e1a7e),
    (0x851babd34fb468b8, 0x205b0664aacf31587191d37f04936363),
    (0xf158fe37768c5608, 0x401a2374b131b1c57fda4ffcbc5c1c2c),
    (0xf158fe37768c5608, 0x00e719df6aafaa324992ec5f99cff5b4),
    (0xf30b874d2fdd6a2b, 0x7b7e7741be61bddc3a40ff90abd06ca8),
    (0x340e17ecd067b573, 0x77d4d5c0f99901e90c9394bf539a1fe5),
    (0x13e3486c5f3a7392, 0x7fbd376d4c50139ececa3c47042872f6),
    (0xb48582bd429f35fb, 0x9e2999834f823f44b2a0d1b14d2b13cc),
    (0x45eba1e7793c8799, 0xf6034e99e21c18f765d6abf60747ae4e),
    (0x653a9aa80e604e1a, 0xf56cbd1e094611976cd84c318a0ac12c),
    (0x96744a8cd6c0588f, 0x2e8d9fca601d8c816d5014cb27170e45),
    (0xe9a8b7e15a58cb3f, 0xcf5c75974b6dedd6f60056767f923af2),
    (0x1f9fd89dc98a4e2e, 0x21dedb3207d6c063c8779084abdb2110),
    (0x41a5fa3314b7d295, 0xc4b5617c09583ddf4d5de6cbda2c7194),
    (0xf5150896c9efb191, 0x2708234adf4bbd51b38df80e575fa676),
    (0x81df72880e5d8f0c, 0x17fff7b46443bd6c6622a9b17501e870),
    (0xf254e99b0880f9ef, 0x830328fe803aad31a0c9b98dc00def90),
    (0x51b8ca35609aece3, 0x90b06ab21c11bd0ff3f9ee1a18e508c7),
    (0x58c7ba8930eac2df, 0xb2b667f2d7453143cdca428f8135fb7f),
    (0xafc28c7348fa475f, 0x5d1e093457dee9d4d12b260bb1c59c46),
    (0xdbed09233fa903a7, 0x054f7263953de72da5656ceb505ec94d),
    (0x83e17015d496a2ca, 0x01389e256f7502f91d8662e5671f10cd),
    (0x7a4d652e1b535e48, 0x7cc6931a462a71462b3bd99b0cd961f0),
    // R18 XeSS and DLSS: exact non-quad draw keys, descending by wait.
    // The two 0x1205... variants have identical shaders but different state.
    (0x2f1ee626aa9309a9, 0xc3a2918b4afbab3369adebe11a2577e3),
    (0x0df5e7acf5505efa, 0x621fa8f2c8b651f4822be48de9264e19),
    (0x891bd7a5134bf22d, 0x4e22ddc22dc26a900a9b791105b16d5d),
    (0xc07dcd41f81f36ed, 0x8b75906a47957a90026d58467ee3e9e7),
    (0x1205b8f2c7f6b1ad, 0xdfb057a152dbddae8be7aab24ad5ee95),
    (0xfc2e14d6971785dd, 0x84b8d250b9c03cdd05d6ca4ec4bf04cd),
    (0xc3ba22ec6fc5dd4a, 0xffd05ce56bfd376627c48e15c1ecc70f),
    (0x1205b8f2c7f6b1ad, 0xac1278c784be074ea5caa0d944b27e44),
    (0xe831c973bd335f0d, 0x51f29729968ab07811e4bae8c1064748),
    (0xa108118d1cfe4b92, 0x97c42de12f9e434cdb5e3b8b37159a4b),
    (0x9b89a04aa5437ac8, 0x9c51228647c59bb3bfab0bea0d0a1645),
    // R20: 1080p first, then the four overlapping 1440p waits. Full draw
    // keys from independent sessions, not the driver's DXIL-specific IDs.
    (0x6be399a9e17284b7, 0x47c077b687a951d6efa31c5317aa76de),
    (0x5b84182df3609aab, 0x09df6c7c1ddec7777bb5869ab7a443fd),
    (0x1757c156c2cde7b0, 0x80cd16fe20bf14437ffe9d234f5ea535),
    (0x28cf5f56f5bec282, 0x994b95f74f8ba30950d93fb4a3798f55),
    (0xa415ffdff0515755, 0x8a05652d6110f4f8e15b05bbb83bd36c),
    // Cuba Libre 1.1: R21 frame 11326, 126 ms for this cached draw at
    // 1440p Ultra Quality. Pixel fa73ce5d24d92fbe is part of the full key.
    (0xe438d56caeed2092, 0xd4ac0e33bd944acf5f58f1a6a864b885),
    // v1.5.0, 1440p Ultra Quality: draws waited 751, 64, 21 and 20 ms
    // for cached programs. The log shows Made::name (full non-quad draw
    // key). The driver-specific disk names are resolved at startup.
    (0xbc9c0ca1767c0b70, 0xcc0223b20691ed8af21cf1a75b4f7432),
    (0x51536875960f1836, 0x1ebc9b15b828a84d3373a9dfcc7bc4d8),
    (0x7e1f8fc4a83650d0, 0xfd9978dce05c3d17c1ed90f923b2a49f),
    (0x5a628084114db2b9, 0xd416f262939a382d740e859cc1c7baea),
    // v1.7.0 at 1440p Ultra Quality, XeSS 2x: 823, 122, 223 and 226 ms.
    // The last two draws share shader hashes but use distinct mask states.
    (0xaa91ccd89e3b9c5d, 0xc3084164e552a3026355e69997b61b91),
    (0x6b9753cb8ebb9962, 0x677f19a30018e856d9dd1a77d0a17ba7),
    (0x9f8bed86647076d8, 0x0e9347800b294ed5d030b90303937c4c),
    QUAD_DRAW,
    // v1.9.0 mission and highway: 202, 201, 136, 127, 121 and 26 ms
    // waiting on cached draws. Exact non-quad names, including both
    // pixel programs of the ba02 mesh. Do not grow the startup quota.
    (0x78683826ba8dd8a6, 0x7f04460db9fb2d9569e8c23065057bcc),
    (0x50b9f962f6621bf3, 0x22b7df55fe9e159fbdf98e3ea579d040),
    (0xba02be123eaf8227, 0xdefafaad398a3ec7b42e9d4b81f06929),
    (0xba02be123eaf8227, 0xe8b5cd9ae21bd301bad8a119621d0875),
    (0x4c1bea621471c197, 0xa05eaa728d72afcb07e940633c918fa4),
    (0x7f5b9f2086a43c01, 0x278ec964c2a54958fb6b86deb0179077),
    // v2.0.0 disk-backed draw waits: 284 ms (UQ), 105 ms (DLAA)
    // and 21 ms (compute before the UQ draw). Match complete state only.
    (0x4e373e758440fce9, 0xc7fb02fa53b36e78fec363c58c410e40),
    (0x7922388936c7b2ea, 0xe1aa48ebe8363849c058c90912142884),
    (0x1bc30d0ea2567f45, 0xf78f8947f8dcca5d982ef03fcdef615f),
    // Five closed v2.3.0 runs, 2026-12-30. Non-quad draws from disk with at
    // least one 50 ms wait or waits in two sessions, by cumulative wait.
    // These are full description IDs from Made::name. The current driver's
    // disk entry is checked separately, and the 105 earlier slots stay first.
    (0xd906fbf2d79fece1, 0x321b75b2b0c5451b24f5b0b7130fc58b), // 676 ms
    (0x5e4a9b8c0a9b71dc, 0x669358c1cd669f278927b9c1798317c8), // 284 ms
    (0xb18f10f77336998a, 0x9bebea435d4b30e53defc6d9c9af9975), // 197 ms
    (0x35369ad3cd6163a8, 0x7150911d532b4d9431bbdb0c3efe9197), // 191 ms
    (0xd85311ca715805af, 0x9db1f0a1d49739383282e70d3203ffb8), // 176 ms
    (0xc95a80610f5877ea, 0x8e769e2c8878b95cfb7cd70a11376bd8), // 153 ms
    (0xa1d207b26438edea, 0xc2b970975e1b9eec5c936fe8e9365a44), // 139 ms
    (0xf0805fca83b68676, 0x5bf50b0fc1df22ce3104fdeb640c159c), // 139 ms
    (0x43f79341295e5779, 0x3a66765495d17a1890ce2f95ce7f752b), // 137 ms
    (0x2e2ecf8215544e57, 0xdc66d5dc8cccf3de79a99c4f1f0156e1), // 132 ms
    (0x29545c7adbb4e5d4, 0x66dd3af0a27f8bbea8c98b8cba1227b9), // 110 ms
    (0xc45b2e277facbfd3, 0x5630dde72da010de163699fc8ea46fbc), // 72 ms
    (0xa54e922bd99a73a8, 0xb248f00ff37851053c935eeb291905a9), // 68 ms
    (0x2dfe4f1cfbf9f6d0, 0x60b134356555a35c4014b1cb683c7ff4), // 59 ms
    (0x4d2d9f121053ada8, 0x1537dd20a7536cb54ad9d1ff9112577d), // 55 ms
    (0x093c64546c55554e, 0x9c5ce85145ec221591328459ed080951), // 24 + 22 ms
    // v2.4.0, 2026-12-30. Full descriptions with >=100 ms on-demand disk
    // waits. Give the four clustered at 16:13:55–58 UTC first claim on new
    // slots, then the remaining Quality draws, then the second 1440p run.
    (0x1558046bfbcd1de7, 0x23059c8b4cfd7e614ac294d7dadcb06a), // 1344 ms
    (0x34defc7404df1a0c, 0xe62cec3d86660e6ce0f22e344617cecf), // 1238 ms
    (0xcac603776ac95242, 0xf1a3cd8251d4a51becaa5041e0905217), // 1124 ms
    (0x85013db0b09c878b, 0xa66c003d3b382d0a12b04cb698d6b9ef), // 975 ms
    (0x08af929a0b50ab01, 0xaf40949b514adc90ce2d0e5aee91f63c), // 1118 ms
    (0x58c98510770b776b, 0x6397772f6b632756fb232812481aadee), // 347 ms
    (0x6247aa7ae70687a2, 0xaed860e3719655b095def2f8fe6bc720), // 333 ms
    (0x8c9e590d8d514087, 0x586e7c8373e1b6f63e12d681e8c7bba8), // 264 ms
    (0xa0f24dd0b7ab07f8, 0x7401fc02d39b4cd887f1cc13142bc475), // 151 ms
    (0x7bb5849c919c5fdd, 0x12256c616704a2cb4971701f07a4d606), // 144 ms
    (0x147b45afb5e2679d, 0x6ce897815aa4cc188b9d03a849727177), // 133 ms
    (0xd46324475c33409b, 0x1ec7d91aa34f4fd3e6b525671a237cdc), // 133 ms
    (0x065d90d9a00fbc30, 0x54884a75cd157b7f769decbc40ccac5c), // 115 ms
    (0xabff69182f4d0889, 0x6cbb85f274a2fc2bdd8a9d2cee955ca5), // 100 ms
    (0x3e3a42eff1581db4, 0x0e69554b034ba2946dbd074a5e09697a), // 1035 ms
    (0x64f1900f6be183dd, 0x69cd4993dc082eb20b71bd23dfbadd5f), // 167 ms
    // v2.8.0, 2026-12-30. Two on-demand disk hits, exact non-quad states.
    (0xf851519164999225, 0xc78708549fdc1337d5f20bd2aa2546ba), // XeSS 2x, 1441 ms
    (0xb1a6d299fd26d0e6, 0x0f5610cc4c0d60e5ca84a50a19b8b78c), // DLSS 3x, 70 ms
    // v3.3.0, 2026-12-31. 1080p Ultra Quality on-demand disk hits >= 100 ms.
    // Prioritize the DLSS 3x run, then the same render size with XeSS 2x.
    (0x03a6902021445c34, 0xdb8feab400a11a2736368216e04c8edd), // DLSS 3x, 114 ms
    (0xd2d2ccc61da788e8, 0xb37bd4512982214e5dce82a1bcedc2eb), // DLSS 3x, 784 ms
    (0x32933dffdd6491af, 0xd1e46079d30298180a571bbd0e6c9437), // DLSS 3x, 248 ms
    (0x74c16f4cb570317f, 0xd822b4f411e169ba34e247e50d36d876), // XeSS 2x, 375 ms
    (0x790fa672b8b39657, 0x065e73987e0c1f22ddd560ddd5e790f3), // XeSS 2x, 441 ms
    (0x303fb5f0bcdd4ced, 0x7e9a8483f8b52c34c4bd1c6206d2b34e), // XeSS 2x, 1252 ms
];

pub(super) fn v34_selected(protected: &[Wanted]) -> usize {
    let extra = &WarmSet::Cuba34.targets()[WarmSet::Cuba29.targets().len()..];
    protected.iter().filter(|(p, q)| !*q && slow_slot(p, extra).is_some()).count()
}

pub(super) fn v29_selected(protected: &[Wanted]) -> usize {
    let extra = &WarmSet::Cuba29.targets()[WarmSet::Cuba25.targets().len()..];
    protected.iter().filter(|(p, q)| !*q && slow_slot(p, extra).is_some()).count()
}

pub(super) fn v24_selected(protected: &[Wanted]) -> usize {
    let extra = &WarmSet::Cuba24.targets()[WarmSet::Cuba21.targets().len()..];
    protected.iter().filter(|(p, q)| !*q && slow_slot(p, extra).is_some()).count()
}

pub(super) fn v25_selected(protected: &[Wanted]) -> usize {
    let extra = &WarmSet::Cuba25.targets()[WarmSet::Cuba24.targets().len()..];
    protected.iter().filter(|(p, q)| !*q && slow_slot(p, extra).is_some()).count()
}

fn slow_slot(p: &Pipeline, targets: &[(u64, Name)]) -> Option<usize> {
    let shader = p.mesh.or(p.compute)?;
    if !targets.iter().any(|&(h, _)| h == shader) { return None }
    let id = name_of(p, false);
    targets.iter().position(|&pair| pair == (shader, id))
}

// Only this mesh needs a masked lookup. Keep the complete draw name and
// the mask bit together when resolving both history and catalog entries.
fn quad_slot(p: &Pipeline, targets: &[(u64, Name)]) -> Option<usize> {
    if p.mesh != Some(QUAD_DRAW.0) { return None }
    let slot = targets.iter().position(|&pair| pair == QUAD_DRAW)?;
    (name_of(p, true) == QUAD_DRAW.1).then_some(slot)
}

/// Keep the same warmup quota and retain every unrelated description in order.
/// Only consult the catalog when a variant has aged out or has never been drawn.
/// The original disk and driver validity checks still run for each candidate.
pub(super) fn protect<'a>(
    before: &mut Vec<Wanted>, room: usize, catalog: impl IntoIterator<Item = &'a Pipeline>,
    set: WarmSet, mut cached: impl FnMut(&Pipeline, bool) -> bool,
) -> (usize, usize) {
    if room == 0 { return (0, 0) }
    let targets = set.within(room);
    let mut have = [false; SLOW.len()];
    let have = &mut have[..targets.len()];
    let mut selected = Vec::with_capacity(SLOW.len());
    for (i, (p, quad)) in before.iter().enumerate() {
        let slot = if *quad { quad_slot(p, targets) } else { slow_slot(p, targets) };
        if let Some(slot) = slot && !std::mem::replace(&mut have[slot], true) && cached(p, *quad) {
            selected.push((slot, i));
        }
    }
    let original = before.len();
    if have.contains(&false) && selected.len() < room {
        'catalog: for p in catalog {
            for (slot, quad) in [(slow_slot(p, targets), false), (quad_slot(p, targets), true)] {
                let Some(slot) = slot else { continue };
                if std::mem::replace(&mut have[slot], true) { continue }
                if cached(p, quad) {
                    selected.push((slot, before.len()));
                    before.push((p.clone(), quad));
                }
                if !have.contains(&false) || selected.len() == room { break 'catalog }
            }
        }
    }
    selected.sort_unstable();
    selected.truncate(room);
    // Each rotation shifts only those original indices that were earlier than
    // the selected one. Update the remaining positions in place.
    for front in 0..selected.len() {
        let at = selected[front].1;
        before[front..=at].rotate_right(1);
        for (_, i) in &mut selected[front + 1..] {
            if *i < at { *i += 1; }
        }
    }
    (selected.len(), before.len() - original)
}

// A full local history used to suppress every entry in OFTEN. Leave the
// last few slots undecided while the existing catalog lookup runs. Never
// change the total or replace compute states, quad states or popular locals.
pub(super) fn tail_size(local: usize, room: usize, memory: Option<[u64; 2]>) -> usize {
    if room >= 4096 && local >= room
        && memory.is_some_and(|[used, budget]| budget.saturating_sub(used) >= 768 << 20)
    { 32 } else { 0 }
}

/// The candidates come from often(), already ranked, unique and disjoint
/// from the entire local history. Only warm known good full-size variants.
/// The returned batch is temporary; the history handed to prepare is intact.
pub(super) fn frequent_tail(
    tail: &[Wanted], others: &[Wanted], set: WarmSet, mut cached: impl FnMut(&Pipeline) -> bool,
) -> (Vec<Wanted>, usize) {
    let mut batch = tail.to_vec();
    let mut candidates = others.iter().take(32).filter(|(p, q)| !*q && p.compute.is_none() && cached(p));
    let mut added = 0;
    for slot in batch.iter_mut().rev() {
        let (p, quad) = &*slot;
        if *quad || p.compute.is_some() || slow_slot(p, set.targets()).is_some() { continue }
        if OFTEN.as_chunks::<16>().0.contains(&name_of(p, false).to_le_bytes()) { continue }
        let Some(next) = candidates.next() else { break };
        *slot = next.clone();
        added += 1;
        if added == 8 { break }
    }
    (batch, added)
}

// v3.4 on-demand driver restores, 2026-12-31. The mesh is a cheap prefilter.
// The full draw ID includes the complete state and the quad mask. Several
// variants of the last mesh/pixel pair occur in the same local history.
const V35_WAITS: [(u64, bool, Name); 6] = [
    (0x7ab8fb691d6a231a, false, 0x32a0926ed7dbc98637da40c574d105f7), // 1440p Ultra Quality, 249 ms
    (0x05bd41d23d7920fc, false, 0xb42374bf9ddb492c58063482bdff3c90), // 1440p Ultra Quality, 98 ms
    (0x65e8ab099ad346d3, false, 0xdc4c7ce9a55293f88e132978eaa4cf56), // 1440p Ultra Quality, 82 ms
    (0x1e9242f0b74efe7d, false, 0x9025b942e6281b30baa6e0061013ebb4), // 1080p Native, 139 ms
    (0x1e9242f0b74efe7d, true, 0x1a2422df137c32c14ceda9d8655b3a07), // 1080p Native, 138 ms
    (0x89779a5d4ac26faa, false, 0xe67db1fd01c7f33f2b2c5eb161198819), // 1080p Native, 107 ms
];

/// Preserve the protected prefix and all local descriptions. Do not fetch
/// missing descriptions from another catalog or promote uncached variants.
pub(super) fn v35_promote(
    local: &mut [Wanted], mut cached: impl FnMut(&Pipeline, bool) -> bool,
) -> usize {
    let mut front = 0;
    for (mesh, quad, id) in V35_WAITS {
        if let Some(i) = local[front..].iter().position(|(p, q)| {
            *q == quad && p.mesh == Some(mesh) && name_of(p, quad) == id && cached(p, quad)
        }) {
            local[front..=front + i].rotate_right(1);
            front += 1;
        }
    }
    front
}

// v3.6, frame 18198: one 989 ms draw wait among four newly seen
// descriptions. Do not warm the other three just because they were new.
// The existing disk probe resolves the adapter-specific recipe independently
// of the draw ID. Never synthesize an entry or start a second restore.
pub(super) const V37_DRAW: Name = 0x28689539bf92b82128491fa6bb3c5bab;

/// Return the old one-based rank (zero if absent) and count admitted.
/// Only reorder history after the earlier version's protected prefix.
pub(super) fn v37_promote(
    local: &mut [Wanted], prefix: usize, room: usize, cached: impl FnOnce(&Pipeline, bool) -> bool,
) -> (usize, usize) {
    promote_draw(local, prefix, room, (0xf46f46aac4e16157, 0x407b96a376ce4acb, V37_DRAW), cached)
}

// v3.8, 1440p Quality: a first draw waited 749 ms for a valid disk restore.
// Drawn history now contains this state. Move it before optional tail work
// only after checking the actual adapter cache. No new descriptions or jobs.
pub(super) const V39_DRAW: Name = 0x609f6a68bd9050878212654b9117af4a;

pub(super) fn v39_promote(
    local: &mut [Wanted], prefix: usize, room: usize, cached: impl FnOnce(&Pipeline, bool) -> bool,
) -> (usize, usize) {
    promote_draw(local, prefix, room, (0xbbf4820279cfaf66, 0xff767686f866607a, V39_DRAW), cached)
}

fn promote_draw(
    local: &mut [Wanted], prefix: usize, room: usize, (mesh, pixel, draw): (u64, u64, Name),
    cached: impl FnOnce(&Pipeline, bool) -> bool,
) -> (usize, usize) {
    if prefix >= room.min(local.len()) { return (0, 0) }
    let Some(offset) = local[prefix..].iter().position(|(p, q)| {
        !*q && p.mesh == Some(mesh) && p.pixel == Some(pixel) && name_of(p, false) == draw
    }) else { return (0, 0) };
    let i = prefix + offset;
    if !cached(&local[i].0, local[i].1) { return (i + 1, 0) }
    local[prefix..=i].rotate_right(1);
    (i + 1, 1)
}

// v4.1 1440p: two real on-demand restores cost 24 and 21 ms. These
// are draw IDs. Check the adapter-specific disk recipe separately. A matching pair of shaders is only
// a prefilter. Do not warm a different variant, or expand the queue.
pub(super) const V42_DRAW: [Name; 2] = [
    0x94134891fe01d537a23c1e6947b204d7,
    0xd27e66497532b9dd32735c6b17a54076,
];

pub(super) fn v42_promote(
    local: &mut [Wanted], prefix: usize, room: usize,
    draws: [Name; 2], mut disk: impl FnMut(&Pipeline, bool) -> Option<Name>,
) -> ([usize; 2], usize) {
    let mut ranks = [0; 2];
    let mut count = 0;
    for (slot, (mesh, vertex, pixel, quad)) in [
        (Some(0x4426f8694d95ad43), None, 0x8ac6dfe16d3fc7cb, true),
        (None, Some(0xebe1bce99c0003b7), 0x6f3b5fdad5b2e13c, false),
    ].into_iter().enumerate() {
        let front = prefix + count;
        if front >= room.min(local.len()) { break }
        let Some(offset) = local[front..].iter().position(|(p, q)| {
            p.compute.is_none() && p.mesh == mesh && p.vertex == vertex && p.pixel == Some(pixel)
                && *q == quad && name_of(p, quad) == draws[slot] && disk(p, quad).is_some()
        }) else { continue };
        let i = front + offset;
        // An earlier rotation shifts the entries it overtakes one slot right.
        // Report the rank in the original history, even when both were selected.
        ranks[slot] = if slot == 1 && ranks[0] > i { i } else { i + 1 };
        local[front..=i].rotate_right(1);
        count += 1;
    }
    (ranks, count)
}

// The seven 4.2.1 on-demand restores above 150 ms, longest first. The log
// prints Made::name (draw state), not the blob key. A mesh/pixel pair is
// insufficient: the last two entries differ in the quad mask.
pub(super) const V43_WAITS: [(u64, u64, bool, Name); 7] = [
    (0xaad489ec3c15475a, 0x25fef3c933c4270d, false, 0xf468cc7149e30a590a060fc4082fc145), // 402 ms
    (0x4d1b3782375df5b7, 0x44d74bab89876122, false, 0x01b8ffa09c6d8ba6ef0a02d182748c01), // 393 ms
    (0xc5ecbaebf8b9b9cd, 0xfda00e3ae15deb2c, false, 0x7bf138d6b4e3c1e6b8d233bf142e56eb), // 370 ms
    (0xe623f331d6ed3c4e, 0xae44b70b22729343, false, 0x1658fa8e6a79756510ddd9a954172e6c), // 345 ms
    (0xc5525b4ece0c12ff, 0x1e723cc6dd913cc5, false, 0xa1a6923c78102e660ed5538982a9b79a), // 343 ms
    (0x6a5bd8f04f115293, 0x734238889bec8b4a, true,  0x8283a681bfa5b6a736a0c3f6425b226d), // 157 ms
    (0x6a5bd8f04f115293, 0x734238889bec8b4a, false, 0xb1dd61d7c41943df2c6eae70173b4a66), // 154 ms
];

// v4.3.0, 1440p Quality, XeSS 2x. The ten longest waits were new to local
// draw history. Recent-use ordering remembers these at first but later lists
// and the existing prewarm priorities can displace them. Keep these exact
// variants in front of optional restores while they have valid disk recipes.
// The first stage (mesh, or compute when pixel is None) is a cheap filter.
// The complete draw name includes the quad bit of the actual local entry.
pub(super) const V44_WAITS: [(u64, Option<u64>, Name); 15] = [
    (0x47ebb200c3968320, Some(0x267b5652a7f9d7c7), 0xeee2dd781e4dd92069b860e8b9a6d2d3), // 377 ms
    (0x430c02579005e7be, Some(0x38115362ff4d0755), 0x01e675c1a46e90f069f222d971d55826), // 376 ms
    (0x1e5d81bc6d22d9ac, Some(0x11b1da4ffbca172b), 0x3543c8ba949d4d87b9a571238fefeada), // 351 ms
    (0xa4a0259d6cec13a4, Some(0x4c9855b8c06923b6), 0x078036bcd660de1b55ec4371fdfd83f8), // 200 ms
    (0x9f93bc046cedba8f, Some(0x9aa43ee5f380725e), 0xcba4e92b9d476fd2082298a005dcfe22), // 167 ms
    (0x84878bb3774fc488, Some(0xdabc99309d9350db), 0xbc8aa8757e992ba918aa1911245e4cb5), // 146 ms
    (0x1921f28ef78e3a4b, Some(0xb96c5e91293dae68), 0xe6a661f3242bfbb43412da9994216528), // 140 ms
    (0x66a8e9be73e9b15a, Some(0x15af7ff048633380), 0x8fedc7f6799e46ee316daa7e3a09ac4e), // 117 ms
    (0xacb6c23d09b83ef4, Some(0xa9bab77a572cb777), 0xa4860f9f2c267c5a2e9bde5a268add65), // 113 ms
    (0xffdf2d21168ee7f3, Some(0x1073555ba1e6db56), 0x4f32e99d074eb6f67bb59144b3c72365), // 104 ms
    (0x5cd572aad08f2dcc, Some(0xddaef4c4152584ef), 0x3626d81bdc7682033e7bfff78ecae8ae), // 32 ms
    (0x9bae60eb37b623dd, Some(0xb4a9418db38ef5ee), 0xc35ce5cb926a76586558f1fdb7aadebe), // 24 ms
    (0x81fae919505cf70a, Some(0x07f1c16df26bed93), 0xe2592c659717bd732fbbc4ff997b2cac), // 24 ms
    (0xb0c25c474da417b3, Some(0x9a3acc60433be38a), 0xd8ce734360a3bf708656a0026b1e234b), // 22 ms
    (0x595f2141e585c320, None, 0xd6517726749f5105ee2f2b4e0b57b9ad), // 21 ms
];

// HF2 1440p Quality, 2027-01-01. These waited >30 ms on first use
// even though a disk blob existed. Four were absent from the previous
// play history. These are draw identities, never keys for driver blobs.
pub(super) const HF3_WAITS: [(u64, Option<u64>, Name); 10] = [
    (0x4f6cacd2d193c747, Some(0x08bfc47b68a5c08c), 0x6197cddc4f41bdbd617dc7d51ceffcef), // 1171 ms
    (0x4237c4c1d032ca4c, Some(0x3606017b8c0f75a3), 0x00c6f7984618fd34825d7ea809b8f937), // 932 ms
    (0x212223f6706294f8, Some(0x07d0c21b7a7b7664), 0x6fa8e56d46298e6122010598965de301), // 463 ms
    (0xc6323aa4dfcc36f9, Some(0x71ba7ab7daa6c600), 0x152c9b7c38699a9b317aeb84879b54c9), // 182 ms
    (0x41d9434155880e8a, None, 0x12d073eb479b1911b121267a039961a9), // 120 ms
    (0x9ac4b1d124bf5473, None, 0x311fe558da9caae0263149a4752d33fa), // 88 ms
    (0x26fbf87d883e1381, None, 0xb2fd13b210e7f7c93889ab9f0817176c), // 41 ms
    (0x4b4661fd9113cd4a, None, 0xe3decd876ffac927736d5605a7cbbeca), // 38 ms
    (0x50949ebfee9eb51d, None, 0x8a94393189c0bf5d262ad16ddc258543), // 32 ms
    (0x825e3b3e54c8d3b4, Some(0x21f3f82f40c85bad), 0x80b1c07d28b1312026e86233c3c23059), // 31 ms
];

// HF4, 1440p Quality, 2027-01-02. Eight first-use stalls over 200 ms
// with cached blobs, longest first. These identify draws only. The
// cache key is still resolved on this adapter, as for HF3.
pub(super) const HF5_WAITS: [(u64, Option<u64>, Name); 8] = [
    (0xf0d58446bc817a9a, Some(0x9d009d98243d9bd5), 0xf804b710079a10c2b14599b18949da57), // 1094 ms
    (0xe9aad61f6b2fcb27, Some(0x7a15bc6e825866bc), 0xeda35dc6150c431f74bc2cb4b331ffcd), // 949 ms
    (0x3241cc23ca44d462, Some(0x67cff17c59702338), 0x6f1a5a7374264b3e9f79a7994f195a17), // 933 ms
    (0x7cf4f214dbf89597, Some(0x6531f7f99607e38a), 0xeb9a57efd9772300db3834569e46ff71), // 439 ms
    (0x8e9ce9ec0fe97547, Some(0x52ca4fcd136d4cee), 0xdd6e34ab76ab950fb60495b65a7d5e80), // 332 ms
    (0xab4dd8b3107b8df6, Some(0x257fb752e6b64ce4), 0x918b58f7155a4fdb2ca4ca835b0e412d), // 299 ms
    (0xb4ad47dcee25a660, Some(0xfdaca2f53c7de45e), 0x30c19cdcf46c471461df9ff7a816f5ed), // 284 ms
    (0xf79395422a4e3048, Some(0x26f14710cde24831), 0x6a5d674bd848db48f5f70111605f3449), // 221 ms
];

// Reuse the existing catalog only for exact, non-quad states missing
// from local history. Resolve the real cache key on this adapter. No
// new preparation list, touches to Drawn, or additional worker budget.
pub(super) fn hf3_restore<'a, const N: usize>(
    local: &mut Vec<Wanted>, prefix: usize, room: usize,
    catalog: impl IntoIterator<Item = &'a Pipeline>, targets: &[(u64, Option<u64>, Name); N],
    mut disk: impl FnMut(&Pipeline, bool) -> Option<Name>,
) -> ([usize; N], usize, usize) {
    let mut ranks = [0; N];
    if prefix >= room || prefix > local.len() || N == 0 { return (ranks, 0, 0); }
    let slot = |p: &Pipeline| {
        if p.vertex.is_some() { return None }
        let stage = match (p.mesh, p.compute, p.pixel) {
            (Some(m), None, Some(_)) => m,
            (None, Some(c), None) => c,
            _ => return None,
        };
        targets.iter().position(|&(s, pixel, draw)| s == stage && pixel == p.pixel && name_of(p, false) == draw)
    };
    let mut existing = [None; N];
    for (i, (p, quad)) in local.iter().enumerate() {
        if !*quad && let Some(n) = slot(p) {
            existing[n].get_or_insert(i);
        }
    }
    let mut missing = existing.iter().filter(|v| v.is_none()).count();
    let mut fallback = [None; N];
    if missing != 0 {
        for p in catalog {
            if let Some(n) = slot(p) && existing[n].is_none() && fallback[n].is_none() {
                fallback[n] = Some(p);
                missing -= 1;
                if missing == 0 { break }
            }
        }
    }
    let original = local.len();
    let mut positions = [0; N];
    let mut count = 0;
    for n in 0..N {
        if count == room - prefix { break }
        let at = if let Some(i) = existing[n] {
            if i < prefix || disk(&local[i].0, false).is_none() { continue }
            ranks[n] = i + 1;
            i
        } else if let Some(p) = fallback[n] {
            if disk(p, false).is_none() { continue }
            local.push((p.clone(), false));
            local.len() - 1
        } else { continue };
        positions[count] = at;
        count += 1;
    }
    move_to_prefix(local, prefix, &mut positions[..count]);
    (ranks, count, local.len() - original)
}

pub(super) fn v44_promote<const N: usize>(
    local: &mut [Wanted], prefix: usize, room: usize, targets: &[(u64, Option<u64>, Name); N],
    disk: impl FnMut(&Pipeline, bool) -> Option<Name>,
) -> ([usize; N], usize) {
    promote_cached(local, prefix, room, targets, disk, |p, quad, &(stage, pixel, draw)| {
        let matches = match pixel {
            Some(ps) => p.mesh == Some(stage) && p.compute.is_none() && p.pixel == Some(ps),
            None => !quad && p.compute == Some(stage) && p.mesh.is_none() && p.pixel.is_none(),
        };
        matches && p.vertex.is_none() && name_of(p, quad) == draw
    })
}

/// Reorder existing local history only. Look up at most one disk recipe per
/// exact draw, using this adapter's pack and root signature. Never submit work
/// here. Ranks are one-based before promotion, zero for ineligible entries.
pub(super) fn v43_promote<const N: usize>(
    local: &mut [Wanted], prefix: usize, room: usize, targets: &[(u64, u64, bool, Name); N],
    disk: impl FnMut(&Pipeline, bool) -> Option<Name>,
) -> ([usize; N], usize) {
    promote_cached(local, prefix, room, targets, disk, |p, q, &(mesh, pixel, quad, draw)| {
        q == quad && p.mesh == Some(mesh) && p.pixel == Some(pixel) && p.compute.is_none()
            && p.vertex.is_none() && name_of(p, quad) == draw
    })
}

fn promote_cached<T, const N: usize>(
    local: &mut [Wanted], prefix: usize, room: usize, targets: &[T; N],
    mut disk: impl FnMut(&Pipeline, bool) -> Option<Name>,
    matches: impl Fn(&Pipeline, bool, &T) -> bool,
) -> ([usize; N], usize) {
    let mut ranks = [0; N];
    let capacity = room.min(local.len()).saturating_sub(prefix);
    if capacity == 0 { return (ranks, 0) }
    let mut positions = [0; N];
    let mut count = 0;
    for (slot, target) in targets.iter().enumerate() {
        let Some(offset) = local[prefix..].iter().position(|(p, q)| matches(p, *q, target)) else { continue };
        let at = prefix + offset;
        if positions[..count].contains(&at) || disk(&local[at].0, local[at].1).is_none() { continue }
        ranks[slot] = at + 1;
        positions[count] = at;
        count += 1;
        if count == capacity { break }
    }
    move_to_prefix(local, prefix, &mut positions[..count]);
    (ranks, count)
}

fn move_to_prefix(local: &mut [Wanted], prefix: usize, positions: &mut [usize]) {
    let count = positions.len();
    // Preserve all other descriptions in their previous order, including
    // displaced tail entries that the existing memory-limited plan may admit.
    for i in 0..count {
        let at = positions[i];
        local[prefix + i..=at].rotate_right(1);
        for next in &mut positions[i + 1..count] {
            if *next < at { *next += 1 }
        }
    }
}

/// The ordered local history is unique. The old frequent tail substituted up
/// to eight locals, so include those displaced entries before the overflow.
/// Never broaden the OFTEN list or change the history passed to preparation.
pub(super) fn v35_extension(
    local: &[Wanted], tail: &[Wanted], limit: usize, mut cached: impl FnMut(&Pipeline, bool) -> bool,
) -> (Vec<Wanted>, usize) {
    let (original, overflow) = local.split_at(tail.len());
    let used: HashSet<_> = tail.iter().map(|(p, q)| name_of(p, *q)).collect();
    let displaced = original.iter().filter(|(p, q)| !used.contains(&name_of(p, *q)));
    let mut missed = 0;
    let extra = displaced.chain(overflow).take(limit).filter(|(p, q)| {
        let hit = cached(p, *q);
        if !hit { missed += 1; }
        hit
    }).cloned().collect();
    (extra, missed)
}

#[cfg(test)]
pub(super) fn read_history(folder: &Path) -> Vec<Wanted> {
    let bytes = std::fs::read(folder.join(FILE)).unwrap();
    let said = Said::of(&bytes);
    assert_eq!(said.whole, bytes.len());
    said.by_use().iter().map(|&i| said.met[i].0.clone()).collect()
}

/// What a pipeline is called: by all its description says.
pub(super) fn name_of(of: &Pipeline, quad: bool) -> Name {
    name(NAMELESS, &key(of, quad))
}

fn sum(words: &[u8]) -> u64 {
    let mut s = Sum::default();
    s.write(words);
    s.finish()
}

/// What was ever drawn with, in a file.
pub(crate) struct Drawn {
    /// Only enqueue the first use of each description. Its bytes may differ from run to run.
    known: Mutex<HashSet<Name>>,
    /// The recorder never waits for disk. One small message per distinct pipeline, plus a list every two minutes.
    pending: Option<SyncSender<(Vec<u8>, u32)>>,
    writer: Option<JoinHandle<()>>,
}

/// What a file says: its pipelines as they were met, with the engine's words for each; how many of them stand before each list of names, and which
/// that names; and how much of the file is whole.
#[derive(Default)]
struct Said<'a> {
    met: Vec<(Wanted, &'a [u8])>,
    lists: Vec<(usize, Vec<usize>)>,
    names: HashMap<Name, usize>,
    whole: usize,
}

impl<'a> Said<'a> {
    fn of(have: &'a [u8]) -> Said<'a> {
        let mut said = Said::default();
        let Some(mut rest) = have.strip_prefix(TAG) else { return said };
        // (The last one may have been cut short: it is written again when it is drawn with.)
        while let Some((words, kind)) = one(rest) {
            rest = &rest[BEFORE + words.len()..];
            if let Some(names) = words.strip_prefix(&NAMES).filter(|_| kind == USED) {
                let known = |n: &[u8]| said.names.get(&Name::from_le_bytes(n.try_into().expect("sixteen bytes"))).copied();
                said.lists.push((said.met.len(), names.as_chunks::<16>().0.iter().filter_map(|n| known(n)).collect()));
            } else if let Ok(of) = created::pipeline(words) {
                let quad = kind != 0;
                said.names.entry(name_of(&of, quad)).or_insert_with(|| {
                    said.met.push(((of, quad), words));
                    said.met.len() - 1
                });
            }
        }
        said.whole = have.len() - rest.len();
        said
    }

    /// The numbers of the pipelines, first what the next run is likely to want: what was drawn with last, which the last list says, and what was met
    /// after it; then what the lists before that say, the later first; and the rest as it was met.
    fn by_use(&self) -> Vec<usize> {
        let all = self.met.len();
        let mut seen = vec![false; all];
        let after = self.lists.last().map_or(all, |l| l.0);
        let listed = self.lists.iter().rev().enumerate().flat_map(|(i, l)| l.1.iter().copied().chain(if i == 0 { after..all } else { 0..0 }));
        listed.chain(0..all).filter(|&i| !std::mem::replace(&mut seen[i], true)).collect()
    }
}

fn record(words: &[u8], kind: u32) -> Vec<u8> {
    let mut record = Vec::with_capacity(BEFORE + words.len());
    record.extend((words.len() as u32).to_le_bytes());
    record.extend(kind.to_le_bytes());
    record.extend(sum(words).to_le_bytes());
    record.extend(words);
    record
}

/// Puts another file in the place of one, or leaves that.
fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let beside = path.with_extension("new");
    let mut file = File::create(&beside)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&beside, path)
}

impl Drawn {
    /// The list of a folder, and what stands in it: first what this run is likely to draw with.
    pub(crate) fn open(folder: &Path) -> Result<(Drawn, Vec<Wanted>), String> {
        let path = folder.join(FILE);
        let of = |e: std::io::Error| format!("{}: {e}", path.display());
        std::fs::create_dir_all(folder).map_err(of)?;
        let mut file = OpenOptions::new().write(true).create(true).truncate(false).open(&path).map_err(of)?;
        let have = std::fs::read(&path).map_err(of)?;
        let said = Said::of(&have);
        let order = said.by_use();
        let mut whole = said.whole;
        if said.lists.iter().map(|l| 16 * l.1.len()).sum::<usize>() > LISTS {
            let mut anew = Vec::with_capacity(said.whole);
            anew.extend(TAG);
            for &i in &order {
                anew.extend(record(said.met[i].1, u32::from(said.met[i].0.1)));
            }
            tracing::info!(records = order.len(), bytes = anew.len(), "PC renderer: compacting the list of drawn pipelines");
            drop(file);
            match replace(&path, &anew) {
                Ok(()) => whole = anew.len(),
                Err(why) => tracing::warn!("PC renderer: {}: {why}; it stays as it is", path.display()),
            }
            file = OpenOptions::new().write(true).open(&path).map_err(of)?;
        }
        file.set_len(whole as u64).and_then(|()| file.seek(SeekFrom::End(0))).map_err(of)?;
        if whole == 0 {
            file.write_all(TAG).map_err(of)?;
        }
        let known = said.names.keys().copied().collect();
        let (pending, records) = sync_channel::<(Vec<u8>, u32)>(2048);
        let write = move || {
            for (words, kind) in records {
                if let Err(why) = file.write_all(&record(&words, kind)) {
                    // A partial record must remain the last one: the next open trims it.
                    tracing::warn!("PC renderer: cannot append to drawn.bin: {why}");
                    break;
                }
            }
        };
        let writer = std::thread::Builder::new().name("pipelines drawn".into()).spawn(write).map_err(of)?;
        let drawn = Drawn { known: Mutex::new(known), pending: Some(pending), writer: Some(writer) };
        Ok((drawn, order.iter().map(|&i| said.met[i].0.clone()).collect()))
    }

    /// Something is drawn with a pipeline. `words`: how the engine described it.
    pub(crate) fn note(&self, of: &Pipeline, quad: bool, words: &[u8]) {
        let name = name_of(of, quad);
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if known.insert(name) && !self.enqueue(words.to_vec(), u32::from(quad)) {
            // The history is optional. Retry this description on the next use,
            // without blocking the draw thread on a full disk queue.
            known.remove(&name);
        }
    }

    /// These were drawn with in the last minutes, the latest first: the next start makes them before others.
    pub(crate) fn lately(&self, names: &[Name]) {
        if !names.is_empty() {
            let words: Vec<u8> = NAMES.into_iter().chain(names.iter().flat_map(|n| n.to_le_bytes())).collect();
            // Preserve ordering with note: a list must follow the records to which it refers.
            let _known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
            self.enqueue(words, USED);
        }
    }

    fn enqueue(&self, words: Vec<u8>, kind: u32) -> bool {
        self.pending.as_ref().is_some_and(|q| q.try_send((words, kind)).is_ok())
    }

    pub(crate) fn len(&self) -> usize {
        self.known.lock().unwrap_or_else(PoisonError::into_inner).len()
    }
}

impl Drop for Drawn {
    fn drop(&mut self) {
        drop(self.pending.take());
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

/// The description or list the bytes begin with, if it is whole, and what stands beside its length.
fn one(rest: &[u8]) -> Option<(&[u8], u32)> {
    let word = |at: usize| Some(u32::from_le_bytes(rest.get(at..at + 4)?.try_into().ok()?));
    let words = rest.get(BEFORE..BEFORE.checked_add(word(0)? as usize)?)?;
    let want = u64::from_le_bytes(rest[8..BEFORE].try_into().ok()?);
    (sum(words) == want).then_some((words, word(4)?))
}

/// What a pipeline's draws are like: a mesh program or not, a pixel program or not, and the formats they draw into. What fades in and out
/// (the engine does that by the quad mask) goes by this: the world's own passes, not shadows, light or the screen's.
fn kind(p: &Pipeline) -> Option<(bool, bool, Vec<i32>, i32)> {
    let g = p.graphics.as_ref()?;
    let targets = g.targets.RTFormats.iter().take(g.targets.NumRenderTargets as usize).map(|f| f.0).collect();
    Some((p.mesh.is_some(), p.pixel.is_some(), targets, g.depth_format.0))
}

/// The targets of the world's own passes over the depth of format [`WORLD_DEPTH`]: only into these did the engine ever draw with the quad mask (12-23:
/// 191 pipelines). So these fade also where nothing was drawn yet: a first start has no list to learn it from, and would leave them all to play.
const WORLD: [&[i32]; 3] = [&[29, 28, 28, 28, 34, 28], &[29, 28, 28, 28, 28, 28], &[29, 28, 34]];
const WORLD_DEPTH: i32 = 20;

/// Whether what a pipeline draws can fade in and out ([`WORLD`]).
pub(super) fn may_fade(p: &Pipeline) -> bool {
    kind(p).is_some_and(|k| of_the_world(&k))
}

fn of_the_world((_, pixel, targets, depth): &(bool, bool, Vec<i32>, i32)) -> bool {
    *pixel && *depth == WORLD_DEPTH && WORLD.contains(&&**targets)
}

/// The pipelines of `all` and `drawn`, those that the game will most likely want first, each with a number for that: what was drawn with (0), what is
/// made of programs something was drawn with, what has one of them, the rest; then, with the quad mask, all of a kind that something was drawn with so,
/// and of the world's ([`WORLD`]).
pub(super) fn in_order(all: Vec<Pipeline>, drawn: Vec<Wanted>) -> Vec<(u8, Wanted)> {
    let programs = |p: &Pipeline| [p.compute, p.mesh, p.vertex, p.pixel].into_iter().flatten().collect::<Vec<u64>>();
    let seen: HashSet<u64> = drawn.iter().flat_map(|(p, _)| programs(p)).collect();
    let mut known: HashSet<Name> = drawn.iter().map(|(p, quad)| name_of(p, *quad)).collect();
    let mut rest: Vec<(u8, Pipeline)> = all
        .into_iter()
        .filter(|p| known.insert(name_of(p, false)))
        .map(|p| {
            let of = programs(&p);
            let among = of.iter().filter(|h| seen.contains(h)).count();
            (if among == of.len() { 1 } else if among > 0 { 2 } else { 3 }, p)
        })
        .collect();
    rest.sort_by_key(|r| r.0);
    let fading: HashSet<_> = drawn.iter().filter(|(_, quad)| *quad).filter_map(|(p, _)| kind(p)).collect();
    let whole = drawn.iter().filter(|(_, quad)| !quad).map(|(p, _)| p).chain(rest.iter().map(|(_, p)| p));
    let fades = whole.filter(|p| kind(p).is_some_and(|k| of_the_world(&k) || fading.contains(&k)) && known.insert(name_of(p, true)));
    let masked: Vec<_> = fades.map(|p| (4, (p.clone(), true))).collect();
    drawn.into_iter().map(|of| (0, of)).chain(rest.into_iter().map(|(when, p)| (when, (p, false)))).chain(masked).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::compiled::tests::folder;
    use crate::render::pipelines::{KEPT, Pipelines, STAYS};
    use std::time::{Duration, Instant};

    /// A compute pipeline's description, as the engine's are written down; and one of a vertex and a pixel program.
    fn compute(hash: u64) -> Vec<u8> {
        let mut words = vec![1, 5];
        words.extend(hash.to_le_bytes());
        words.push(0);
        words
    }
    fn pair(vertex: u64, pixel: u64) -> Vec<u8> {
        let mut words = vec![2, 0];
        words.extend(vertex.to_le_bytes());
        words.push(1);
        words.extend(pixel.to_le_bytes());
        words.push(1);
        words
    }
    fn of(words: &[u8]) -> Pipeline {
        created::pipeline(words).expect("a description")
    }
    #[test]
    fn private_priorities_keep_all_variants_and_the_original_preload_window() {
        let mut list: Vec<_> = (1..=12).map(|h| (Pipeline::compute(h, 0), false)).collect();
        list[6] = (Pipeline::compute(3, 1), false);
        let order = "compute b -\ncompute 3 -\ncompute 5 -\nmesh 1 -";
        assert_eq!(prioritize(&mut list, 8, order), 2);
        let ids: Vec<_> = list.iter().map(|(p, _)| p.compute.unwrap()).collect();
        assert_eq!(ids, [3, 5, 1, 2, 4, 6, 3, 8, 9, 10, 11, 12]);
        assert_eq!(list[6].0.form, 1);
    }

    #[test]
    fn r14_warm_list_extends_without_duplicates() {
        let v = WarmSet::R14.targets();
        assert_eq!(&v[..38], WarmSet::R13.targets());
        assert_eq!(v.iter().map(|&(_, id)| id).collect::<HashSet<_>>().len(), 42);
    }

    #[test]
    fn r21_targets_keep_the_first_82_and_prefer_the_1080p_stall() {
        let earlier = WarmSet::R19.targets();
        let all = WarmSet::R21.targets();
        assert_eq!(&all[..82], earlier);
        assert_eq!(all.len(), 87);
        assert_eq!(all.iter().map(|&(_, id)| id).collect::<HashSet<_>>().len(), all.len());
        assert_eq!(all[82].1, 0x47c077b687a951d6efa31c5317aa76de);
        assert_eq!(all[86].1, 0x8a05652d6110f4f8e15b05bbb83bd36c);
    }

    #[test]
    fn v11_keeps_all_r21_priorities_and_appends_one_full_draw() {
        let old = WarmSet::R21.targets();
        let all = WarmSet::Cuba11.targets();
        assert_eq!(&all[..87], old);
        assert_eq!(all.len(), 88);
        assert_eq!(all[87], (0xe438d56caeed2092, 0xd4ac0e33bd944acf5f58f1a6a864b885));
        assert_eq!(all.iter().map(|&(_, id)| id).collect::<HashSet<_>>().len(), all.len());
    }

    #[test]
    fn v37_partial_or_masked_identity_never_probes_disk() {
        let mut p = of(&pair(1, 2));
        p.vertex = None;
        p.mesh = Some(0xf46f46aac4e16157);
        p.pixel = Some(0x407b96a376ce4acb);
        let mut history = vec![(Pipeline::compute(9, 0), false), (p.clone(), true), (p, false)];
        let ids = |states: &[Wanted]| states.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>();
        let original = ids(&history);
        for (prefix, room) in [(0, 1), (1, 1), (1, 3), (3, 5)] {
            assert_eq!(v37_promote(&mut history, prefix, room, |_, _| panic!("unmatched state")), (0, 0));
            assert_eq!(ids(&history), original);
        }
    }

    #[test]
    fn hf3_catalog_needs_exact_state_and_current_disk_recipe() {
        let cs = Pipeline::compute(9, 0);
        let mut mesh = of(&pair(1, 2));
        mesh.vertex = None;
        mesh.mesh = Some(3);
        let mut other = mesh.clone();
        other.form ^= 1;
        let targets = [(3, Some(2), name_of(&mesh, false)), (9, None, name_of(&cs, false))];
        let mut h = vec![(other.clone(), false), (mesh.clone(), true)];
        let ids = |h: &[Wanted]| h.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>();
        let original = ids(&h);
        assert_eq!(hf3_restore(&mut h, 0, 3, [&other], &targets, |_, _| panic!()), ([0, 0], 0, 0));
        assert_eq!(hf3_restore(&mut h, 0, 3, [&cs, &mesh], &targets, |_, _| None), ([0, 0], 0, 0));
        assert_eq!(ids(&h), original);
        let mut checked = 0;
        let result = hf3_restore(&mut h, 1, 2, [&cs, &mesh, &mesh], &targets, |_, q| {
            assert!(!q); checked += 1; Some(4)
        });
        assert_eq!(checked, 1);
        assert_eq!(result, ([0, 0], 1, 1));
        assert_eq!(ids(&h), [original[0], targets[0].2, original[1]]);
        assert_eq!(hf3_restore(&mut h, 2, 2, [&cs], &targets, |_, _| panic!()), ([0, 0], 0, 0));
    }

    #[test]
    fn hf3_protects_prior_slots_and_limits_catalog_to_absent_draws() {
        let mut history: Vec<_> = (0..5).map(|i| (Pipeline::compute(i, 0), false)).collect();
        let wanted = |n| (n, None, name_of(&Pipeline::compute(n, 0), false));
        let targets = [wanted(0), wanted(4), wanted(1), wanted(6)];
        let missing = Pipeline::compute(6, 0);
        let mut seen = Vec::new();
        let r = hf3_restore(&mut history, 1, 4, [&missing, &missing], &targets, |p,_| {
            seen.push(p.compute.unwrap()); Some(1)
        });
        assert_eq!(r, ([0, 5, 2, 0], 3, 1));
        assert_eq!(seen, [4, 1, 6]);
        assert_eq!(history.iter().map(|(p, _)| p.compute.unwrap()).collect::<Vec<_>>(), [0,4,1,6,2,3]);
        let never = std::iter::from_fn(|| -> Option<&Pipeline> { panic!("catalog in spite of local hit") });
        assert_eq!(hf3_restore(&mut history, 4, 6, never, &targets, |_, _| panic!()), ([0;4], 0, 0));
        assert!(HF3_WAITS.iter().enumerate().all(|(i, t)| HF3_WAITS[..i].iter().all(|prev| prev.2 != t.2)));
    }

    #[test]
    fn hf5_preserves_hf3_and_checks_cache_within_the_existing_quota() {
        for (i, &(_, pixel, draw)) in HF5_WAITS.iter().enumerate() {
            assert!(pixel.is_some());
            assert!(!HF5_WAITS[..i].iter().chain(HF3_WAITS.iter()).any(|t| t.2 == draw));
        }
        let mut history: Vec<_> = (0..5).map(|i| (Pipeline::compute(i, 0), false)).collect();
        let wanted = |n| (n, None, name_of(&Pipeline::compute(n, 0), false));
        let (_, prior, _) = hf3_restore(&mut history, 1, 4, [], &[wanted(4)], |_, _| Some(1));
        let prefix = 1 + prior;
        let targets = [wanted(4), wanted(3), wanted(2), wanted(6), wanted(1)];
        let missing = Pipeline::compute(6, 0);
        let result = hf3_restore(&mut history, prefix, 4, [&missing, &missing], &targets,
            |p, _| (p.compute != Some(2)).then_some(1));
        assert_eq!(result, ([0, 5, 0, 0, 0], 2, 1));
        assert_eq!(history.iter().map(|(p, _)| p.compute.unwrap()).collect::<Vec<_>>(), [0, 4, 3, 6, 1, 2]);
        assert_eq!(hf3_restore(&mut history, 4, 4, [], &targets, |_, _| unreachable!()), ([0; 5], 0, 0));
    }

    #[test]
    fn v44_mesh_mask_compute_and_recipe_must_all_match() {
        let mut mesh = of(&pair(1, 2));
        mesh.vertex = None;
        mesh.mesh = Some(3);
        let cs = Pipeline::compute(3, 0);
        let targets = [(3, Some(2), name_of(&mesh, true)), (3, None, name_of(&cs, false))];
        let mut h = vec![(mesh.clone(), false), (cs.clone(), true)];
        assert_eq!(v44_promote(&mut h, 0, 2, &targets, |_, _| panic!()), ([0, 0], 0));
        h.extend([(cs, false), (mesh, true)]);
        assert_eq!(v44_promote(&mut h, 0, 2, &targets, |_, _| None), ([0, 0], 0));
        assert_eq!(v44_promote(&mut h, 0, 2, &targets, |_, _| Some(1)), ([4, 3], 2));
        for (i, &(_, _, draw)) in targets.iter().enumerate() {
            assert_eq!(name_of(&h[i].0, h[i].1), draw);
        }
    }

    #[test]
    fn v44_preserves_prefix_and_reserved_capacity() {
        let mut h: Vec<_> = (1..=6).map(|id| (Pipeline::compute(id, 0), false)).collect();
        let target = |i: usize| (h[i].0.compute.unwrap(), None, name_of(&h[i].0, false));
        let order = [target(0), target(5), target(5), target(2), target(4)];
        let mut checked = Vec::new();
        let result = v44_promote(&mut h, 2, 4, &order, |p, _| {
            checked.push(p.compute.unwrap());
            Some(1)
        });
        assert_eq!(result, ([0, 6, 0, 3, 0], 2));
        assert_eq!(checked, [6, 3]);
        assert_eq!(h.iter().map(|(p, _)| p.compute.unwrap()).collect::<Vec<_>>(), [1, 2, 6, 3, 4, 5]);
    }

    #[test]
    fn v43_exact_quad_and_disk_eligibility() {
        let mut mesh = of(&pair(1, 2));
        mesh.vertex = None;
        mesh.mesh = Some(3);
        let mut history = vec![(Pipeline::compute(9, 0), false), (mesh.clone(), false), (mesh, true)];
        let ids = |h: &[Wanted]| h.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>();
        let orig = ids(&history);
        assert_ne!(orig[1], orig[2]);
        let wrong = [(3, 2, false, orig[2]), (3, 2, true, orig[1])];
        assert_eq!(v43_promote(&mut history, 1, 3, &wrong, |_, _| panic!()), ([0, 0], 0));
        let wanted = [(3, 2, true, orig[2]), (3, 2, false, orig[1])];
        assert_eq!(v43_promote(&mut history, 1, 3, &wanted, |_, _| None), ([0, 0], 0));
        assert_eq!(ids(&history), orig);
        // The disk recipe ID need not equal the logged draw ID.
        assert_eq!(v43_promote(&mut history, 1, 3, &wanted, |_, q| q.then_some(123)), ([3, 0], 1));
        assert_eq!(ids(&history), [orig[0], orig[2], orig[1]]);
    }

    #[test]
    fn v43_stable_bounded_history_and_no_duplicate_work() {
        let make = |n| {
            let mut p = of(&pair(1, 2));
            p.vertex = None;
            p.mesh = Some(n);
            (p, false)
        };
        let mut history: Vec<_> = (1..=7).map(make).collect();
        let id = |i: usize| name_of(&history[i].0, false);
        let targets = [(1, 2, false, id(0)), (7, 2, false, id(6)), (7, 2, false, id(6)),
                       (3, 2, false, id(2)), (4, 2, false, id(3))];
        for (prefix, room) in [(1, 1), (2, 1), (8, 9)] {
            assert_eq!(v43_promote(&mut history, prefix, room, &targets, |_, _| panic!()), ([0; 5], 0));
        }
        let mut probes = Vec::new();
        let result = v43_promote(&mut history, 1, 3, &targets, |p, _| {
            probes.push(p.mesh.unwrap());
            Some(321)
        });
        assert_eq!(result, ([0, 7, 0, 3, 0], 2));
        assert_eq!(probes, [7, 3]);
        assert_eq!(history.iter().map(|(p, _)| p.mesh.unwrap()).collect::<Vec<_>>(), [1, 7, 3, 2, 4, 5, 6]);
    }

    #[test]
    fn v42_only_exact_disk_recipes_with_room() {
        let mut mesh = of(&pair(1, 0x8ac6dfe16d3fc7cb));
        mesh.vertex = None;
        mesh.mesh = Some(0x4426f8694d95ad43);
        let vert = of(&pair(0xebe1bce99c0003b7, 0x6f3b5fdad5b2e13c));
        let mut states = vec![(Pipeline::compute(9, 0), false), (mesh.clone(), false),
                              (vert, false), (mesh, true)];
        let ids = |h: &[Wanted]| h.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>();
        let before = ids(&states);
        let draws = [before[3], before[2]];
        let disk = |_: &Pipeline, _: bool| Some(123);
        assert_eq!(v42_promote(&mut states, 1, 1, draws, |_, _| panic!()), ([0, 0], 0));
        assert_eq!(v42_promote(&mut states, 1, 4, draws, |_, _| None), ([0, 0], 0));
        assert_eq!(v42_promote(&mut states, 1, 4, V42_DRAW, |_, _| panic!()), ([0, 0], 0));
        assert_eq!(ids(&states), before);
        let mut both = states.clone();
        assert_eq!(v42_promote(&mut both, 1, 4, draws, disk), ([4, 3], 2));
        assert_eq!(v42_promote(&mut states, 1, 2, draws, disk), ([4, 0], 1));
        assert_eq!(v42_promote(&mut states, 2, 4, draws, disk), ([0, 4], 1));
        assert_eq!(ids(&states), vec![before[0], before[3], before[2], before[1]]);
        assert_eq!(v42_promote(&mut states, 3, 4, draws, |_, _| panic!()), ([0, 0], 0));
    }

    #[test]
    fn v39_draw_checks_full_state_and_keeps_quota_and_prefix() {
        let (mesh, pixel) = (0xbbf4820279cfaf66, 0xff767686f866607a);
        let mut p = of(&pair(1, pixel));
        p.vertex = None;
        p.mesh = Some(mesh);
        let mut other = p.clone();
        other.form = 1;
        let target = (mesh, pixel, name_of(&p, false));
        let mut history = vec![(Pipeline::compute(9, 0), false), (p.clone(), true), (other, false), (p, false)];
        let ids = |states: &[Wanted]| states.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>();
        let mut expected = ids(&history);
        // A matching shader pair alone is insufficient. Neither a different
        // form nor a quad variant may trigger a disk probe.
        assert_eq!(v39_promote(&mut history, 1, 2, |_, _| panic!("wrong state")), (0, 0));
        assert_eq!(promote_draw(&mut history, 1, 1, target, |_, _| panic!("no room")), (0, 0));
        assert_eq!(promote_draw(&mut history, 1, 2, target, |_, _| false), (4, 0));
        assert_eq!(ids(&history), expected);
        assert_eq!(promote_draw(&mut history, 1, 2, target, |p, q| {
            assert_eq!(name_of(p, q), target.2);
            true
        }), (4, 1));
        expected[1..].rotate_right(1);
        assert_eq!(ids(&history), expected);
        assert_eq!(promote_draw(&mut history, 2, 4, target, |_, _| panic!("already protected")), (0, 0));
    }

    #[test]
    fn v35_extend_only_cached_displaced_and_overflow_states() {
        let draw = |h| (Pipeline::compute(h, 0), false);
        let history: Vec<_> = (1..=7).map(draw).collect();
        let tail = [draw(1), draw(8), draw(3), draw(9)];
        let mut probes = Vec::new();
        let (extra, missed) = v35_extension(&history, &tail, 4, |p, _| {
            probes.push(p.compute.unwrap());
            p.compute != Some(4)
        });
        assert_eq!(probes, [2, 4, 5, 6]);
        assert_eq!(missed, 1);
        assert_eq!(extra.iter().map(|(p, _)| p.compute.unwrap()).collect::<Vec<_>>(), [2, 5, 6]);
        assert!(v35_extension(&history, &tail, 0, |_, _| panic!()).0.is_empty());
    }

    #[test]
    fn v35_mesh_and_mask_alone_do_not_earn_priority() {
        let mut local = Vec::new();
        for (mesh, quad, _) in V35_WAITS {
            let mut p = of(&pair(1, 2));
            p.vertex = None;
            p.mesh = Some(mesh);
            local.push((p, quad));
        }
        let ids = |states: &[Wanted]| states.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>();
        let original = ids(&local);
        assert_eq!(v35_promote(&mut local, |_, _| panic!("unmatched state")), 0);
        assert_eq!(ids(&local), original);
    }

    #[test]
    #[ignore = "read-only check of the v3.4 local history under TEQUILA_TEST_R7"]
    fn v35_real_history_variants() {
        let root = std::path::PathBuf::from(std::env::var_os("TEQUILA_TEST_R7").unwrap());
        let mut local = read_history(&root.join("Profile/cache/pipelines/pc"));
        let ids = |states: &[Wanted]| states.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>();
        let original = ids(&local);
        assert_eq!(v35_promote(&mut local, |_, _| false), 0);
        assert_eq!(ids(&local), original);
        let hits = v35_promote(&mut local, |_, _| true);
        let expected = V35_WAITS.map(|(_, _, id)| id);
        println!("v35_history={} matched={hits} prior={:?}", original.len(),
            expected.map(|id| original.iter().position(|&n| n == id).map(|i| i + 1)));
        assert_eq!(ids(&local[..hits]), expected);
        assert_eq!(ids(&local[hits..]), original.into_iter().filter(|n| !expected.contains(n)).collect::<Vec<_>>());
    }

    #[test]
    fn v34_six_draws_use_only_slots_after_the_previous_139() {
        let old = WarmSet::Cuba29.targets();
        let all = WarmSet::Cuba34.targets();
        assert_eq!(old.len(), 139);
        assert_eq!(all.len(), old.len() + 6);
        assert_eq!(&all[..old.len()], old);
        assert_eq!(all.iter().map(|&(_, id)| id).collect::<HashSet<_>>().len(), all.len());
        for room in 0..=old.len() {
            assert_eq!(WarmSet::Cuba34.within(room), WarmSet::Cuba29.within(room));
        }
        for room in old.len()..=all.len() {
            assert_eq!(WarmSet::Cuba34.within(room), &all[..room]);
        }
        assert_eq!(WarmSet::Cuba34.within(6144), all);
    }

    #[test]
    fn v34_same_programs_different_state_do_not_probe_disk() {
        for (mesh, pixel) in [
            (0x03a6902021445c34, 0x61ffe2ea2b3f5dc9),
            (0xd2d2ccc61da788e8, 0xdba0fdf678e23878),
            (0x32933dffdd6491af, 0xc285e7ce025594ed),
            (0x74c16f4cb570317f, 0x18ab551e9fb6568d),
            (0x790fa672b8b39657, 0x2a37a441e400548e),
            (0x303fb5f0bcdd4ced, 0x30196e65bb85355c),
        ] {
            let mut p = of(&pair(1, pixel));
            p.vertex = None;
            p.mesh = Some(mesh);
            let mut local = vec![(p.clone(), false), (p.clone(), true)];
            let before = local.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>();
            assert_eq!(protect(&mut local, 6144, &[p], WarmSet::Cuba34, |_, _| panic!("unmatched state")), (0, 0));
            assert_eq!(v34_selected(&local), 0);
            assert_eq!(local.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>(), before);
        }
    }

    #[test]
    fn v29_adds_only_two_draws_after_all_existing_priorities() {
        let old = WarmSet::Cuba25.targets();
        let all = WarmSet::Cuba29.targets();
        assert_eq!(old.len(), 137);
        assert_eq!(all.len(), old.len() + 2);
        assert_eq!(&all[..old.len()], old);
        assert_eq!(all.iter().map(|&(_, id)| id).collect::<HashSet<_>>().len(), all.len());
        for room in 0..=old.len() {
            assert_eq!(WarmSet::Cuba29.within(room), WarmSet::Cuba25.within(room));
        }
        for room in old.len()..=all.len() {
            assert_eq!(WarmSet::Cuba29.within(room), &all[..room]);
        }
        assert_eq!(WarmSet::Cuba29.within(6144), all);
    }

    #[test]
    fn v29_same_programs_different_state_do_not_probe_disk() {
        for (mesh, pixel) in [
            (0xf851519164999225, 0x12c32cee59fd7459),
            (0xb1a6d299fd26d0e6, 0xbb343fc8e6684a20),
        ] {
            let mut p = of(&pair(1, pixel));
            p.vertex = None;
            p.mesh = Some(mesh);
            let mut local = vec![(p.clone(), false), (p.clone(), true)];
            let before = local.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>();
            assert_eq!(protect(&mut local, 6144, &[p], WarmSet::Cuba29, |_, _| panic!("unmatched state")), (0, 0));
            assert_eq!(v29_selected(&local), 0);
            assert_eq!(local.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>(), before);
        }
    }

    #[test]
    fn v25_cluster_is_first_after_the_previous_121_priorities() {
        let old = WarmSet::Cuba24.targets();
        let all = WarmSet::Cuba25.targets();
        assert_eq!(old.len(), 121);
        assert_eq!(all.len(), old.len() + 16);
        assert_eq!(&all[..old.len()], old);
        assert_eq!(all.iter().map(|&(_, id)| id).collect::<HashSet<_>>().len(), all.len());
        let cluster = &all[old.len()..old.len() + 4];
        assert_eq!(cluster.iter().map(|&(_, id)| id).collect::<Vec<_>>(), [
            0x23059c8b4cfd7e614ac294d7dadcb06a_u128, 0xe62cec3d86660e6ce0f22e344617cecf_u128,
            0xf1a3cd8251d4a51becaa5041e0905217_u128, 0xa66c003d3b382d0a12b04cb698d6b9ef_u128,
        ]);
        for room in 0..=old.len() {
            assert_eq!(WarmSet::Cuba25.within(room), WarmSet::Cuba24.within(room));
        }
        for room in old.len()..=all.len() {
            assert_eq!(WarmSet::Cuba25.within(room), &all[..room]);
        }
        assert_eq!(WarmSet::Cuba25.within(6144), all);
    }

    #[test]
    fn v25_same_programs_different_state_do_not_probe_disk() {
        let mut mesh = of(&pair(1, 0xf349dfc033869c1b));
        mesh.vertex = None;
        mesh.mesh = Some(0x1558046bfbcd1de7);
        let catalog = [mesh.clone()];
        let mut local = vec![(mesh.clone(), false), (mesh, true)];
        let before = local.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>();
        assert_eq!(protect(&mut local, 6144, &catalog, WarmSet::Cuba25, |_, _| panic!("unmatched state")), (0, 0));
        assert_eq!(v25_selected(&local), 0);
        assert_eq!(local.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>(), before);
    }

    #[test]
    fn v24_costly_draws_respect_the_original_quota_and_all_existing_slots() {
        let old = WarmSet::Cuba21.targets();
        let all = WarmSet::Cuba24.targets();
        assert_eq!(all.len(), old.len() + 16);
        assert_eq!(&all[..old.len()], old);
        assert_eq!(all.iter().map(|&(_, id)| id).collect::<HashSet<_>>().len(), all.len());
        assert_eq!(all[old.len()].1, 0x321b75b2b0c5451b24f5b0b7130fc58b);
        assert_eq!(all.last().unwrap().1, 0x9c5ce85145ec221591328459ed080951);
        for room in 0..=old.len() {
            assert_eq!(WarmSet::Cuba24.within(room), WarmSet::Cuba21.within(room));
        }
        for room in old.len()..=all.len() {
            assert_eq!(WarmSet::Cuba24.within(room), &all[..room]);
        }
        assert_eq!(WarmSet::Cuba24.within(6144), all);
    }

    #[test]
    fn v24_unrelated_pipeline_states_never_reach_the_cache_probe() {
        let mut mesh = of(&pair(1, 0x6966409669b05ba8));
        mesh.vertex = None;
        mesh.mesh = Some(0xd906fbf2d79fece1);
        let catalog = [mesh.clone()];
        let mut local = vec![(mesh.clone(), false), (mesh, true)];
        let before = local.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>();
        assert_eq!(protect(&mut local, 6144, &catalog, WarmSet::Cuba24, |_, _| panic!("unmatched state")), (0, 0));
        assert_eq!(v24_selected(&local), 0);
        assert_eq!(local.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>(), before);
    }

    #[test]
    fn v21_two_draws_and_one_compute_keep_v20_priority_and_quota() {
        let old = WarmSet::Cuba20.targets();
        let all = WarmSet::Cuba21.targets();
        assert_eq!(all.len(), old.len() + 3);
        assert_eq!(&all[..old.len()], old);
        assert_eq!(all.iter().map(|&(_, id)| id).collect::<HashSet<_>>().len(), all.len());
        for room in 0..=old.len() {
            assert_eq!(WarmSet::Cuba21.within(room), WarmSet::Cuba20.within(room));
        }
        for room in old.len()..=all.len() {
            assert_eq!(WarmSet::Cuba21.within(room), &all[..room]);
        }
        assert_eq!(WarmSet::Cuba21.within(6144), all);
    }

    #[test]
    fn v21_unrelated_variants_never_reach_the_cache_probe() {
        let mut mesh = of(&pair(1, 0x1234));
        mesh.vertex = None;
        mesh.mesh = Some(0x4e373e758440fce9);
        let compute = Pipeline::compute(0x1bc30d0ea2567f45, 1);
        let mut before = vec![(mesh.clone(), false)];
        let catalog = [mesh, compute];
        assert_eq!(protect(&mut before, 6144, &catalog, WarmSet::Cuba21, |_, _| panic!("unmatched state")), (0, 0));
        assert_eq!(before.len(), 1);
    }

    #[test]
    fn v20_mission_priorities_keep_the_existing_quota_and_order() {
        let old = WarmSet::Cuba18.targets();
        let all = WarmSet::Cuba20.targets();
        assert_eq!(all.len(), old.len() + 6);
        assert_eq!(&all[..old.len()], old);
        assert_eq!(all.iter().map(|&(_, id)| id).collect::<HashSet<_>>().len(), all.len());
        for room in 0..=old.len() {
            assert_eq!(WarmSet::Cuba20.within(room), WarmSet::Cuba18.within(room));
        }
        for room in old.len()..=all.len() {
            assert_eq!(WarmSet::Cuba20.within(room), &all[..room]);
        }
        assert_eq!(WarmSet::Cuba20.within(6144), all);
        assert_eq!(all[98].0, all[99].0);
    }

    #[test]
    fn v20_other_states_of_a_mission_mesh_are_not_probed() {
        let mut other = of(&pair(1, 0x352ab9ddf9128b1e));
        other.vertex = None;
        other.mesh = Some(0xba02be123eaf8227);
        let mut before = vec![(other.clone(), true), (other.clone(), false)];
        let catalog = [other];
        assert_eq!(protect(&mut before, 6144, &catalog, WarmSet::Cuba20, |_, _| panic!("unmatched state")), (0, 0));
        assert_eq!(before.len(), 2);
        assert!(before[0].1 && !before[1].1);
    }

    #[test]
    fn v18_priorities_preserve_v16_and_stay_within_the_same_quota() {
        let all = WarmSet::Cuba18.targets();
        assert_eq!(all.len(), 96);
        assert_eq!(&all[..92], WarmSet::Cuba16.targets());
        assert_eq!(WarmSet::Cuba16.within(6144), &all[..92]);
        assert_eq!(all.iter().map(|&(_, id)| id).collect::<HashSet<_>>().len(), all.len());
        assert_eq!(WarmSet::Cuba18.within(87), WarmSet::R21.targets());
        for room in 88..=96 {
            assert_eq!(WarmSet::Cuba18.within(room), &all[..room]);
        }
        assert_eq!(WarmSet::Cuba18.within(6144), all);
        assert_eq!(all[94].0, all[95].0);
        assert_eq!(all[95], QUAD_DRAW);
    }

    #[test]
    fn v18_neither_mask_is_promoted_for_a_different_state_of_the_same_shader_pair() {
        let mut other = of(&pair(1, 0xdc72996391f58307));
        other.vertex = None;
        other.mesh = Some(QUAD_DRAW.0);
        let mut before = vec![(other.clone(), true), (other.clone(), false)];
        let catalog = [other];
        assert_eq!(protect(&mut before, 6144, &catalog, WarmSet::Cuba18, |_, _| panic!("unmatched state")), (0, 0));
        assert_eq!(before.len(), 2);
        assert!(before[0].1 && !before[1].1);
    }

    #[test]
    fn v16_protects_1440p_draws_only_within_the_original_quota() {
        let all = WarmSet::Cuba16.targets();
        assert_eq!(all.len(), 92);
        assert_eq!(&all[..88], WarmSet::Cuba11.targets());
        assert_eq!(all.iter().map(|&(_, id)| id).collect::<HashSet<_>>().len(), all.len());
        assert_eq!(WarmSet::Cuba16.within(87), WarmSet::R21.targets());
        for room in 88..=92 {
            assert_eq!(WarmSet::Cuba16.within(room), &all[..room]);
        }
        assert_eq!(WarmSet::Cuba16.within(6144), all);
        assert_eq!(all[88], (0xbc9c0ca1767c0b70, 0xcc0223b20691ed8af21cf1a75b4f7432));
    }

    #[test]
    fn v16_matching_mesh_and_pixel_cannot_promote_a_different_draw() {
        let mut other = of(&pair(1, 0x6a4f8d02a173232f));
        other.vertex = None;
        other.mesh = Some(0xbc9c0ca1767c0b70);
        let mut before = vec![(other.clone(), false), (other.clone(), true)];
        let old = before.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>();
        let catalog = [other];
        assert_eq!(protect(&mut before, 6144, &catalog, WarmSet::Cuba16, |_, _| panic!("unexpected disk probe")), (0, 0));
        assert_eq!(before.iter().map(|(p, q)| name_of(p, *q)).collect::<Vec<_>>(), old);
    }

    #[test]
    fn v11_same_shader_pair_alone_cannot_promote_an_unverified_state() {
        let mut other = of(&pair(1, 0xfa73ce5d24d92fbe));
        other.vertex = None;
        other.mesh = Some(0xe438d56caeed2092);
        // A synthetic state with the same shaders must still pass the full draw key.
        assert_ne!(name_of(&other, false), WarmSet::Cuba11.targets()[87].1);
        let mut before = vec![(other.clone(), false), (other.clone(), true)];
        let catalog = [other];
        assert_eq!(protect(&mut before, 6144, &catalog, WarmSet::Cuba11, |_, _| panic!("unexpected disk probe")), (0, 0));
        assert_eq!(before.len(), 2);
        assert!(!before[0].1 && before[1].1);
    }

    #[test]
    fn r19_first_use_targets_keep_previous_order_and_distinct_draws_of_the_same_shader() {
        let earlier = WarmSet::R18.targets();
        let all = WarmSet::R19.targets();
        assert_eq!(&all[..71], earlier);
        assert_eq!(all.len(), 82);
        assert_eq!(all.iter().map(|&(_, id)| id).collect::<HashSet<_>>().len(), all.len());
        assert_eq!(all[71].1, 0xc3a2918b4afbab3369adebe11a2577e3);
        assert_eq!(all[72].1, 0x621fa8f2c8b651f4822be48de9264e19);
        assert_eq!(all[75].0, all[78].0);
        let compute = Pipeline::compute(0x891bd7a5134bf22d, 0);
        assert_eq!(slow_slot(&compute, all), Some(73));
        assert_eq!(slow_slot(&compute, earlier), None);
    }

    #[test]
    fn r18_adds_only_distinct_mission_variants_without_changing_earlier_sets() {
        let earlier = WarmSet::R16.targets();
        let all = WarmSet::R18.targets();
        assert_eq!(&all[..45], earlier);
        assert_eq!(all.len(), 71);
        assert_eq!(all.iter().map(|&(_, id)| id).collect::<HashSet<_>>().len(), all.len());
        assert_eq!(all[45].1, 0xa6b48c2c5795de8783962fd6d0b8faed);
        assert!(all[45..].contains(&(0x77d5cd749686479e, 0x51b2964e93bc2080a025689e513e1a7e)));
    }

    #[test]
    fn r16_protects_only_the_three_new_draws_after_the_r15_set() {
        let previous = WarmSet::R14.targets();
        let all = WarmSet::R16.targets();
        assert_eq!(&all[..42], previous);
        assert_eq!(all.iter().map(|&(_, id)| id).collect::<HashSet<_>>().len(), 45);
        let added: Vec<_> = all[42..].iter().map(|&(_, id)| id).collect();
        assert_eq!(added, [0xdada33eb728b47813a58cac1b249132cu128, 0x45ad698001a4fefc19486c14a8066c29, 0x3ce9112d1007e2821a7303cfafafd062]);
    }

    #[test]
    fn r13_exact_compute_respects_cache_quota_and_previous_sets() {
        let p = Pipeline::compute(0x82d469a7fec64cb4, 0);
        let mut wrong = p.clone();
        wrong.form = 1;
        let catalog = [wrong.clone(), p.clone(), p.clone()];
        let original = WarmSet::R11.targets();
        let previous = WarmSet::R12.targets();
        let all = WarmSet::R13.targets();
        assert_eq!(&all[..4], original);
        assert_eq!(&all[..20], previous);
        assert_eq!(all.iter().map(|&(_, id)| id).collect::<HashSet<_>>().len(), 38);
        assert_eq!(slow_slot(&p, original), None);
        assert_eq!(slow_slot(&p, previous), None);
        assert_eq!(slow_slot(&wrong, all), None);
        assert_eq!(name_of(&p, false), 0x843dc02a31a7f78085dd7e2e39303a64);
        let mut wanted = vec![(wrong, false)];
        assert_eq!(protect(&mut wanted, 0, &catalog, WarmSet::R13, |_, _| true), (0, 0));
        assert_eq!(protect(&mut wanted, 1, &catalog, WarmSet::R12, |_, _| true), (0, 0));
        assert_eq!(protect(&mut wanted, 1, &catalog, WarmSet::R13, |_, _| false), (0, 0));
        assert_eq!(protect(&mut wanted, 1, &catalog, WarmSet::R13, |_, _| true), (1, 1));
        assert_eq!(protect(&mut wanted, 1, &catalog, WarmSet::R13, |_, _| true), (1, 0));
        assert_eq!(wanted.len(), 2);
        assert_eq!(wanted[0].0.form, 0);
        assert_eq!(wanted[1].0.form, 1);
    }

    #[test]
    fn r12_warmup_budget_does_not_grow_or_displace_compute_and_quad() {
        let enough = Some([5 << 30, 7 << 30]);
        assert_eq!(tail_size(6363, 6144, enough), 32);
        assert_eq!(tail_size(6143, 6144, enough), 0);
        assert_eq!(tail_size(6144, 512, enough), 0);
        assert_eq!(tail_size(6363, 6144, None), 0);
        assert_eq!(tail_size(6363, 6144, Some([7 << 30, 7 << 30])), 0);
        assert_eq!(tail_size(6363, 6144, Some([8 << 30, 7 << 30])), 0);
        let draws = |i| (of(&pair(i, 2)), false);
        let mut tail: Vec<_> = (1..=32).map(draws).collect();
        tail[31] = (Pipeline::compute(9, 0), false);
        tail[30].1 = true;
        let mut extra: Vec<_> = (100..=139).map(draws).collect();
        extra[0].1 = true;
        extra[1] = (Pipeline::compute(1, 0), false);
        let (batch, common) = frequent_tail(&tail, &extra, WarmSet::R12, |p| p.vertex != Some(102));
        assert_eq!(common, 8);
        assert_eq!(batch.len(), tail.len());
        assert_eq!(hashes(&batch[30..]), hashes(&tail[30..]));
        assert_eq!(hashes(&batch[..22]), hashes(&tail[..22]));
        assert_eq!(batch[29].0.vertex, Some(103));
        assert_eq!(batch[22].0.vertex, Some(110));
        let (plain, added) = frequent_tail(&tail, &extra, WarmSet::R12, |_| false);
        assert_eq!(added, 0);
        assert_eq!(hashes(&plain), hashes(&tail));
    }

    fn hashes(all: &[Wanted]) -> Vec<(u64, u64, bool)> {
        all.iter().map(|(p, quad)| (p.compute.or(p.vertex).unwrap(), p.pixel.unwrap_or(0), *quad)).collect()
    }

    /// What this process has in ordinary memory and on the card, in MiB.
    fn memory(device: &windows::Win32::Graphics::Direct3D12::ID3D12Device) -> (f64, f64) {
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3, IDXGIFactory4};
        use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
        use windows::Win32::System::Threading::GetCurrentProcess;
        // SAFETY: plain queries.
        unsafe {
            let mut of = PROCESS_MEMORY_COUNTERS_EX::default();
            let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut of).cast::<PROCESS_MEMORY_COUNTERS>(), size).expect("this process' memory");
            let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("DXGI");
            let adapter: IDXGIAdapter3 = factory.EnumAdapterByLuid(device.GetAdapterLuid()).expect("the card");
            let mut card = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut card).expect("the card's memory");
            (of.PrivateUsage as f64 / f64::from(1 << 20), card.CurrentUsage as f64 / f64::from(1 << 20))
        }
    }

    /// The pipelines, and what a run drew with. `TEQUILA_TEST_KEPT`: the folder of a run's kept pipelines. Only the list of what it drew with is read
    /// there. The compiled ones are the tests' own, in a folder that stays: a process with another build of Direct3D than the game's would empty the
    /// game's ([`super::super::compiled`]). The first run compiles them, the next has them from disk.
    fn of_a_run(device: &windows::Win32::Graphics::Direct3D12::ID3D12Device) -> (Pipelines, Vec<Wanted>) {
        let of_run = std::path::PathBuf::from(std::env::var("TEQUILA_TEST_KEPT").unwrap_or_else(|_| r"WORK\Larp\cache-h5g\pipelines\pc".into()));
        let folder = std::env::temp_dir().join("tequila-kept-alive");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::copy(of_run.join(FILE), folder.join(FILE)).expect("the list of a run");
        let head = crate::render::compiled::card(device).unwrap();
        let compiled = crate::render::compiled::Compiled::open(&folder, head).unwrap();
        let (_, drawn) = Drawn::open(&folder).unwrap();
        let pack = std::sync::Arc::new(crate::render::pack::Pack::open(&crate::render::pack::tests::real()).unwrap());
        (Pipelines::with(device, pack, 8, Some(compiled)).unwrap(), drawn)
    }

    /// `TEQUILA_TEST_MOST`: so many pipelines, 500 after the other; `TEQUILA_TEST_ALIVE`: so many states stay. (See [`of_a_run`].)
    #[test]
    #[ignore = "needs the pack and the list a run of the game kept"]
    fn what_a_pipeline_costs_that_is_kept_alive() {
        let number = |name: &str, or: usize| std::env::var(name).map_or(or, |v| v.parse().expect("a number"));
        let gpu = crate::render::testgpu::Gpu::get().expect("a card");
        let (pipelines, drawn) = of_a_run(&gpu.device);
        let pipelines = pipelines.at_most(number("TEQUILA_TEST_ALIVE", KEPT));
        let before = memory(&gpu.device);
        println!("{} drawn with, {} may stay; before: {:.0} MiB of ordinary memory, {:.0} on the card", drawn.len(), pipelines.most(), before.0, before.1);
        let mut count = 0;
        for some in drawn[..drawn.len().min(number("TEQUILA_TEST_MOST", 500))].chunks(500) {
            let began = Instant::now();
            let made: Vec<_> = some.iter().map(|(p, quad)| pipelines.get(p, *quad)).collect();
            made.iter().for_each(|m| {
                m.wait(Duration::from_secs(60));
            });
            let took = began.elapsed().as_secs_f64() * 1000.0;
            gpu.run(|list| {
                made.iter().for_each(|m| {
                    pipelines.want(m);
                    m.set(list);
                });
            });
            // (A minute without them.)
            // SAFETY: the list that had them is through.
            (0..=STAYS).for_each(|_| _ = unsafe { pipelines.turn(&|_| true) });
            count += some.len();
            let (now, s) = (memory(&gpu.device), pipelines.stats());
            let there = s.made - s.gone;
            println!(
                "{count:5} made, the last in {took:6.0} ms; {there:5} there: {:.0} MiB of ordinary memory, {:.3} for each; {:.0} on the card",
                now.0 - before.0,
                (now.0 - before.0) / there as f64,
                now.1 - before.1
            );
        }
        let s = pipelines.stats();
        println!("{} made, {} of them from disk, {} failed; {}", s.made, s.from_disk, s.failed, pipelines.kept());
        drop(pipelines);
        let after = memory(&gpu.device);
        println!("gone: {:.0} MiB of ordinary memory, {:.0} on the card", after.0 - before.0, after.1 - before.1);
    }

    /// What the first set of a state costs whoever records a draw, and whether it is less when somebody has set it before in a list that is never sent.
    /// `TEQUILA_TEST_MOST`: of so many pipelines. (See [`of_a_run`]: the second run says it, with all of them from disk.)
    #[test]
    #[ignore = "needs the pack and the list a run of the game kept"]
    fn what_the_first_set_of_a_state_costs() {
        use windows::Win32::Graphics::Direct3D12::*;
        let gpu = crate::render::testgpu::Gpu::get().expect("a card");
        let (pipelines, drawn) = of_a_run(&gpu.device);
        let most = std::env::var("TEQUILA_TEST_MOST").map_or(900, |v| v.parse().expect("a number"));
        let pipelines = pipelines.at_most(4 * KEPT);
        let made: Vec<_> = drawn.iter().take(most).map(|(p, quad)| pipelines.get(p, *quad)).collect();
        made.iter().for_each(|m| drop(m.wait(Duration::from_secs(120))));
        let made: Vec<_> = made.into_iter().filter(|m| m.state().is_some()).collect();
        let set = |state: &ID3D12PipelineState, list: &ID3D12GraphicsCommandList| {
            let began = Instant::now();
            // SAFETY: a list that is being recorded, and a state that lives.
            unsafe { list.SetPipelineState(state) };
            began.elapsed().as_secs_f64() * 1000.0
        };
        let line = |what: &str, mut all: Vec<f64>| {
            all.sort_by(f64::total_cmp);
            let at = |p: f64| all[(p * (all.len() - 1) as f64) as usize];
            println!("{what}: {} sets, {:.2} ms in all, median {:.4}, p99 {:.3}, longest {:.2}, {} of 0.5 ms or more", all.len(), all.iter().sum::<f64>(), at(0.5), at(0.99), at(1.0), all.iter().filter(|&&t| t >= 0.5).count());
        };
        // SAFETY: lists of our own; the first is never sent, the second ends before its allocator goes.
        unsafe {
            let list = || {
                let of: ID3D12CommandAllocator = gpu.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("an allocator");
                let list: ID3D12GraphicsCommandList = gpu.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &of, None).expect("a list");
                (of, list)
            };
            let state = |i: usize| made[i].state().expect("it is made");
            // Every other one is set by the side first.
            let before = memory(&gpu.device).0;
            let aside = list();
            line("aside", (1..made.len()).step_by(2).map(|i| set(state(i), &aside.1)).collect());
            let with_list = memory(&gpu.device).0;
            aside.1.Close().expect("the list closes");
            drop(aside);
            let after = memory(&gpu.device).0;
            println!("memory: {:.2} MiB more for {} states, {:.2} once the list is gone", with_list - before, made.len() / 2, after - before);
            // Whether that counts for a list of compute, too.
            let of: ID3D12CommandAllocator = gpu.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COMPUTE).expect("an allocator");
            let compute: ID3D12GraphicsCommandList = gpu.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COMPUTE, &of, None).expect("a list");
            let of_compute = |odd: usize| (0..made.len()).filter(|i| i % 2 == odd && made[*i].is_compute()).collect::<Vec<_>>();
            let some = of_compute(1);
            if !some.is_empty() {
                line("set aside before, in a list of compute", some.into_iter().map(|i| set(state(i), &compute)).collect());
            }
            compute.Close().expect("the list closes");
            let draws = list();
            let (first, second): (Vec<_>, Vec<_>) = (0..made.len()).map(|i| (i, set(state(i), &draws.1))).partition(|(i, _)| i % 2 == 0);
            line("first set of all", first.into_iter().map(|t| t.1).collect());
            line("set aside before", second.into_iter().map(|t| t.1).collect());
            line("once more", (0..made.len()).map(|i| set(state(i), &draws.1)).collect());
            draws.1.Close().expect("the list closes");
        }
        println!("{}", pipelines.kept());
    }

    /// Whether a set waits for what another thread does with the driver: sets others for the first time, or makes pipelines (a run that has them on disk,
    /// and one that compiles them). `TEQUILA_TEST_MOST`: so many are made beside it, twice. The first 900 of the list are there already.
    #[test]
    #[ignore = "needs the pack and the list a run of the game kept"]
    fn what_holds_up_a_set_on_another_thread() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        use windows::Win32::Graphics::Direct3D12::*;
        const EACH: usize = 100;
        const AT_ONCE: usize = 300;
        let gpu = crate::render::testgpu::Gpu::get().expect("a card");
        let (pipelines, drawn) = of_a_run(&gpu.device);
        let beside = std::env::var("TEQUILA_TEST_MOST").map_or(150, |v| v.parse().expect("a number"));
        let pipelines = pipelines.at_most(4 * KEPT);
        let made: Vec<_> = drawn.iter().take(900).map(|(p, quad)| pipelines.get(p, *quad)).collect();
        made.iter().for_each(|m| drop(m.wait(Duration::from_secs(120))));
        let states: Vec<ID3D12PipelineState> = made.iter().filter_map(|m| m.state().cloned()).collect();
        let list = || {
            // SAFETY: plain creations.
            unsafe {
                let of: ID3D12CommandAllocator = gpu.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("an allocator");
                let list: ID3D12GraphicsCommandList = gpu.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &of, None).expect("a list");
                (list, of)
            }
        };
        let (warm, fresh) = states.split_at(10);
        let (at_once, mut fresh) = fresh.split_at(AT_ONCE);
        let line = |what: &str, mut all: Vec<f64>| {
            all.sort_by(f64::total_cmp);
            let at = |p: f64| all[(p * (all.len() - 1) as f64) as usize];
            println!("  {what}: {} sets, median {:.4}, p99 {:.3}, longest {:.2}, {} of 0.5 ms or more", all.len(), at(0.5), at(0.99), at(1.0), all.iter().filter(|&&t| t >= 0.5).count());
        };
        // Records as the game does, a little at a time.
        let mut records = |what: &str| {
            let (now, rest) = fresh.split_at(EACH);
            fresh = rest;
            let (list, _of) = list();
            // SAFETY: a list that is recorded and never sent, and states that live.
            let set = |state: &ID3D12PipelineState| unsafe {
                let began = Instant::now();
                list.SetPipelineState(state);
                began.elapsed().as_secs_f64() * 1000.0
            };
            warm.iter().for_each(|s| _ = set(s));
            let (began, (mut first, mut again)) = (Instant::now(), (Vec::new(), Vec::new()));
            for state in now {
                first.push(set(state));
                again.extend(warm.iter().map(set));
                let step = Instant::now();
                while step.elapsed() < Duration::from_micros(500) {
                    std::hint::spin_loop();
                }
            }
            println!("{what}: {:.0} ms", began.elapsed().as_secs_f64() * 1000.0);
            line("first sets", first);
            line("sets of what was set before", again);
        };
        // All processors have something to do, at the rank of the game's own threads.
        let with_all_busy = |what: &mut dyn FnMut()| {
            let over = AtomicBool::new(false);
            std::thread::scope(|s| {
                (0..std::thread::available_parallelism().map_or(8, |n| n.get())).for_each(|_| {
                    s.spawn(|| while !over.load(Relaxed) { std::hint::spin_loop() });
                });
                what();
                over.store(true, Relaxed);
            });
        };
        records("alone");
        with_all_busy(&mut || records("alone, all processors busy"));
        std::thread::scope(|s| {
            let sets = s.spawn(|| {
                let (list, _of) = list();
                let began = Instant::now();
                // SAFETY: as above.
                at_once.iter().for_each(|state| unsafe { list.SetPipelineState(state) });
                began.elapsed().as_secs_f64() * 1000.0
            });
            records("beside a thread that sets others for the first time");
            println!("  (that one was through after {:.0} ms)", sets.join().unwrap());
        });
        let mut others = drawn[drawn.len().min(900)..].chunks(beside);
        let mut beside_making = |what: &str, records: &mut dyn FnMut(&str)| {
            let before = pipelines.stats();
            let some: Vec<_> = others.next().unwrap_or_default().iter().map(|(p, quad)| pipelines.prepare(p, *quad)).collect();
            records(what);
            let after = pipelines.stats();
            println!("  ({} made meanwhile, {} of them from disk, {} still to do)", after.made - before.made, after.from_disk - before.from_disk, after.waiting);
            some.iter().for_each(|m| drop(m.wait(Duration::from_secs(120))));
        };
        beside_making("beside six threads that make others", &mut records);
        beside_making("beside six threads that make others, all processors busy", &mut |what| with_all_busy(&mut || records(what)));
        println!("{}", pipelines.kept());
    }

    /// How well [`in_order`] knows beforehand what a run will draw with: of all that was ever met (`TEQUILA_TEST_KEPT`: the folder of a run) it is told
    /// the first `TEQUILA_TEST_MET`, and has to have the others early.
    #[test]
    #[ignore = "needs the lists a run of the game kept"]
    fn what_is_drawn_with_next_stands_early_in_the_order() {
        let folder = std::path::PathBuf::from(std::env::var("TEQUILA_TEST_KEPT").unwrap_or_else(|_| r"WORK\Larp\cache-h5g\pipelines\pc".into()));
        let file = std::fs::read(folder.join(FILE)).expect("the list of a run");
        let met: Vec<Wanted> = Said::of(&file).met.into_iter().map(|(of, _)| of).collect();
        let mut all = Vec::new();
        for list in [crate::render::pack::tests::real().with_extension("pipelines"), folder.join("created.bin"), folder.join("../created-pipelines.bin")] {
            all.extend(created::pipelines(&list).unwrap_or_default());
        }
        let known = std::env::var("TEQUILA_TEST_MET").map_or(met.len() * 9 / 10, |n| n.parse().expect("a number")).min(met.len());
        let order = in_order(all, met[..known].to_vec());
        let mut kinds = [0usize; 5];
        order.iter().for_each(|(kind, _)| kinds[usize::from(*kind)] += 1);
        let at: HashMap<Name, (usize, u8)> = order.iter().enumerate().map(|(n, (kind, (p, quad)))| (name_of(p, *quad), (n, *kind))).collect();
        let (mut found, mut of_kind, mut nowhere) = (Vec::new(), [0usize; 5], 0);
        for (p, quad) in &met[known..] {
            match at.get(&name_of(p, *quad)) {
                Some(&(n, kind)) => {
                    found.push(n);
                    of_kind[usize::from(kind)] += 1;
                }
                None => nowhere += 1,
            }
        }
        found.sort_unstable();
        println!("{known} known of {}; the order has {}: {kinds:?} by kind", met.len(), order.len());
        println!("{} came later: {of_kind:?} by kind, {nowhere} not in it", met.len() - known);
        for most in [8_000, 12_000, 16_000, 24_000, 32_000, 48_000, 64_000, 100_000] {
            println!("  among the first {most:6}: {}", found.partition_point(|&n| n < most));
        }
    }

    /// The kinds of pipelines ([`kind`]) in the game's list, and how many of each were drawn with, whole and with the quad mask (`TEQUILA_TEST_KEPT`).
    #[test]
    #[ignore = "needs the lists a run of the game kept"]
    fn what_fades_by_kind() {
        let folder = std::path::PathBuf::from(std::env::var("TEQUILA_TEST_KEPT").expect("the folder of a run"));
        let file = std::fs::read(folder.join(FILE)).expect("the list of a run");
        let real = crate::render::pack::tests::real();
        let pack = crate::render::pack::Pack::open(&real).unwrap();
        let mut kinds = HashMap::<_, [usize; 5]>::new();
        for p in created::pipelines(&real.with_extension("pipelines")).unwrap() {
            let Some(k) = kind(&p) else { continue };
            let n = kinds.entry(k).or_default();
            n[0] += 1;
            n[1] += usize::from(p.pixel.is_none_or(|h| pack.has(h, crate::render::desc::Stage::Quad)));
            n[2] += usize::from(p.graphics.as_ref().is_some_and(|g| g.samples.Count == 4));
        }
        for ((p, quad), _) in Said::of(&file).met {
            if let Some(k) = kind(&p) {
                kinds.entry(k).or_default()[3 + usize::from(quad)] += 1;
            }
        }
        let mut kinds: Vec<_> = kinds.into_iter().collect();
        kinds.sort_by_key(|(_, n)| std::cmp::Reverse((n[4], n[0])));
        println!("(mesh, pixel, targets, depth): listed, with a program for the mask, of four samples, drawn whole, drawn with the mask");
        kinds.iter().for_each(|(k, n)| println!("{k:?}: {n:?}"));
    }

    #[test]
    fn what_others_drew_with_is_found_by_its_name() {
        let all = [compute(7), pair(1, 2), pair(3, 4)].map(|w| of(&w));
        let named = [(&all[2], true), (&all[0], false), (&all[1], false), (&of(&pair(8, 9)), false)];
        let names: Vec<u8> = named.iter().flat_map(|(p, quad)| name_of(p, *quad).to_le_bytes()).collect();
        assert_eq!(hashes(&often(&names, &all, &[])), [(3, 4, true), (7, 0, false), (1, 2, false)]);
        // (What this PC has drawn with itself is known already, in that form.)
        assert_eq!(hashes(&often(&names, &all, &[(all[0].clone(), false), (all[2].clone(), false)])), [(3, 4, true), (1, 2, false)]);
        let own: HashSet<_> = OFTEN.as_chunks::<16>().0.iter().collect();
        assert!(OFTEN.len().is_multiple_of(16) && own.len() == OFTEN.len() / 16 && own.len() > 3000);
    }

    /// What the classic version calls a pipeline in its lists (`crates/larp-gpu/src/pipeline/make.rs`, `key_of`; `host.rs`, `describe`).
    /// (Its list has the programs in the engine's order, which is one of two.)
    fn classic(p: &Pipeline, pixel_first: bool) -> String {
        use windows::Win32::Graphics::Direct3D12::*;
        let mut sum = blake3::Hasher::new();
        let mut programs = [("compute", p.compute), ("vertex", p.vertex), ("mesh", p.mesh), ("pixel", p.pixel)];
        if pixel_first {
            programs.reverse();
        }
        for (stage, hash) in programs {
            hash.iter().for_each(|h| _ = sum.update(stage.as_bytes()).update(format!("{h:016x}").as_bytes()));
        }
        if let Some(g) = &p.graphics {
            let d = &g.depth;
            let depth = D3D12_DEPTH_STENCIL_DESC {
                DepthEnable: d.DepthEnable,
                DepthWriteMask: d.DepthWriteMask,
                DepthFunc: d.DepthFunc,
                StencilEnable: d.StencilEnable,
                StencilReadMask: d.StencilReadMask,
                StencilWriteMask: d.StencilWriteMask,
                FrontFace: d.FrontFace,
                BackFace: d.BackFace,
            };
            let bias = g.rasterizer.DepthBias;
            let rasterizer = D3D12_RASTERIZER_DESC { DepthBias: if g.depth_format.0 == 118 { bias.saturating_mul(256) } else { bias }, ..g.rasterizer };
            let bounds = if d.DepthBoundsTestEnable.as_bool() { " depth-bounds" } else { "" };
            let input = |i: &crate::render::desc::Input| {
                let name = std::ffi::CStr::from_bytes_until_nul(&i.name).unwrap();
                format!("{name:?} {} {} {} {} {} {}", i.index, i.format.0, i.slot, i.offset, i32::from(i.per_instance), i.step)
            };
            let inputs: Vec<String> = g.inputs.iter().map(input).collect();
            let text = format!(
                "{:?} {} {rasterizer:?} {depth:?}{bounds} {inputs:?} {} {} {:?} {} {:?}",
                g.blend, g.sample_mask, g.strip_cut.0, g.topology, g.targets, g.depth_format.0, g.samples
            );
            sum.update(text.as_bytes());
        }
        sum.finalize().to_hex()[..32].to_owned()
    }

    /// `TEQUILA_TEST_CLASSIC`: a folder of the classic version's lists (`created-pipelines.bin`, `drawn-pipelines.txt`, `drawn-runs.txt`), `TEQUILA_TEST_KEPT`:
    /// one of this renderer's (`drawn.bin`); several of either with `;` between. What they and the list so far have goes into the list.
    #[test]
    #[ignore = "writes a file of the source, from the lists runs of the game kept"]
    fn what_was_drawn_with_is_written_down_for_others() {
        let folders = |name: &str| std::env::var(name).unwrap_or_default().split(';').filter(|f| !f.is_empty()).map(std::path::PathBuf::from).collect::<Vec<_>>();
        let mut times = HashMap::<Name, (usize, usize)>::new();
        for folder in folders("TEQUILA_TEST_CLASSIC") {
            let read = |file: &str| std::fs::read_to_string(folder.join(file)).unwrap_or_default();
            // (In how many runs each was drawn with; the older list says only that it was.)
            let mut drawn = HashMap::<String, usize>::new();
            read("drawn-pipelines.txt").lines().for_each(|l| _ = drawn.entry(l.trim().to_owned()).or_default());
            read("drawn-runs.txt").lines().filter_map(|l| l.split_once(' ')).for_each(|(key, _)| *drawn.entry(key.to_owned()).or_default() += 1);
            let (all, mut found) = (drawn.len(), 0);
            for p in created::pipelines(&folder.join("created-pipelines.bin")).expect("the classic version's list") {
                let whole = [false, true].map(|first| classic(&p, first));
                let masked = whole.each_ref().map(|key| blake3::hash(format!("{key} quad mask").as_bytes()).to_hex()[..32].to_owned());
                for (key, quad) in whole.map(|key| (key, false)).into_iter().chain(masked.map(|key| (key, true))) {
                    if let Some(runs) = drawn.remove(&key) {
                        found += 1;
                        times.entry(name_of(&p, quad)).or_default().0 += runs + 1;
                    }
                }
            }
            println!("{found} of {all} that {} names are found", folder.display());
        }
        for folder in folders("TEQUILA_TEST_KEPT") {
            let have = std::fs::read(folder.join(FILE)).expect("the list of a run");
            let said = Said::of(&have);
            println!("{} in {}", said.met.len(), folder.display());
            said.met.iter().for_each(|((p, quad), _)| times.entry(name_of(p, *quad)).or_default().0 += 1);
        }
        for (i, name) in OFTEN.as_chunks::<16>().0.iter().enumerate() {
            times.entry(Name::from_le_bytes(*name)).or_default().1 = OFTEN.len() - i;
        }
        let mut names: Vec<_> = times.into_iter().collect();
        names.sort_unstable_by_key(|(name, (runs, before))| (std::cmp::Reverse((*runs, *before)), *name));
        let bytes: Vec<u8> = names.iter().flat_map(|(n, _)| n.to_le_bytes()).collect();
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/src/often.bin"), bytes).unwrap();
        println!("{} names", names.len());
    }

    /// How much of the preparation the compute programs are, and what the list of what is often drawn with finds.
    #[test]
    #[ignore = "needs the pack and its list"]
    fn what_comes_first_before_play() {
        let gpu = crate::render::testgpu::Gpu::get().expect("a card");
        let real = crate::render::pack::tests::real();
        let pack = std::sync::Arc::new(crate::render::pack::Pack::open(&real).unwrap());
        let pipelines = Pipelines::new(&gpu.device, pack.clone(), 0).unwrap();
        let all = created::pipelines(&real.with_extension("pipelines")).unwrap();
        let found = often(OFTEN, &all, &[]);
        let quads = found.iter().filter(|(_, quad)| *quad).count();
        println!("{} of the {} often drawn with are found, {quads} of them with the mask, {} of compute", found.len(), OFTEN.len() / 16, found.iter().filter(|(p, _)| p.compute.is_some()).count());
        let work = |all: &mut dyn Iterator<Item = &Pipeline>| all.fold((0, 0u64), |(n, ms), p| (n + 1, ms + u64::from(pipelines.work(p))));
        println!("compute programs of the pack: {:?} (how many, ms of a thread)", work(&mut crate::render::prepare::alone(&pack).iter()));
        println!("of the engine's list: {:?}; often: {:?}", work(&mut all.iter().filter(|p| p.compute.is_some())), work(&mut found.iter().map(|(p, _)| p).filter(|p| p.compute.is_some())));
        let mut kinds: HashMap<_, usize> = HashMap::new();
        found.iter().filter(|(p, quad)| *quad && !may_fade(p)).for_each(|(p, _)| *kinds.entry(kind(p)).or_default() += 1);
        println!("fades, but is not known as the world's: {kinds:?}");
        for (what, first) in [("alone", Vec::new()), ("with those often drawn with", found.clone())] {
            let order = in_order(all.clone(), first);
            println!("a first start prepares, {what}: {} forms, {} with the mask", order.len(), order.iter().filter(|(_, (_, quad))| *quad).count());
        }
        let mut seen = HashSet::new();
        println!("all pairs of programs: {:?}", work(&mut all.iter().filter(|p| seen.insert([p.compute, p.mesh, p.vertex, p.pixel]))));
    }

    #[test]
    fn what_was_drawn_with_is_known_the_next_time() {
        let at = folder("drawn");
        let (drawn, before) = Drawn::open(&at).expect("a list");
        assert!(before.is_empty() && drawn.len() == 0);
        for (words, quad) in [(compute(7), false), (pair(1, 2), false), (pair(1, 2), true), (compute(7), false)] {
            drawn.note(&of(&words), quad, &words);
        }
        assert_eq!(drawn.len(), 3);
        drop(drawn);
        let all = [(7, 0, false), (1, 2, false), (1, 2, true)];
        let (drawn, before) = Drawn::open(&at).expect("a list");
        assert_eq!(hashes(&before), all);
        // What is known is not written again.
        drawn.note(&of(&compute(7)), false, &compute(7));
        drop(drawn);
        let path = at.join(FILE);
        let len = std::fs::metadata(&path).unwrap().len();
        // Killed while it wrote the last one: the others stay, and what comes goes behind them.
        OpenOptions::new().write(true).open(&path).unwrap().set_len(len - 1).unwrap();
        let (drawn, before) = Drawn::open(&at).expect("a list");
        assert_eq!(hashes(&before), all[..2]);
        drawn.note(&of(&pair(1, 2)), true, &pair(1, 2));
        drop(drawn);
        assert_eq!((hashes(&Drawn::open(&at).expect("a list").1), std::fs::metadata(&path).unwrap().len()), (all.to_vec(), len));
        // Something else under its name begins anew.
        std::fs::write(&path, b"something else").unwrap();
        assert!(Drawn::open(&at).expect("a list").1.is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), TAG);
        let _ = std::fs::remove_dir_all(&at);
    }

    #[test]
    fn saturated_history_retries_when_space_returns() {
        let (tx, rx) = sync_channel(1);
        let d = Drawn { known: Mutex::default(), pending: Some(tx), writer: None };
        for hash in [1, 2] {
            let words = compute(hash);
            d.note(&of(&words), false, &words);
        }
        assert_eq!(d.len(), 1);
        assert_eq!(rx.try_recv().unwrap().0, compute(1));
        d.note(&of(&compute(2)), false, &compute(2));
        assert_eq!(rx.try_recv().unwrap().0, compute(2));
        assert_eq!(d.len(), 2);
    }

    #[test]
    fn concurrent_first_uses_are_written_once_and_drained_before_reopening() {
        let at = folder("drawn-parallel");
        let (drawn, _) = Drawn::open(&at).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for hash in 1..=128 {
                        let words = compute(hash);
                        drawn.note(&of(&words), false, &words);
                    }
                });
            }
        });
        let latest = [128, 1, 64].map(|hash| name_of(&of(&compute(hash)), false));
        drawn.lately(&latest);
        drop(drawn);
        let bytes = std::fs::read(at.join(FILE)).unwrap();
        let said = Said::of(&bytes);
        assert_eq!(said.whole, bytes.len());
        assert_eq!(said.met.len(), 128);
        assert_eq!(said.lists, [(128, vec![127, 0, 63])]);
        assert_eq!(bytes.len(), TAG.len() + 128 * (BEFORE + compute(1).len()) + BEFORE + NAMES.len() + 16 * latest.len());
        let _ = std::fs::remove_dir_all(&at);
    }

    #[test]
    fn what_was_drawn_with_last_comes_first() {
        let at = folder("lately");
        let names = |all: &[u64]| all.iter().map(|&h| name_of(&of(&compute(h)), false)).collect::<Vec<_>>();
        let open = || {
            let (drawn, all) = Drawn::open(&at).expect("a list");
            (drawn, all.iter().map(|(p, _)| p.compute.unwrap()).collect::<Vec<_>>())
        };
        let note = |d: &Drawn, all: &[u64]| all.iter().for_each(|&h| d.note(&of(&compute(h)), false, &compute(h)));
        let (drawn, _) = open();
        note(&drawn, &[1, 2, 3, 4, 5]);
        drawn.lately(&[]);
        drawn.lately(&names(&[5, 2]));
        note(&drawn, &[6]);
        // (Nobody described 99.)
        drawn.lately(&names(&[3, 99, 6]));
        note(&drawn, &[7]);
        drop(drawn);
        let path = at.join(FILE);
        let have = std::fs::read(&path).unwrap();
        assert_eq!(open().1, [3, 6, 7, 5, 2, 1, 4]);
        assert_eq!(std::fs::read(&path).unwrap(), have, "nothing was to be done");
        // A version that knows no lists reads each record as a description, and passes over what is none.
        let (mut rest, mut kinds) = (&have[TAG.len()..], Vec::new());
        while let Some((words, kind)) = one(rest) {
            rest = &rest[BEFORE + words.len()..];
            kinds.push((kind, created::pipeline(words).is_ok()));
        }
        assert!(rest.is_empty() && kinds.iter().all(|(kind, reads)| (*kind != USED) == *reads), "{kinds:?}");
        // Too much of lists: the file is written anew in the order they say. What was met then and not drawn with since goes behind.
        let (drawn, _) = open();
        drawn.lately(&vec![names(&[3])[0]; LISTS / 16 + 1]);
        drop(drawn);
        assert!(std::fs::metadata(&path).unwrap().len() > LISTS as u64);
        let order = [3, 6, 5, 2, 1, 4, 7];
        let (drawn, all) = open();
        assert_eq!(all, order);
        assert!(std::fs::metadata(&path).unwrap().len() < 1000 && !path.with_extension("new").exists());
        note(&drawn, &[8, 3]);
        drop(drawn);
        assert_eq!(open().1, [&order[..], &[8]].concat());
        let _ = std::fs::remove_dir_all(&at);
    }

    #[test]
    fn what_is_near_to_what_was_drawn_with_is_compiled_first() {
        let all = [pair(8, 9), pair(1, 9), compute(7), pair(1, 4), pair(1, 2), pair(3, 4)].map(|w| of(&w));
        let drawn = vec![(of(&pair(1, 2)), true), (of(&pair(3, 4)), false)];
        // (In one form drawn with, in the other not yet.)
        let whole = [(1, 2, true), (3, 4, false), (1, 4, false), (1, 2, false), (1, 9, false), (8, 9, false), (7, 0, false)];
        // One faded, so all of its kind may; a compute program draws nothing.
        let masked = [(3, 4, true), (1, 4, true), (1, 9, true), (8, 9, true)];
        let came = in_order(all.to_vec(), drawn);
        assert!(came.is_sorted_by_key(|(when, _)| *when));
        let hashes = |came: Vec<(u8, Wanted)>| hashes(&came.into_iter().map(|(_, of)| of).collect::<Vec<_>>());
        assert_eq!(hashes(came), [&whole[..], &masked].concat());
        // Nothing did, or only what draws into something else.
        assert_eq!(hashes(in_order(vec![of(&pair(1, 2))], Vec::new())), [(1, 2, false)]);
        let mut other = of(&pair(3, 4));
        other.graphics.as_mut().unwrap().depth_format.0 = 20;
        assert_eq!(hashes(in_order(vec![of(&pair(1, 2))], vec![(other, true)])), [(3, 4, true), (1, 2, false)]);
        // The world's fade in a first start, too.
        let mut world = of(&pair(5, 6));
        let g = world.graphics.as_mut().unwrap();
        g.targets.NumRenderTargets = 3;
        g.targets.RTFormats[..3].iter_mut().zip(WORLD[2]).for_each(|(to, f)| to.0 = *f);
        g.depth_format.0 = WORLD_DEPTH;
        assert_eq!(hashes(in_order(vec![of(&pair(1, 2)), world], Vec::new())), [(1, 2, false), (5, 6, false), (5, 6, true)]);
    }
}
