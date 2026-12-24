//! Optional decryption of the encrypted start of a Unity bundle.
use aes::cipher::{KeyIvInit, StreamCipher};
use sha2::{Digest, Sha256};
use sirius_asset_core::Error;
use sirius_asset_files::path::is_bundle_path;
use std::path::Path;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

pub(crate) struct BundleKey {
    key: [u8; 16],
    seed: [u8; 8],
}
impl BundleKey {
    pub(crate) fn from_hex(key: &str, seed: &str) -> Result<Self, Error> {
        let mut result = Self {
            key: [0; 16],
            seed: [0; 8],
        };
        hex::decode_to_slice(key, &mut result.key).map_err(|_| Error::Secret)?;
        hex::decode_to_slice(seed, &mut result.seed).map_err(|_| Error::Secret)?;
        Ok(result)
    }
    pub(crate) fn decrypt_prefix(
        &self,
        bytes: &mut [u8],
        original_basename: &str,
    ) -> Result<(), Error> {
        if !is_bundle_path(original_basename) || original_basename.contains('/') {
            return Err(Error::AssetPath);
        }
        if bytes.starts_with(b"UnityFS\0") {
            return Ok(());
        }
        let mut digest = Sha256::new();
        digest.update(self.seed);
        digest.update(original_basename.as_bytes());
        let hash = digest.finalize();
        let mut counter = [0u8; 16];
        counter[..8].copy_from_slice(&hash[..8]);
        let mut cipher = ctr::Ctr64BE::<aes::Aes128>::new(&self.key.into(), &counter.into());
        let len = bytes.len().min(16384);
        cipher.apply_keystream(&mut bytes[..len]);
        if !bytes.starts_with(b"UnityFS\0") {
            return Err(Error::Bundle);
        }
        Ok(())
    }
    pub(crate) async fn decrypt_file(
        &self,
        path: &Path,
        original_basename: &str,
    ) -> Result<bool, Error> {
        let mut file = tokio::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .await
            .map_err(|_| Error::Io)?;
        let mut prefix = vec![0; 16384];
        let mut len = 0;
        while len < prefix.len() {
            let count = file.read(&mut prefix[len..]).await.map_err(|_| Error::Io)?;
            if count == 0 {
                break;
            }
            len += count;
        }
        prefix.truncate(len);
        let already_plain = prefix.starts_with(b"UnityFS\0");
        self.decrypt_prefix(&mut prefix, original_basename)?;
        if already_plain {
            return Ok(false);
        }
        file.seek(std::io::SeekFrom::Start(0))
            .await
            .map_err(|_| Error::Io)?;
        file.write_all(&prefix).await.map_err(|_| Error::Io)?;
        file.sync_all().await.map_err(|_| Error::Io)?;
        Ok(true)
    }
}
