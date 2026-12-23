//! Unity class names and the directories named after them.

/// Unity class names for the IDs seen in Sirius bundles and the common built-in types.
pub(super) fn class_name(id: i32) -> Option<&'static str> {
    Some(match id {
        1 => "GameObject",
        2 => "Component",
        4 => "Transform",
        8 => "Behaviour",
        20 => "Camera",
        21 => "Material",
        23 => "MeshRenderer",
        25 => "Renderer",
        28 => "Texture2D",
        33 => "MeshFilter",
        43 => "Mesh",
        48 => "Shader",
        49 => "TextAsset",
        50 => "Rigidbody2D",
        54 => "Rigidbody",
        56 => "Collider",
        61 => "BoxCollider2D",
        64 => "MeshCollider",
        65 => "BoxCollider",
        74 => "AnimationClip",
        81 => "AudioListener",
        82 => "AudioSource",
        83 => "AudioClip",
        84 => "RenderTexture",
        89 => "Cubemap",
        90 => "Avatar",
        91 => "AnimatorController",
        95 => "Animator",
        96 => "TrailRenderer",
        102 => "TextMesh",
        108 => "Light",
        111 => "Animation",
        114 => "MonoBehaviour",
        115 => "MonoScript",
        117 => "Texture3D",
        120 => "LineRenderer",
        128 => "Font",
        135 => "SphereCollider",
        136 => "CapsuleCollider",
        137 => "SkinnedMeshRenderer",
        142 => "AssetBundle",
        152 => "MovieTexture",
        187 => "Texture2DArray",
        198 => "ParticleSystem",
        199 => "ParticleSystemRenderer",
        205 => "LODGroup",
        210 => "SortingGroup",
        212 => "SpriteRenderer",
        213 => "Sprite",
        221 => "AnimatorOverrideController",
        222 => "CanvasRenderer",
        223 => "Canvas",
        224 => "RectTransform",
        225 => "CanvasGroup",
        290 => "AssetBundleManifest",
        320 => "PlayableDirector",
        328 => "VideoPlayer",
        329 => "VideoClip",
        331 => "SpriteMask",
        687078895 => "SpriteAtlas",
        _ => return None,
    })
}

/// The original semantic sub-directories (`paths.rs:62-99`), plus the snake_case class name for
/// types the original could not name.
pub(super) fn semantic_dir(class: &str) -> String {
    match class.to_ascii_lowercase().as_str() {
        "texture2darray" => "texture2d_array".into(),
        "shadervariantcollection" => "shader".into(),
        "sprite" | "mesh" | "animator" | "monobehaviour" | "monoscript" | "gameobject"
        | "material" | "transform" | "recttransform" | "canvas" | "camera" | "avatar"
        | "animation" | "cubemap" | "texture3d" | "shader" | "texture2d" => {
            class.to_ascii_lowercase()
        }
        _ => snake_case(class),
    }
}
pub(super) fn snake_case(name: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = name.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if c.is_ascii_uppercase() {
            let prev_lower =
                i > 0 && (chars[i - 1].is_ascii_lowercase() || chars[i - 1].is_ascii_digit());
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_ascii_lowercase());
            if i > 0 && (prev_lower || (next_lower && chars[i - 1].is_ascii_uppercase())) {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(*c);
        }
    }
    out
}
