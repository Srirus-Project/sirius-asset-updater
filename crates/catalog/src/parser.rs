//! Bounded Addressables binary v2 location and dependency reader.
use crate::Content;
use serde::Serialize;
use sirius_asset_core::{provider::Provider, Error};
use std::collections::{BTreeMap, BTreeSet};
const NONE: u32 = u32::MAX;
const MASK: u32 = 0x3fff_ffff;
const DYNAMIC: u32 = 0x4000_0000;
const UNICODE: u32 = 0x8000_0000;
const MAX_LOCATIONS: usize = 100_000;
const MAX_LINKS: usize = 1_000_000;
const REQUEST_OPTIONS: &str =
    "UnityEngine.ResourceManagement.ResourceProviders.AssetBundleRequestOptions";
#[derive(Clone, Debug, Serialize)]
pub struct Location {
    pub id: u32,
    pub primary_key: String,
    pub internal_id: String,
    pub provider_id: String,
    pub dependencies: Vec<u32>,
    // Not part of the stored graph, like the keys of the catalog.
    #[serde(skip)]
    pub content: Option<Content>,
}
impl Location {
    /// The class of a location that is a file. Everything else is loaded out of such files.
    pub(crate) fn file_provider(&self) -> Option<Provider> {
        match self.provider_id.as_str() {
            "Fwk.Crypt.AssetBundleCryptProvider" => Some(Provider::EncryptedBundle),
            "UnityEngine.ResourceManagement.ResourceProviders.AssetBundleProvider" => {
                Some(Provider::UnityBundle)
            }
            "CriWare.Assets.CriResourceProvider" => Some(Provider::Cri),
            _ => None,
        }
    }
}
#[derive(Debug, Serialize)]
pub struct Catalog {
    pub locations: Vec<Location>,
    // Preserve the v1 location-graph serialization for existing receipts.
    #[serde(skip)]
    pub keys: BTreeMap<String, Vec<u32>>,
}
struct Reader<'a> {
    bytes: &'a [u8],
    string_budget: usize,
    /// Type descriptors seen so far, and whether they are [`REQUEST_OPTIONS`]. Rows share them.
    types: BTreeMap<u32, bool>,
}
impl Reader<'_> {
    fn bytes(&self, offset: usize, len: usize) -> Result<&[u8], Error> {
        self.bytes
            .get(offset..offset.checked_add(len).ok_or(Error::Catalog)?)
            .ok_or(Error::Catalog)
    }
    fn u32(&self, offset: usize) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(
            self.bytes(offset, 4)?
                .try_into()
                .map_err(|_| Error::Catalog)?,
        ))
    }
    fn array(&self, id: u32, stride: usize) -> Result<&[u8], Error> {
        if id == NONE {
            return Ok(&[]);
        }
        let offset = id as usize;
        let size = self.u32(offset.checked_sub(4).ok_or(Error::Catalog)?)? as usize;
        if !size.is_multiple_of(stride) || size / stride > MAX_LINKS {
            return Err(Error::Catalog);
        }
        self.bytes(offset, size)
    }
    fn plain_string(&mut self, id: u32) -> Result<String, Error> {
        if id == NONE {
            return Ok(String::new());
        }
        let offset = (id & MASK) as usize;
        let len = self.u32(offset.checked_sub(4).ok_or(Error::Catalog)?)? as usize;
        if len > 64 * 1024 {
            return Err(Error::Catalog);
        }
        self.string_budget = self.string_budget.checked_sub(len).ok_or(Error::Catalog)?;
        let bytes = self.bytes(offset, len)?;
        if id & UNICODE != 0 {
            if !len.is_multiple_of(2) {
                return Err(Error::Catalog);
            }
            let units: Vec<_> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect();
            String::from_utf16(&units).map_err(|_| Error::Catalog)
        } else {
            if !bytes.is_ascii() {
                return Err(Error::Catalog);
            }
            String::from_utf8(bytes.to_vec()).map_err(|_| Error::Catalog)
        }
    }
    fn string(&mut self, id: u32, separator: &str) -> Result<String, Error> {
        if id == NONE || id & DYNAMIC == 0 {
            return self.plain_string(id);
        }
        let mut seen = BTreeSet::new();
        let mut parts = Vec::new();
        let mut next = id;
        let mut len = 0;
        while next != NONE {
            let offset = next & MASK;
            if !seen.insert(offset) || seen.len() > 256 {
                return Err(Error::Catalog);
            }
            let part = self.plain_string(self.u32(offset as usize)?)?;
            len += part.len() + separator.len();
            if len > 64 * 1024 {
                return Err(Error::Catalog);
            }
            parts.push(part);
            next = self.u32(offset as usize + 4)?;
        }
        parts.reverse();
        Ok(parts.join(separator))
    }
    fn ids(&self, id: u32) -> Result<Vec<u32>, Error> {
        Ok(self
            .array(id, 4)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect())
    }
    /// The full name of the type of a serialized object, which is [type descriptor, data]. A type
    /// descriptor is [assembly, full name].
    fn type_name(&mut self, descriptor: u32) -> Result<String, Error> {
        self.string(self.u32(descriptor as usize + 4)?, ".")
    }
    /// The content that the data object of a file names. A row may also have no object, or one of
    /// another type.
    fn content(&mut self, object: u32) -> Result<Option<Content>, Error> {
        if object == NONE {
            return Ok(None);
        }
        let descriptor = self.u32(object as usize)?;
        let known = match self.types.get(&descriptor) {
            Some(known) => *known,
            None => {
                let known = self.type_name(descriptor)? == REQUEST_OPTIONS;
                self.types.insert(descriptor, known);
                known
            }
        };
        if !known {
            return Ok(None);
        }
        // [hash, bundle name, CRC, size, settings that many rows share]
        let data = self.u32(object as usize + 4)? as usize;
        let hash = self.u32(data)?;
        let (crc, bytes) = (self.u32(data + 8)?, self.u32(data + 12)?.into());
        if hash == NONE {
            return Ok(None);
        }
        let hash = self
            .bytes(hash as usize, 16)?
            .try_into()
            .map_err(|_| Error::Catalog)?;
        Ok(Some(Content { hash, crc, bytes }))
    }
}
impl Catalog {
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > 64 * 1024 * 1024 {
            return Err(Error::Size);
        }
        let mut r = Reader {
            bytes,
            string_budget: 64 * 1024 * 1024,
            types: BTreeMap::new(),
        };
        if r.u32(0)? != 0x0de38942 || r.u32(4)? != 2 {
            return Err(Error::Catalog);
        }
        let keys = r.array(r.u32(8)?, 8)?.to_vec();
        let mut key_index = BTreeMap::<String, Vec<u32>>::new();
        let mut pending = Vec::new();
        let mut links = 0;
        // Pairs of [object, locations].
        for key in keys.as_chunks::<4>().0.as_chunks::<2>().0 {
            let [object, ids] = key.map(u32::from_le_bytes);
            let ids = r.ids(ids)?;
            links += ids.len();
            if links > MAX_LINKS {
                return Err(Error::Catalog);
            }
            if object != NONE {
                let descriptor = r.u32(object as usize)?;
                if r.type_name(descriptor)? == "System.String" {
                    let data = r.u32(object as usize + 4)?;
                    let name = r.string(r.u32(data as usize)?, "/")?;
                    if name.is_empty() {
                        return Err(Error::Catalog);
                    }
                    key_index
                        .entry(name)
                        .or_default()
                        .extend(ids.iter().copied());
                }
            }
            pending.extend(ids);
        }
        let mut locations = BTreeMap::new();
        while let Some(id) = pending.pop() {
            if locations.contains_key(&id) {
                continue;
            }
            if locations.len() >= MAX_LOCATIONS {
                return Err(Error::Catalog);
            }
            let offset = id as usize;
            r.bytes(offset, 24)?;
            let dependencies = r.ids(r.u32(offset + 12)?)?;
            links += dependencies.len();
            if links > MAX_LINKS {
                return Err(Error::Catalog);
            }
            pending.extend(dependencies.iter().copied());
            let mut location = Location {
                id,
                primary_key: r.string(r.u32(offset)?, "/")?,
                internal_id: r.string(r.u32(offset + 4)?, "/")?,
                provider_id: r.string(r.u32(offset + 8)?, ".")?,
                dependencies,
                content: None,
            };
            if location.file_provider().is_some() {
                location.content = r.content(r.u32(offset + 20)?)?;
            }
            locations.insert(id, location);
        }
        if locations.is_empty() {
            return Err(Error::Catalog);
        }
        Ok(Self {
            locations: locations.into_values().collect(),
            keys: key_index,
        })
    }
}

#[cfg(test)]
mod tests;
