//! The approved list: one JSON file naming each plug-in the owner approved, signed with his key (the updater's
//! minisign key, kept on his PC in %USERPROFILE%\.tauri; never in CI or a repository). Its public key is compiled
//! into aLogs (tauri.conf.json's updater pubkey). aLogs installs nothing that isn't on it and nothing whose download
//! doesn't match its checksum.
//!
//! `approved.json`, and beside it `approved.json.sig` (base64 of the minisign signature, the form Tauri keeps its own
//! in), whose signed comment starts with [`COMMENT`]:
//!
//! ```json
//! {
//!   "format": 1,
//!   "issued": 1765400000,                  // unix seconds: aLogs never takes a list older than the one it has
//!   "plugins": [
//!     {"id": "sanctum", "name": "Sanctum Helper", "version": "1.0.0", "min_alogs": "0.1.40",
//!      "url": "https://.../sanctum-1.0.0.zip", "sha256": "<64 hex>", "size": 15900000}
//!   ]
//! }
//! ```
//!
//! `cargo xtask plugin-approve` writes and signs it.

use base64::Engine;
use serde::{Deserialize, Serialize};

/// The start of the signed comment of every approved list's signature: a signature of anything else the key signs (an
/// installer) is never taken for one.
pub const COMMENT: &str = "alogs-plugins-list";

/// The list format aLogs reads.
pub const FORMAT: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Approved {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub min_alogs: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApprovedList {
    pub format: u32,
    pub issued: u64,
    pub plugins: Vec<Approved>,
}

impl ApprovedList {
    pub fn get(&self, id: &str) -> Option<&Approved> {
        self.plugins.iter().find(|p| p.id == id)
    }

    /// The list as it is written and signed (pretty, one plug-in after another; the bytes are what's signed).
    pub fn to_text(&self) -> String {
        serde_json::to_string_pretty(self).expect("the list writes") + "\n"
    }
}

fn unwrap_b64(what: &str, wrapped: &str) -> Result<String, String> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(wrapped.trim()).map_err(|e| format!("{what} isn't base64 ({e})"))?;
    String::from_utf8(bytes).map_err(|_| format!("{what} isn't text inside"))
}

/// The list, if `signature` (approved.json.sig's text) is the owner's over exactly these bytes. `pubkey` is the key
/// as tauri.conf.json keeps it (base64 of minisign's public key file).
pub fn verify(list: &[u8], signature: &str, pubkey: &str) -> Result<ApprovedList, String> {
    let key = minisign_verify::PublicKey::decode(&unwrap_b64("the public key", pubkey)?).map_err(|e| format!("the public key: {e}"))?;
    let sig = minisign_verify::Signature::decode(&unwrap_b64("the signature", signature)?).map_err(|e| format!("the signature: {e}"))?;
    key.verify(list, &sig, false).map_err(|_| "the approved list's signature isn't the owner's".to_string())?;
    if !sig.trusted_comment().starts_with(COMMENT) {
        return Err("that signature isn't an approved list's".into());
    }
    let parsed: ApprovedList = serde_json::from_slice(list).map_err(|e| format!("the approved list: {e}"))?;
    if parsed.format != FORMAT {
        return Err(format!("the approved list's format {} isn't one this aLogs reads", parsed.format));
    }
    for p in &parsed.plugins {
        if p.sha256.len() != 64 || !p.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("{}: its sha256 isn't 64 hex digits", p.id));
        }
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A throwaway key, as Tauri keeps keys (base64 of minisign's files), and a signer like plugin-approve's.
    pub(crate) fn test_key() -> (minisign::SecretKey, String) {
        let pair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let public = base64::engine::general_purpose::STANDARD.encode(pair.pk.to_box().unwrap().to_string());
        (pair.sk, public)
    }

    pub(crate) fn sign(sk: &minisign::SecretKey, bytes: &[u8], comment: &str) -> String {
        let sig = minisign::sign(None, sk, std::io::Cursor::new(bytes), Some(comment), Some("test")).unwrap();
        base64::engine::general_purpose::STANDARD.encode(sig.to_string())
    }

    fn list() -> ApprovedList {
        ApprovedList { format: 1, issued: 1_765_400_000, plugins: vec![Approved {
            id: "sanctum".into(), name: "Sanctum Helper".into(), version: "1.0.0".into(), min_alogs: "0.1.40".into(),
            url: "https://example.invalid/sanctum-1.0.0.zip".into(), sha256: "ab".repeat(32), size: 10,
        }] }
    }

    #[test]
    fn a_signed_list_reads() {
        let (sk, public) = test_key();
        let text = list().to_text();
        let sig = sign(&sk, text.as_bytes(), &format!("{COMMENT}\tissued:1765400000"));
        assert_eq!(verify(text.as_bytes(), &sig, &public).unwrap(), list());
        // one byte changed: refused
        let changed = text.replace("1.0.0", "1.0.1");
        assert!(verify(changed.as_bytes(), &sig, &public).is_err());
        // another key's signature: refused
        let (other, _) = test_key();
        assert!(verify(text.as_bytes(), &sign(&other, text.as_bytes(), COMMENT), &public).is_err());
        // the owner's key over the same bytes, but not signed as a list (an installer's comment): refused
        assert!(verify(text.as_bytes(), &sign(&sk, text.as_bytes(), "timestamp:1\tfile:aLogs.exe"), &public).unwrap_err().contains("isn't an approved list's"));
    }

    #[test]
    fn a_list_that_isnt_signed_is_refused() {
        // a key that doesn't match: base64 of a minisign public key file and of a made-up signature
        let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
        let key = b64("untrusted comment: minisign public key\nRWTHzCX0X5Eud0cJ0CNHhdN4P1LD3e3hJ47rkr/k15WYvO9U9t3Xt8Zz\n");
        let list = br#"{"format": 1, "issued": 1, "plugins": []}"#;
        assert!(verify(list, &b64("nothing"), &key).is_err());
        assert!(verify(list, "%%%", &key).is_err());
    }
}
