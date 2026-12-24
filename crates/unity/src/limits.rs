//! Read limits of the Unity decoders that differ from the defaults of unity-rs.
use unity_rs_core::{shader::ShaderReadLimits, type_tree::TypeTreeReadLimits};

/// Shader read budgets for exports. Output stays bounded by the resource output limit; the
/// total array element budget is raised over unity-rs' 4,000,000 default because a Global
/// Unity 6000.3 URP gacha-animation shader carries 4,010,378 elements (live hk catalog
/// 1.0.0.104). Individual arrays, strings, blobs and decompressed bytes keep the defaults.
const SHADER_MAX_TOTAL_ARRAY_ELEMENTS: usize = 32_000_000;
pub(crate) fn shader_limits(maximum_output_bytes: u64) -> ShaderReadLimits {
    ShaderReadLimits {
        maximum_output_bytes,
        maximum_total_array_elements: SHADER_MAX_TOTAL_ARRAY_ELEMENTS,
        ..ShaderReadLimits::default()
    }
}

/// Limits for the fields of a MonoBehaviour with this many serialized bytes, or `None` for the defaults of
/// unity-rs. The values in memory take a multiple of the serialized size, so objects of 4 to 32 MiB may use
/// 2 GiB; larger ones have to fit the default.
///
/// Arrays of bytes take no more than their length and never need this. Long lists of small structs do: they take
/// about 17 to 25 times their size, so the default of 512 MiB refuses some of 24 MiB.
pub(crate) fn mono_behaviour_limits(byte_size: u64) -> Option<TypeTreeReadLimits> {
    (byte_size > 4 * 1024 * 1024 && byte_size <= 32 * 1024 * 1024).then(|| TypeTreeReadLimits {
        maximum_materialized_bytes: 2 * 1024 * 1024 * 1024,
        ..TypeTreeReadLimits::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mono_behaviours_of_4_to_32_mib_raise_only_the_materialized_bytes() {
        const MIB: u64 = 1024 * 1024;
        for size in [0, 4 * MIB, 32 * MIB + 1] {
            assert!(mono_behaviour_limits(size).is_none(), "{size}");
        }
        let defaults = TypeTreeReadLimits::default();
        for size in [4 * MIB + 1, 32 * MIB] {
            let limits = mono_behaviour_limits(size).unwrap();
            assert_eq!(limits.maximum_materialized_bytes, 2 << 30);
            assert_eq!(
                TypeTreeReadLimits {
                    maximum_materialized_bytes: defaults.maximum_materialized_bytes,
                    ..limits
                },
                defaults
            );
        }
    }
    #[test]
    fn shader_exports_raise_only_the_total_array_budget() {
        let defaults = ShaderReadLimits::default();
        let limits = shader_limits(1234);
        assert_eq!(limits.maximum_output_bytes, 1234);
        assert_eq!(limits.maximum_total_array_elements, 32_000_000);
        assert!(limits.maximum_total_array_elements > 4_010_378);
        assert_eq!(
            ShaderReadLimits {
                maximum_output_bytes: defaults.maximum_output_bytes,
                maximum_total_array_elements: defaults.maximum_total_array_elements,
                ..limits
            },
            defaults
        );
    }
}
