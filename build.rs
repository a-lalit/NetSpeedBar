use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;

fn push_res_entry(out: &mut Vec<u8>, res_type: u16, res_id: u16, data: &[u8]) {
    let data_len = u32::try_from(data.len()).expect("resource size fits in u32");
    out.extend_from_slice(&data_len.to_le_bytes()); // DataSize
    out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize (32 bytes)
    out.extend_from_slice(&0xFFFFu16.to_le_bytes()); // Type marker (ordinal)
    out.extend_from_slice(&res_type.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes()); // Name marker (ordinal)
    out.extend_from_slice(&res_id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&0x1030u16.to_le_bytes()); // MemoryFlags
    out.extend_from_slice(&0x0409u16.to_le_bytes()); // LanguageId (en-US)
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn build_icon_res(ico_bytes: &[u8]) -> Vec<u8> {
    assert!(ico_bytes.len() >= 6, "invalid ico header");
    let count = u16::from_le_bytes([ico_bytes[4], ico_bytes[5]]) as usize;
    assert!(ico_bytes.len() >= 6 + count * 16, "truncated ico directory");

    let mut res = Vec::with_capacity(ico_bytes.len() + 256);
    // 32-byte empty .res header
    res.extend_from_slice(&[
        0x00, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00, 0xFF, 0xFF, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00,
    ]);

    let mut group_data = Vec::with_capacity(6 + count * 14);
    group_data.extend_from_slice(&0u16.to_le_bytes()); // idReserved
    group_data.extend_from_slice(&1u16.to_le_bytes()); // idType = 1 (icon)
    let count_u16 = u16::try_from(count).expect("icon frame count fits in u16");
    group_data.extend_from_slice(&count_u16.to_le_bytes()); // idCount

    for i in 0..count {
        let entry_off = 6 + i * 16;
        let entry = &ico_bytes[entry_off..entry_off + 16];
        let bytes_in_res = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let img_offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        let img_end = img_offset + bytes_in_res;
        assert!(img_end <= ico_bytes.len(), "truncated ico frame data");

        let icon_id = u16::try_from(i + 1).expect("icon id fits in u16");
        push_res_entry(&mut res, 3, icon_id, &ico_bytes[img_offset..img_end]); // RT_ICON = 3

        group_data.extend_from_slice(&entry[0..12]);
        group_data.extend_from_slice(&icon_id.to_le_bytes());
    }

    push_res_entry(&mut res, 14, 1, &group_data); // RT_GROUP_ICON = 14
    res
}

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=assets/netspeedbar.ico");

    // Only emit MSVC manifest & .res linker flags when targeting Windows (ARM64 or x86_64).
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_path = PathBuf::from("app.manifest")
        .canonicalize()
        .expect("app.manifest must exist");
    let manifest_str = manifest_path
        .to_str()
        .expect("app.manifest path must be valid UTF-8");
    let clean_path = manifest_str.strip_prefix(r"\\?\").unwrap_or(manifest_str);

    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg=/MANIFESTINPUT:{clean_path}");

    let ico_bytes = fs::read("assets/netspeedbar.ico").expect("assets/netspeedbar.ico must exist");
    let res_bytes = build_icon_res(&ico_bytes);
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR must be set"));
    let res_path = out_dir.join("netspeedbar.res");
    let mut f = File::create(&res_path).expect("create netspeedbar.res");
    f.write_all(&res_bytes).expect("write netspeedbar.res");

    println!("cargo:rustc-link-arg={}", res_path.display());
}
