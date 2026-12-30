//! Exe resources without windres/rc.exe: writes a small COFF object with a `.rsrc` section holding
//! the icon, version info and manifest, and links it in.

use std::{env, fs, path::PathBuf};

const LANG: u32 = 0x0409;

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
    <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
  </application></compatibility>
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    <activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
  </windowsSettings></application>
</assembly>
"#;

struct Resource {
    kind: u32,
    id: u32,
    data: Vec<u8>,
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/tldwarden.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let machine = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => (0x8664u16, 3u16),
        Ok("aarch64") => (0xAA64, 2),
        _ => return,
    };
    let ico = fs::read("assets/tldwarden.ico").expect("cannot read the icon");
    let mut resources = icons(&ico);
    resources.push(Resource {
        kind: 16,
        id: 1,
        data: version_info(),
    });
    resources.push(Resource {
        kind: 24,
        id: 1,
        data: MANIFEST.as_bytes().to_vec(),
    });
    resources.sort_by_key(|r| (r.kind, r.id));
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("resources.o");
    fs::write(&out, coff(machine, &resources)).expect("cannot write the resource object");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn put16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// Splits the `.ico` file into RT_ICON entries and one RT_GROUP_ICON directory.
fn icons(ico: &[u8]) -> Vec<Resource> {
    let count = u16_at(ico, 4);
    let mut group = ico[..6].to_vec();
    let mut resources = Vec::new();
    for i in 0..count {
        let entry = &ico[6 + 16 * i as usize..][..16];
        let (len, offset) = (u32_at(entry, 8) as usize, u32_at(entry, 12) as usize);
        group.extend_from_slice(&entry[..12]);
        put16(&mut group, i + 1);
        resources.push(Resource {
            kind: 3,
            id: u32::from(i) + 1,
            data: ico[offset..offset + len].to_vec(),
        });
    }
    resources.push(Resource {
        kind: 14,
        id: 1,
        data: group,
    });
    resources
}

fn wide(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn pad(out: &mut Vec<u8>, to: usize) {
    out.resize(out.len().next_multiple_of(to), 0);
}

/// One node of the VS_VERSIONINFO tree.
fn block(key: &str, text: bool, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0, 0];
    put16(
        &mut out,
        if text {
            value.len() as u16 / 2
        } else {
            value.len() as u16
        },
    );
    put16(&mut out, u16::from(text));
    out.extend(wide(key));
    pad(&mut out, 4);
    out.extend_from_slice(value);
    for child in children {
        pad(&mut out, 4);
        out.extend_from_slice(child);
    }
    let len = out.len() as u16;
    out[..2].copy_from_slice(&len.to_le_bytes());
    out
}

fn version_info() -> Vec<u8> {
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let part = |name: &str| env::var(name).unwrap().parse::<u32>().unwrap_or(0);
    let high = part("CARGO_PKG_VERSION_MAJOR") << 16 | part("CARGO_PKG_VERSION_MINOR");
    let low = part("CARGO_PKG_VERSION_PATCH") << 16;
    let mut fixed = Vec::new();
    for v in [
        0xFEEF_04BD,
        0x1_0000,
        high,
        low,
        high,
        low,
        0x3F,
        0,
        0x4_0004,
        1,
        0,
        0,
        0,
    ] {
        put32(&mut fixed, v);
    }
    let strings: Vec<_> = [
        ("FileDescription", "Tldwarden"),
        ("FileVersion", &version),
        ("InternalName", "tldwarden"),
        ("OriginalFilename", "tldwarden.exe"),
        ("ProductName", "Tldwarden"),
        ("ProductVersion", &version),
    ]
    .iter()
    .map(|(k, v)| block(k, true, &wide(v), &[]))
    .collect();
    let table = block("040904B0", true, &[], &strings);
    let translation = block("Translation", false, &[0x09, 0x04, 0xB0, 0x04], &[]);
    block(
        "VS_VERSION_INFO",
        false,
        &fixed,
        &[
            block("StringFileInfo", true, &[], &[table]),
            block("VarFileInfo", true, &[], &[translation]),
        ],
    )
}

/// Three level resource directory (type, name, language) plus data; relocations fix up the data
/// addresses.
fn coff((machine, relocation): (u16, u16), resources: &[Resource]) -> Vec<u8> {
    let mut kinds: Vec<(u32, Vec<usize>)> = Vec::new();
    for (i, r) in resources.iter().enumerate() {
        match kinds.last_mut() {
            Some((kind, items)) if *kind == r.kind => items.push(i),
            _ => kinds.push((r.kind, vec![i])),
        }
    }
    let dir = |entries: usize| 16 + 8 * entries;
    let n = resources.len();
    let names_at = dir(kinds.len());
    let langs_at = names_at
        + kinds
            .iter()
            .map(|(_, items)| dir(items.len()))
            .sum::<usize>();
    let entries_at = langs_at + n * dir(1);
    let data_at = entries_at + n * 16;

    let header = |out: &mut Vec<u8>, entries: usize| {
        out.extend_from_slice(&[0; 14]);
        put16(out, entries as u16);
    };
    const SUBDIR: u32 = 0x8000_0000;
    let mut section = Vec::new();
    header(&mut section, kinds.len());
    let mut at = names_at;
    for (kind, items) in &kinds {
        put32(&mut section, *kind);
        put32(&mut section, at as u32 | SUBDIR);
        at += dir(items.len());
    }
    for (_, items) in &kinds {
        header(&mut section, items.len());
        for &i in items {
            put32(&mut section, resources[i].id);
            put32(&mut section, (langs_at + i * dir(1)) as u32 | SUBDIR);
        }
    }
    for i in 0..n {
        header(&mut section, 1);
        put32(&mut section, LANG);
        put32(&mut section, (entries_at + i * 16) as u32);
    }
    let mut data = Vec::new();
    for r in resources {
        put32(&mut section, (data_at + data.len()) as u32);
        put32(&mut section, r.data.len() as u32);
        put32(&mut section, 0);
        put32(&mut section, 0);
        data.extend_from_slice(&r.data);
        pad(&mut data, 8);
    }
    section.append(&mut data);

    let raw_at = 20 + 40;
    let relocations_at = raw_at + section.len();
    let symbols_at = relocations_at + n * 10;
    let mut out = Vec::new();
    put16(&mut out, machine);
    put16(&mut out, 1);
    put32(&mut out, 0);
    put32(&mut out, symbols_at as u32);
    put32(&mut out, 1);
    put32(&mut out, 0);
    out.extend_from_slice(b".rsrc\0\0\0");
    for v in [
        0,
        0,
        section.len() as u32,
        raw_at as u32,
        relocations_at as u32,
        0,
    ] {
        put32(&mut out, v);
    }
    put16(&mut out, n as u16);
    put16(&mut out, 0);
    put32(&mut out, 0x4030_0040);
    out.append(&mut section);
    for i in 0..n {
        put32(&mut out, (entries_at + i * 16) as u32);
        put32(&mut out, 0);
        put16(&mut out, relocation);
    }
    out.extend_from_slice(b".rsrc\0\0\0");
    put32(&mut out, 0);
    put16(&mut out, 1);
    put16(&mut out, 0);
    out.extend_from_slice(&[3, 0]);
    put32(&mut out, 4);
    out
}
