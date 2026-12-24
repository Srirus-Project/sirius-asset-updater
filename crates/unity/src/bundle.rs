//! One bundle, the objects in it and the dependencies it is opened with.
use crate::UnityError;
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

/// An opened bundle, perhaps together with its dependencies.
pub struct Bundle(Studio);

/// Files that make one bundle readable.
pub struct Files(Vec<(String, Region)>);

/// Size of a bundle and its dependencies together.
const MAXIMUM_OPENED_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// One serialized object.
#[derive(Clone, Copy)]
pub struct Object<'a> {
    pub(crate) studio: &'a Studio,
    pub(crate) native: StudioObject<'a>,
    /// Position among all objects that were opened together.
    pub(crate) index: usize,
}

impl Bundle {
    pub fn open(path: &Path) -> Result<Self, UnityError> {
        Studio::open(path).map(Self).map_err(UnityError::decoder)
    }
    pub fn open_files(files: Files) -> Result<Self, UnityError> {
        Studio::open_regions(files.0)
            .map(Self)
            .map_err(UnityError::decoder)
    }
    /// What the reader left out, for the report of the resource.
    pub fn diagnostics(&self) -> impl Iterator<Item = &str> {
        self.0
            .load_diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
    }
    /// Paths of the serialized files, see `Object::source_path`.
    pub fn source_paths(&self) -> BTreeSet<String> {
        self.0.files().map(|file| file.path().to_owned()).collect()
    }
    pub fn objects(&self) -> impl Iterator<Item = Object<'_>> {
        self.0.objects().enumerate().map(|(index, native)| Object {
            studio: &self.0,
            native,
            index,
        })
    }
    /// Cross-bundle atlas and streamed media references use catalog dependency closure.
    pub fn reads_dependencies(&self, selection: &Selection, read_kinds: &Policy) -> bool {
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
    pub fn class_id(&self) -> i32 {
        self.native.class_id()
    }
    pub fn path_id(&self) -> i64 {
        self.native.path_id()
    }
    pub fn source_path(&self) -> &str {
        self.native.source_path()
    }
    /// The path under which the bundle offers the object, or the asset that refers to it.
    pub fn container(&self) -> Option<&str> {
        self.native.container()
    }
    /// Names the object uniquely among those that were opened together.
    pub fn stem(&self) -> String {
        format!("{}_{}", self.native.file_index(), self.path_id())
    }
    pub fn identity(&self) -> Result<ObjectIdentity, UnityError> {
        Ok(ObjectIdentity {
            source_file: Path::new(self.source_path())
                .file_name()
                .ok_or(UnityError::Name)?
                .to_string_lossy()
                .into_owned(),
            path_id: self.path_id(),
            class_id: self.class_id(),
            name: self.native.name().map(str::to_owned),
            container: self.container().map(str::to_owned),
        })
    }
    /// The serialized bytes.
    pub fn read_raw(&self, limit: u64) -> Result<Vec<u8>, UnityError> {
        self.native.read_raw(limit).map_err(UnityError::decoder)
    }
    /// All fields that the type tree describes, as JSON.
    pub fn read_type_tree_json(&self, limit: u64) -> Result<Vec<u8>, UnityError> {
        self.native
            .read_type_tree_json(false, limit as usize)
            .map_err(UnityError::decoder)
    }
    /// Whether the type tree has opaque bytes, for which its JSON stores only an offset and a size.
    pub fn has_typeless_data(&self) -> Result<bool, UnityError> {
        let tree = self
            .file()
            .object_type_tree(self.native.object_index())
            .map_err(UnityError::decoder)?;
        Ok(tree
            .nodes
            .iter()
            .any(|node| node.type_name == "TypelessData"))
    }
    pub(crate) fn file(&self) -> &'a SerializedFile {
        &self.studio.collection().serialized_files()[self.native.file_index()].file
    }
}

/// The bundle and its dependencies as one bounded set of files.
pub fn dependency_files(
    path: &Path,
    dependencies: &BTreeSet<String>,
    asset_root: &Path,
) -> Result<Files, UnityError> {
    let mut regions = vec![(
        path.to_string_lossy().into_owned(),
        Region::from_file(path).map_err(UnityError::decoder)?,
    )];
    let mut total = fs::metadata(path)?.len();
    for dependency in dependencies {
        let p = asset_root.join(dependency);
        total = total
            .checked_add(fs::metadata(&p)?.len())
            .ok_or(UnityError::Size)?;
        if total > MAXIMUM_OPENED_BYTES {
            return Err(UnityError::Size);
        }
        regions.push((
            p.to_string_lossy().into_owned(),
            Region::from_file(p).map_err(UnityError::decoder)?,
        ));
    }
    Ok(Files(regions))
}
