//! First launch of a packaged Windows launcher. Keep the receipt out of the
//! portable profile, exports, release directory and the game's own settings.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::Path;

const AGREEMENT: &str = "I agree to the Microsoft license terms for the components listed above.";
const AGILITY: &str = include_str!("../../../packaging/runtimes.json");
const STORAGE: &str = include_str!("../../../packaging/directstorage.json");

#[derive(Serialize)]
pub struct Document {
    title: &'static str,
    text: String,
}

#[derive(Serialize)]
pub struct Review {
    documents: Vec<Document>,
    agreement: &'static str,
    revision: String,
}

pub fn allows(command: &str, ready: bool) -> bool {
    ready || command == "runtime_terms"
}

fn document(play: &Path, title: &'static str, relative: &str, manifest: &str, key: &str) -> Result<Document> {
    let pins: serde_json::Value = serde_json::from_str(manifest)?;
    let expected = pins[key].as_str().context("Missing runtime license checksum")?;
    let path = play.join(relative);
    let error = || format!("Please extract the original Play/{relative} from the Windows ZIP and reopen Cuba Libre.");
    ensure!(fs::metadata(&path).with_context(error)?.len() <= 512 * 1024, "{}", error());
    let bytes = fs::read(&path).with_context(error)?;
    ensure!(format!("{:x}", Sha256::digest(&bytes)) == expected, "{}", error());
    Ok(Document { title, text: String::from_utf8(bytes).with_context(error)? })
}

pub fn load(play: &Path) -> Result<Review> {
    let mut documents = vec![document(
        play, "DirectX 12 Agility SDK", "D3D12/LICENSE.txt", AGILITY, "D3D12/LICENSE.txt",
    )?];
    // The Windows packaging script can omit the entire optional DirectStorage set.
    // The user's Fast-Stream on/off setting never determines which terms apply.
    if play.join("native/DirectStorage").try_exists()? {
        documents.push(document(
            play, "DirectStorage", "native/DirectStorage/LICENSE.txt", STORAGE, "LICENSE.txt",
        )?);
    }
    Review::new(documents)
}

impl Review {
    fn new(documents: Vec<Document>) -> Result<Self> {
        let bytes = serde_json::to_vec(&("Cuba Libre runtime terms v1", AGREEMENT, &documents))?;
        let revision = format!("{:x}", Sha256::digest(bytes));
        Ok(Self { documents, agreement: AGREEMENT, revision })
    }

    /// Recompute the review from disk on each call. The UI can confirm only the
    /// exact set it displayed. A status query alone never writes a receipt.
    pub fn admitted(&self, dir: &Path, accepted: Option<&str>) -> Result<bool> {
        let receipt = dir.join(format!("{}.txt", self.revision));
        let content = format!("{}\nSHA-256 {}\n", self.agreement, self.revision);
        if let Some(revision) = accepted {
            ensure!(revision == self.revision, "The terms changed. Reopen Cuba Libre to review them.");
            fs::create_dir_all(dir).context("Cannot create the local runtime terms folder")?;
            let mut temp = tempfile::NamedTempFile::new_in(dir)?;
            temp.write_all(content.as_bytes())?;
            temp.as_file().sync_all()?;
            temp.persist(&receipt).context("Cannot save the agreement for this Windows account")?;
        }
        match fs::read(&receipt) {
            Ok(bytes) => Ok(bytes == content.as_bytes()),
            Err(e) if e.kind() == ErrorKind::NotFound && accepted.is_none() => Ok(false),
            Err(e) => Err(e).context("Cannot read the agreement for this Windows account"),
        }
    }
}

#[cfg(test)]
mod public_install_terms {
    use super::*;

    fn sample(storage: bool) -> Review {
        let mut docs = vec![Document { title: "Test A", text: "Sample A".into() }];
        if storage {
            docs.push(Document { title: "Test B", text: "Sample B".into() });
        }
        Review::new(docs).unwrap()
    }

    #[test]
    fn only_terms_before_startup() {
        assert!(allows("runtime_terms", false));
        for name in ["bootstrap", "start_process", "install_runtimes", "import_saves", "future_command"] {
            assert!(!allows(name, false));
            assert!(allows(name, true));
        }
    }

    #[test]
    fn reading_or_declining_does_not_create_receipt() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("new");
        let review = sample(true);
        assert!(!review.admitted(&dir, None).unwrap());
        assert!(!review.admitted(&dir, None).unwrap());
        assert!(review.admitted(&dir, Some("")).is_err());
        assert!(!dir.exists());
    }

    #[test]
    fn exact_user_and_version_only() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("user-a");
        let review = sample(true);
        assert!(review.admitted(&dir, Some(&review.revision)).unwrap());
        assert!(sample(true).admitted(&dir, None).unwrap());
        assert!(!review.admitted(&temp.path().join("user-b"), None).unwrap());
        assert!(!sample(false).admitted(&dir, None).unwrap());
        let newer = Review::new(vec![Document { title: "Test A", text: "Revised".into() }]).unwrap();
        assert_ne!(sample(false).revision, newer.revision);
        assert!(newer.admitted(&dir, Some(&review.revision)).is_err());
        assert!(!newer.admitted(&dir, None).unwrap());
    }

    #[test]
    fn invalid_receipt_requires_fresh_agreement() {
        let temp = tempfile::tempdir().unwrap();
        let review = sample(true);
        let receipt = temp.path().join(format!("{}.txt", review.revision));
        fs::write(&receipt, b"incomplete").unwrap();
        assert!(!review.admitted(temp.path(), None).unwrap());
        assert!(review.admitted(temp.path(), Some(&review.revision)).unwrap());
        assert!(review.admitted(&receipt, Some(&review.revision)).is_err());
    }

    #[test]
    fn only_pinned_text_can_be_displayed() {
        let temp = tempfile::tempdir().unwrap();
        let read = || document(temp.path(), "Sample", "test.txt",
            r#"{"test.txt":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}"#, "test.txt");
        assert!(read().is_err());
        fs::write(temp.path().join("test.txt"), "abc").unwrap();
        assert_eq!(read().unwrap().text, "abc");
        fs::write(temp.path().join("test.txt"), "abcd").unwrap();
        assert!(read().is_err());
        assert!(load(temp.path()).is_err());
    }
}
