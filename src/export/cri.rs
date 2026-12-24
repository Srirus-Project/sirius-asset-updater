//! The CRI crate under the names that the export uses.
pub(super) use sirius_asset_cri::{
    acb::{waveform_extension, Acb},
    adx::{adx_layout, legacy_adx_stream},
    container::Container,
    hca::{is_hca, Hca},
    usm::{demux, split_alpha_usm, Codec},
    CriError,
};
