//! Links assets/icon.ico into kbach-search.exe as its icon, so Explorer, the taskbar and the
//! installer's shortcuts show the logo. Std only: the .ico is rewritten as a compiled resource
//! (.res) file, which link.exe and lld-link both take as a plain input.

use std::{env, fs, path::Path};

fn main() {
    let ico_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/icon.ico");
    println!("cargo:rerun-if-changed={}", ico_path.display());
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let ico = fs::read(&ico_path).expect("read assets/icon.ico");
    let res = Path::new(&env::var("OUT_DIR").unwrap()).join("icon.res");
    fs::write(&res, icon_res(&ico)).expect("write icon.res");
    println!("cargo:rustc-link-arg-bins={}", res.display());
}

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

/// One RT_ICON per image in the .ico, then an RT_GROUP_ICON with id 1 that lists them. The group's
/// entries are the .ico's 16-byte entries with the trailing file offset swapped for the icon's id.
fn icon_res(ico: &[u8]) -> Vec<u8> {
    let u16_at = |i: usize| u16::from_le_bytes([ico[i], ico[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes(ico[i..i + 4].try_into().unwrap()) as usize;
    assert_eq!((u16_at(0), u16_at(2)), (0, 1), "assets/icon.ico is not an icon file");
    // A .res file opens with an empty resource record.
    let mut res = vec![0, 0, 0, 0, 32, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0];
    res.resize(32, 0);
    let mut group = ico[..6].to_vec();
    for n in 0..u16_at(4) {
        let entry = 6 + 16 * n as usize;
        let (len, offset) = (u32_at(entry + 8), u32_at(entry + 12));
        let id = n + 1;
        resource(&mut res, RT_ICON, id, 0x1010, &ico[offset..offset + len]);
        group.extend_from_slice(&ico[entry..entry + 12]);
        group.extend_from_slice(&id.to_le_bytes());
    }
    resource(&mut res, RT_GROUP_ICON, 1, 0x1030, &group);
    res
}

/// Appends one resource record with a numeric type and name, US English, padded to 4 bytes.
fn resource(res: &mut Vec<u8>, kind: u16, id: u16, memory_flags: u16, data: &[u8]) {
    res.extend_from_slice(&(data.len() as u32).to_le_bytes());
    res.extend_from_slice(&32u32.to_le_bytes());
    for word in [0xFFFF, kind, 0xFFFF, id] {
        res.extend_from_slice(&u16::to_le_bytes(word));
    }
    res.extend_from_slice(&0u32.to_le_bytes()); // data version
    res.extend_from_slice(&memory_flags.to_le_bytes());
    res.extend_from_slice(&0x0409u16.to_le_bytes());
    res.extend_from_slice(&[0; 8]); // version, characteristics
    res.extend_from_slice(data);
    res.resize(res.len().next_multiple_of(4), 0);
}
