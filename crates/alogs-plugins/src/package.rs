//! A plug-in's download: a zip of its folder, `plugin.json` at the top. Its sha256 is what the approved list names;
//! once unpacked, each file is checked against the zip (size and CRC-32 from the zip's own directory) whenever aLogs
//! is about to run it, so a copy changed after it was installed is refused too.

use crate::manifest::Manifest;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The largest download aLogs takes (Sanctum Helper with its map art is about 16 MB).
pub const MAX_SIZE: u64 = 200 * 1024 * 1024;

/// sha256 of a file, as 64 lower-case hex digits.
pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("{}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hex(&hash.finalize()))
}

pub fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn open(zip: &Path) -> Result<zip::ZipArchive<File>, String> {
    let file = File::open(zip).map_err(|e| format!("{}: {e}", zip.display()))?;
    zip::ZipArchive::new(file).map_err(|e| format!("{}: not a zip ({e})", zip.display()))
}

/// The plug-in description inside a download.
pub fn manifest_in(zip: &Path) -> Result<Manifest, String> {
    let mut archive = open(zip)?;
    let mut entry = archive.by_name("plugin.json").map_err(|_| format!("{}: no plugin.json at its top", zip.display()))?;
    let mut text = String::new();
    entry.read_to_string(&mut text).map_err(|e| format!("plugin.json: {e}"))?;
    Manifest::parse(&text)
}

/// Each file's place inside the folder (only names that stay inside it; anything else refuses the whole download).
fn entries(archive: &mut zip::ZipArchive<File>) -> Result<Vec<(usize, PathBuf, u64, u32, bool)>, String> {
    let mut out = Vec::new();
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i).map_err(|e| e.to_string())?;
        let name = entry.enclosed_name().ok_or_else(|| format!("{:?} would land outside the plug-in's folder", entry.name()))?;
        out.push((i, name, entry.size(), entry.crc32(), entry.is_dir()));
    }
    Ok(out)
}

/// Unpacks a download into `dest` (made empty first).
pub fn unpack(zip: &Path, dest: &Path) -> Result<(), String> {
    let mut archive = open(zip)?;
    let list = entries(&mut archive)?;
    if dest.exists() {
        std::fs::remove_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    }
    std::fs::create_dir_all(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut total = 0u64;
    for (i, name, size, _, dir) in list {
        let path = dest.join(&name);
        if dir {
            std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            continue;
        }
        total += size;
        if total > MAX_SIZE * 3 {
            return Err("the download unpacks to far more than any plug-in needs".into());
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let mut out = File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        std::io::copy(&mut entry, &mut out).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// Whether every file of the download is in `dir` as it came (size and CRC-32), and the folder's plugin.json is the
/// download's. Files the plug-in wrote beside them don't count; a missing or changed one does.
pub fn check_unpacked(zip: &Path, dir: &Path) -> Result<(), String> {
    let mut archive = open(zip)?;
    for (_, name, size, crc, is_dir) in entries(&mut archive)? {
        if is_dir {
            continue;
        }
        let path = dir.join(&name);
        let changed = || format!("{} changed since it was installed", name.display());
        let meta = std::fs::metadata(&path).map_err(|_| format!("{} is missing", name.display()))?;
        if meta.len() != size {
            return Err(changed());
        }
        let mut file = File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut hasher = crc32fast::Hasher::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = file.read(&mut buf).map_err(|e| format!("{}: {e}", path.display()))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        if hasher.finalize() != crc {
            return Err(changed());
        }
    }
    Ok(())
}

/// A plug-in's folder as a download (`cargo xtask plugin-pack`, and its makers' builds): every file under it, in
/// name order, plugin.json among them. Its plugin.json must pass [`Manifest::check_outside`].
pub fn pack(dir: &Path, out: &Path) -> Result<Manifest, String> {
    if out.starts_with(dir) {
        return Err(format!("{} is inside the folder it packs", out.display()));
    }
    let manifest = Manifest::parse(&std::fs::read_to_string(dir.join("plugin.json")).map_err(|e| format!("{}: {e}", dir.join("plugin.json").display()))?)?;
    manifest.check_outside()?;
    if let Some(exe) = &manifest.exe {
        if !dir.join(exe).is_file() {
            return Err(format!("its exe {exe} isn't in {}", dir.display()));
        }
    }
    let mut files = Vec::new();
    collect(dir, dir, &mut files)?;
    files.sort();
    let file = File::create(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());   // the same folder packs to the same bytes
    for rel in files {
        let name = rel.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("/");
        zip.start_file(name, options).map_err(|e| e.to_string())?;
        let bytes = std::fs::read(dir.join(&rel)).map_err(|e| format!("{}: {e}", rel.display()))?;
        zip.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(manifest)
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(root, &path, out)?;
        } else {
            out.push(path.strip_prefix(root).map_err(|e| e.to_string())?.to_path_buf());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("alogs-plugins-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/Assets")).unwrap();
        std::fs::write(dir.join("src/plugin.json"), r#"{"id": "demo", "name": "Demo", "version": "1.2.3", "page": "page.html",
            "settings": null, "icon": null, "needs": [], "notices": {}, "min_alogs": "0.1.40", "updates": "approved", "exe": "demo.exe"}"#).unwrap();
        std::fs::write(dir.join("src/demo.exe"), b"MZ not really").unwrap();
        std::fs::write(dir.join("src/page.html"), b"<p>hi</p>").unwrap();
        std::fs::write(dir.join("src/Assets/a.png"), b"art").unwrap();
        dir
    }

    #[test]
    fn pack_unpack_and_check() {
        let dir = folder("roundtrip");
        let zip = dir.join("demo.zip");
        let m = pack(&dir.join("src"), &zip).unwrap();
        assert_eq!(m.version.as_deref(), Some("1.2.3"));
        assert_eq!(manifest_in(&zip).unwrap(), m);
        let first = sha256_file(&zip).unwrap();
        pack(&dir.join("src"), &dir.join("again.zip")).unwrap();
        assert_eq!(sha256_file(&dir.join("again.zip")).unwrap(), first, "the same folder packs to the same bytes");

        let out = dir.join("installed");
        unpack(&zip, &out).unwrap();
        check_unpacked(&zip, &out).unwrap();
        std::fs::write(out.join("settings-the-plugin-wrote.json"), "{}").unwrap();
        check_unpacked(&zip, &out).expect("files of its own don't count");
        std::fs::write(out.join("demo.exe"), b"MZ not reallz").unwrap();
        assert!(check_unpacked(&zip, &out).unwrap_err().contains("changed"), "same size, other bytes");
        std::fs::remove_file(out.join("Assets/a.png")).unwrap();
        unpack(&zip, &out).unwrap();
        check_unpacked(&zip, &out).unwrap();
        std::fs::remove_file(out.join("Assets/a.png")).unwrap();
        assert!(check_unpacked(&zip, &out).unwrap_err().contains("missing"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_zip_reaching_outside_is_refused() {
        let dir = folder("slip");
        let zip_path = dir.join("bad.zip");
        let mut zip = zip::ZipWriter::new(File::create(&zip_path).unwrap());
        zip.start_file("../evil.exe", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"x").unwrap();
        zip.finish().unwrap();
        assert!(unpack(&zip_path, &dir.join("out")).is_err());
        assert!(!dir.join("evil.exe").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_with_a_bad_description_doesnt_pack() {
        let dir = folder("bad");
        std::fs::write(dir.join("src/plugin.json"), r#"{"id": "dps", "name": "x", "version": "1.0.0", "page": "p.html", "updates": "approved"}"#).unwrap();
        assert!(pack(&dir.join("src"), &dir.join("x.zip")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
