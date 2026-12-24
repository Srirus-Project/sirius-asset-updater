//! One Unity object: read policy, permits, output files and records.
use super::Shared;
use crate::{err, Exporter};
use sirius_asset_admission::stages::Stage;
use sirius_asset_core::Error;
use sirius_asset_journal::{
    options::{
        read_kinds::{class_id, Kind},
        ImageFormats,
    },
    outputs::{kind, layer_stem},
    report::ResourceReport,
};
use sirius_asset_unity::{
    decode_object, decode_texture, playable_container, read_media, read_texture_array, Decoded,
    EmbeddedAudio, Object, Texture,
};
use std::{fs, path::Path};

impl Exporter {
    pub(super) fn unity_object(
        &self,
        object: Object<'_>,
        output: &Path,
        key: u64,
        shared: &mut Shared,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        let read_kind = self.config.read_kinds.for_class(object.class_id())?;
        match (read_kind, object.class_id()) {
            (Kind::ObjectRaw, _) => {
                let bytes = {
                    let _cpu = self.admission().cpu()?;
                    object.read_raw(self.decode_limit())?
                };
                self.admission().check_cancelled()?;
                let name = format!("{}.object.bin", object.stem());
                self.write_object(output, &name, &bytes, "raw_object", report)
            }
            (Kind::TypetreeJson, _) => self.object_fields(object, output, shared, report),
            (_, class_id::AUDIO_CLIP | class_id::VIDEO_CLIP | class_id::MOVIE_TEXTURE) => {
                let (bytes, suffix, kind) = {
                    let _cpu = self.admission().cpu()?;
                    read_media(object, self.decode_limit())?
                };
                self.check_size(report, bytes.len() as u64)?;
                self.admission().check_cancelled()?;
                let name = format!("{}.{suffix}", object.stem());
                self.write_object(output, &name, &bytes, kind, report)
            }
            (_, class_id::TEXTURE_2D_ARRAY) => self.texture_array(object, output, report),
            (_, class_id::TEXTURE_2D | class_id::SPRITE) => {
                self.texture(object, read_kind, output, report)
            }
            _ => {
                self.decoded_object(object, read_kind, output, key, shared, report)?;
                self.motion3(object, output, shared, report)
            }
        }
    }
    /// The explicitly requested type tree JSON.
    fn object_fields(
        &self,
        object: Object<'_>,
        output: &Path,
        shared: &mut Shared,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        let bytes = {
            let _cpu = self.admission().cpu()?;
            object.read_type_tree_json(self.decode_limit())?
        };
        self.admission().check_cancelled()?;
        if let Some(container) = playable_container(object) {
            self.hold_playable(shared, container, object, &bytes, report)?;
        } else {
            let name = format!("{}.json", object.stem());
            self.write_object(output, &name, &bytes, kind::TYPETREE, report)?;
        }
        if object.has_typeless_data()? {
            let bytes = {
                let _cpu = self.admission().cpu()?;
                object.read_raw(self.decode_limit())?
            };
            let name = format!("{}.object.bin", object.stem());
            self.write_object(output, &name, &bytes, "typetree_binary_source", report)?;
        }
        Ok(())
    }
    fn texture(
        &self,
        object: Object<'_>,
        read_kind: Kind,
        output: &Path,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        let _stage = self.admission().stage(Stage::Image)?;
        let texture = {
            let _cpu = self.admission().cpu()?;
            decode_texture(object, read_kind, self.decode_limit())?
        };
        match texture {
            Texture::Image(picture) => {
                let formats = self.image_formats(object);
                self.image_outputs(&picture, formats, output, &object.stem(), report)
            }
            Texture::Fields(bytes) => {
                let name = format!("{}.json", object.stem());
                self.write_object(output, &name, &bytes, "empty_texture_json", report)
            }
        }
    }
    fn texture_array(
        &self,
        object: Object<'_>,
        output: &Path,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        let _stage = self.admission().stage(Stage::Image)?;
        let array = {
            let _cpu = self.admission().cpu()?;
            read_texture_array(object)?
        };
        for layer in 0..array.layers() {
            self.admission().check_cancelled()?;
            let picture = {
                let _cpu = self.admission().cpu()?;
                array.decode(layer)?
            };
            let stem = layer_stem(&object.stem(), layer);
            self.image_outputs(&picture, self.image_formats(object), output, &stem, report)?;
        }
        Ok(())
    }
    /// The formats for the pictures of this object.
    fn image_formats(&self, object: Object<'_>) -> &ImageFormats {
        let ruled = self.rules.images.formats(object.container());
        ruled.unwrap_or(&self.config.image)
    }
    /// The default representation of every other class, and the audio inside a MonoBehaviour.
    fn decoded_object(
        &self,
        object: Object<'_>,
        read_kind: Kind,
        output: &Path,
        key: u64,
        shared: &mut Shared,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        let limit = self.decode_limit();
        let cpu = self.admission().cpu()?;
        let Decoded {
            bytes,
            extension,
            kind,
            audio,
        } = decode_object(object, read_kind, limit)?;
        let audio = audio.filter(|_| self.config.selection.embedded_audio);
        match playable_container(object).filter(|_| kind == kind::TYPETREE) {
            Some(container) => self.hold_playable(shared, container, object, &bytes, report)?,
            None => {
                let name = format!("{}.{extension}", object.stem());
                self.write_object(output, &name, bytes, kind, report)?;
            }
        }
        if extension == "json" && object.has_typeless_data()? {
            // JSON stores object-relative Offset/Size for opaque bytes.
            // Retain their backing object only after successful parsing.
            let bytes = object.read_raw(limit)?;
            let name = format!("{}.object.bin", object.stem());
            self.write_object(output, &name, &bytes, "typetree_binary_source", report)?;
        }
        drop(cpu);
        if let Some(audio) = audio {
            self.embedded_audio(object, audio, output, key, shared, report)?;
        }
        Ok(())
    }
    /// ACBs in the fields of a MonoBehaviour, each one in its own directory.
    fn embedded_audio(
        &self,
        object: Object<'_>,
        audio: EmbeddedAudio,
        output: &Path,
        key: u64,
        shared: &mut Shared,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        match audio {
            EmbeddedAudio::Split(acb) => {
                let mut joined = acb.join(object, self.decode_limit())?;
                if !joined.starts_with(b"@UTF") {
                    let mask = self.split_acb_mask()?;
                    joined.iter_mut().for_each(|b| *b ^= mask);
                }
                if !joined.starts_with(b"@UTF") {
                    return Err(err("SplitAcb reassembly is not ACB"));
                }
                let dir = output.join(format!("{}.acb", object.stem()));
                fs::create_dir(&dir).map_err(err)?;
                self.acb(&joined, &dir, key, report, output)?;
                shared.embedded += 1;
            }
            EmbeddedAudio::Inline(acbs) => {
                for bytes in acbs {
                    let bytes = bytes?;
                    let dir = output.join(format!("{}-{}.acb", object.stem(), shared.embedded));
                    fs::create_dir(&dir).map_err(err)?;
                    self.acb(&bytes, &dir, key, report, output)?;
                    shared.embedded += 1;
                }
            }
        }
        Ok(())
    }
    /// The byte that masks a SplitAcb, which is configured as a secret.
    fn split_acb_mask(&self) -> Result<u8, Error> {
        let env = self
            .config
            .split_acb_xor_env
            .as_ref()
            .ok_or(Error::Secret)?;
        let value = std::env::var(env).map_err(|_| Error::Secret)?;
        u8::from_str_radix(value.strip_prefix("0x").unwrap_or(&value), 16)
            .map_err(|_| Error::Secret)
    }
}
