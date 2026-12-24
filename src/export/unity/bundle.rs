//! One bundle, the objects in it and the dependencies it is opened with.
use crate::{export::err, Error};
use sirius_asset_journal::options::{
    read_kinds::{class_id, Kind, Policy},
    Selection,
};
use sirius_asset_journal::report::ObjectIdentity;
use std::{collections::BTreeSet, fs, path::Path};
use unity_rs_core::{
    serialized::SerializedFile,
    source::Region,
    studio::{Studio, StudioObject},
};

pub(in crate::export) struct Bundle(Studio);

/// Files that make one bundle readable.
pub(in crate::export) struct Files(Vec<(String, Region)>);

/// One serialized object.
#[derive(Clone, Copy)]
pub(in crate::export) struct Object<'a> {
    pub(super) studio: &'a Studio,
    pub(super) native: StudioObject<'a>,
    /// Position among all objects that were opened together.
    pub(super) index: usize,
}

impl Bundle {
    pub(in crate::export) fn open(path: &Path) -> Result<Self, Error> {
        Studio::open(path).map(Self).map_err(err)
    }
    pub(in crate::export) fn open_files(files: Files) -> Result<Self, Error> {
        Studio::open_regions(files.0).map(Self).map_err(err)
    }
    /// What the reader left out, for the report of the resource.
    pub(in crate::export) fn diagnostics(&self) -> impl Iterator<Item = &str> {
        self.0
            .load_diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
    }
    /// Paths of the serialized files, see `Object::source_path`.
    pub(in crate::export) fn source_paths(&self) -> BTreeSet<String> {
        self.0.files().map(|file| file.path().to_owned()).collect()
    }
    pub(in crate::export) fn objects(&self) -> impl Iterator<Item = Object<'_>> {
        self.0.objects().enumerate().map(|(index, native)| Object {
            studio: &self.0,
            native,
            index,
        })
    }
    /// Cross-bundle atlas and streamed media references use catalog dependency closure.
    pub(in crate::export) fn reads_dependencies(
        &self,
        selection: &Selection,
        read_kinds: &Policy,
    ) -> bool {
        self.objects().any(|object| {
            matches!(
                object.class_id(),
                class_id::SPRITE
                    | class_id::AUDIO_CLIP
                    | class_id::VIDEO_CLIP
                    | class_id::TEXTURE_2D_ARRAY
            ) && selection.class(object.class_id())
                && read_kinds
                    .for_class(object.class_id())
                    .is_ok_and(|kind| !matches!(kind, Kind::ObjectRaw | Kind::TypetreeJson))
        })
    }
}

impl<'a> Object<'a> {
    pub(in crate::export) fn class_id(&self) -> i32 {
        self.native.class_id()
    }
    pub(in crate::export) fn path_id(&self) -> i64 {
        self.native.path_id()
    }
    pub(in crate::export) fn source_path(&self) -> &str {
        self.native.source_path()
    }
    /// Names the object uniquely among those that were opened together.
    pub(in crate::export) fn stem(&self) -> String {
        format!("{}_{}", self.native.file_index(), self.path_id())
    }
    pub(in crate::export) fn identity(&self) -> Result<ObjectIdentity, Error> {
        Ok(ObjectIdentity {
            source_file: Path::new(self.source_path())
                .file_name()
                .ok_or(Error::AssetPath)?
                .to_string_lossy()
                .into_owned(),
            path_id: self.path_id(),
            class_id: self.class_id(),
            name: self.native.name().map(str::to_owned),
            container: self.native.container().map(str::to_owned),
        })
    }
    /// The serialized bytes.
    pub(in crate::export) fn read_raw(&self, limit: u64) -> Result<Vec<u8>, Error> {
        self.native.read_raw(limit).map_err(err)
    }
    /// All fields that the type tree describes, as JSON.
    pub(in crate::export) fn read_type_tree_json(&self, limit: u64) -> Result<Vec<u8>, Error> {
        self.native
            .read_type_tree_json(false, limit as usize)
            .map_err(err)
    }
    /// Whether the type tree has opaque bytes, for which its JSON stores only an offset and a size.
    pub(in crate::export) fn has_typeless_data(&self) -> Result<bool, Error> {
        let tree = self
            .file()
            .object_type_tree(self.native.object_index())
            .map_err(err)?;
        Ok(tree
            .nodes
            .iter()
            .any(|node| node.type_name == "TypelessData"))
    }
    pub(super) fn file(&self) -> &'a SerializedFile {
        &self.studio.collection().serialized_files()[self.native.file_index()].file
    }
}

/// The bundle and its dependencies as one bounded set of files.
pub(in crate::export) fn dependency_files(
    path: &Path,
    dependencies: &BTreeSet<String>,
    asset_root: &Path,
) -> Result<Files, Error> {
    let mut regions = vec![(
        path.to_string_lossy().into_owned(),
        Region::from_file(path).map_err(err)?,
    )];
    let mut total = fs::metadata(path).map_err(err)?.len();
    for dependency in dependencies {
        let p = asset_root.join(dependency);
        total = total
            .checked_add(fs::metadata(&p).map_err(err)?.len())
            .ok_or(Error::Size)?;
        if total > 2 * 1024 * 1024 * 1024 {
            return Err(Error::Size);
        }
        regions.push((
            p.to_string_lossy().into_owned(),
            Region::from_file(p).map_err(err)?,
        ));
    }
    Ok(Files(regions))
}
