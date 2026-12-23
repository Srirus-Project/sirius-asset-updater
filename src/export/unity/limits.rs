//! Read limits of the Unity decoders that differ from the defaults of unity-rs.

/// Shader read budgets for exports. Output stays bounded by the resource output limit; the
/// total array element budget is raised over unity-rs' 4,000,000 default because a Global
/// Unity 6000.3 URP gacha-animation shader carries 4,010,378 elements (live hk catalog
/// 1.0.0.104). Individual arrays, strings, blobs and decompressed bytes keep the defaults.
const SHADER_MAX_TOTAL_ARRAY_ELEMENTS: usize = 32_000_000;
pub(super) fn shader_limits(maximum_output_bytes: u64) -> unity_rs_core::shader::ShaderReadLimits {
    unity_rs_core::shader::ShaderReadLimits {
        maximum_output_bytes,
        maximum_total_array_elements: SHADER_MAX_TOTAL_ARRAY_ELEMENTS,
        ..unity_rs_core::shader::ShaderReadLimits::default()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn shader_exports_raise_only_the_total_array_budget() {
        let defaults = unity_rs_core::shader::ShaderReadLimits::default();
        let limits = super::shader_limits(1234);
        assert_eq!(limits.maximum_output_bytes, 1234);
        assert_eq!(limits.maximum_total_array_elements, 32_000_000);
        assert!(limits.maximum_total_array_elements > 4_010_378);
        assert_eq!(
            unity_rs_core::shader::ShaderReadLimits {
                maximum_output_bytes: defaults.maximum_output_bytes,
                maximum_total_array_elements: defaults.maximum_total_array_elements,
                ..limits
            },
            defaults
        );
    }
}
